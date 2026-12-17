//! Record the actual application without a desktop window. The trusted timeline
//! sends egui input inside the offscreen window and leaves the system cursor alone.
mod replay;
use crate::capture::{self, Error, ReadOnly, Surface, control, field_position};
use eframe::{egui, wgpu};
use multicad_core::{
    document::Document,
    project_file::{self, ProjectFile},
};
use multicad_ui::{
    application::Application,
    file_picker::{FilePicker, Kind, Reply, Request},
    registry::Mode,
};
use serde::Deserialize;
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Take {
    project: Option<PathBuf>,
    mode: String,
    steps: Vec<String>,
    /// Emit 1920 × 1080 RGBA frames to stdout. Otherwise save just the final frame.
    #[serde(default)]
    stream: bool,
    #[serde(default)]
    snapshot: bool,
}

struct Destination {
    output: PathBuf,
    reply: Option<Reply>,
}
impl FilePicker for Destination {
    fn start(&mut self, request: Request) -> Result<(), String> {
        let result = match request.kind {
            Kind::SaveViewportPng => Some(self.output.join("render.png")),
            Kind::SavePrintPackage => Some(self.output.join("part.3mf")),
            Kind::ChooseFolder => Some(self.output.clone()),
            _ => None,
        };
        self.reply = Some(Reply {
            id: request.id,
            result: Ok(result),
        });
        Ok(())
    }
    fn poll(&mut self) -> Option<Reply> {
        self.reply.take()
    }
}

#[derive(Default)]
struct Pointer {
    pos: Option<egui::Pos2>,
    age: u8,
    down: bool,
}
impl Pointer {
    fn observe(&mut self, events: &[egui::Event]) {
        self.age = self.age.saturating_add(1);
        for event in events {
            match event {
                egui::Event::PointerMoved(pos) => self.pos = Some(*pos),
                egui::Event::PointerButton { pressed, pos, .. } => {
                    self.pos = Some(*pos);
                    self.down = *pressed;
                    if *pressed {
                        self.age = 0;
                    }
                }
                egui::Event::PointerGone => self.pos = None,
                _ => {}
            }
        }
    }
    fn paint(&self, ctx: &egui::Context) {
        let Some(p) = self.pos else { return };
        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Tooltip,
            egui::Id::new("recorded-input"),
        ));
        if self.down || self.age < 10 {
            painter.circle_stroke(
                p,
                11. + f32::from(self.age.min(9)),
                egui::Stroke::new(2.5, egui::Color32::from_rgb(255, 169, 41)),
            );
        }
        let arrow = [
            [0., 0.],
            [1., 17.],
            [5., 13.],
            [9., 20.],
            [12., 18.],
            [8., 11.],
            [15., 11.],
            [0., 0.],
        ];
        let points: Vec<_> = arrow.map(|[x, y]| p + egui::vec2(x, y)).to_vec();
        painter.add(egui::Shape::line(
            points.clone(),
            egui::Stroke::new(3., egui::Color32::BLACK),
        ));
        painter.add(egui::Shape::line(
            points,
            egui::Stroke::new(1.7, egui::Color32::WHITE),
        ));
    }
}

pub(super) fn run(manifest: &Path, output: &Path) -> Result<(), Error> {
    if fs::metadata(manifest)?.len() > 1024 * 1024 {
        return Err("Recording timeline exceeds 1 MiB".into());
    }
    let take: Take = serde_json::from_slice(&fs::read(manifest)?)?;
    let mut driver = replay::Replay::new(&take.steps)?;
    let file = if let Some(source) = &take.project {
        project_file::read(
            &mut fs::File::open(source)?,
            Default::default(),
            &project_file::supported_capabilities(),
        )?
        .project
    } else {
        ProjectFile::new(Document::new("Untitled")?)?
    };
    let mut app = Application::with_document(Box::new(ReadOnly), file.document)?;
    app.current_mut().resources = file.resources;
    app.mode = Mode::from_stored_name(&take.mode).ok_or("Unknown workspace")?;
    fs::create_dir(output)?;
    crate::install_backends(&mut app, Default::default())?;
    app.set_library_store(Box::new(capture::ReviewLibrary(true)));
    let root = output.canonicalize()?;
    app.current_mut()
        .exchange
        .set_directory(root.to_str().ok_or("Invalid recording directory")?);
    app.set_file_picker(Box::new(Destination {
        output: root,
        reply: None,
    }));
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = capture::wait(instance.request_adapter(&Default::default()))?;
    let (device, queue) = capture::wait(adapter.request_device(&Default::default()))?;
    let size = [1360, 765];
    let density = 1920. / 1360.;
    let mut surface = Surface::new(&device, size, density);
    let ctx = capture::context();
    let mut events = vec![];
    let mut cursor = Pointer::default();
    let mut stream = std::io::stdout().lock();
    let mut trace = fs::File::create(output.join("events.jsonl"))?;
    let mut previous = 0;
    // Build the supplied project before starting the capture clock. The
    // initial frames are not part of the movie or replay timing.
    let mut warm = 0;
    if take.project.is_some() && matches!(app.mode, Mode::Model | Mode::Motion | Mode::Render) {
        loop {
            let raw = capture::input(size, density, warm as f64 / 30., vec![]);
            let result = ctx.run_ui(raw, |ui| app.show(ui));
            surface.paint(&device, &queue, &ctx, result);
            warm += 1;
            let p = app.current();
            if p.scene
                .is_current(p.session.document().id(), p.session.revision())
                && (app.mode != Mode::Render || app.render_ready())
            {
                break;
            }
            if let Some(error) = p.scene.error() {
                return Err(error.to_owned().into());
            }
            if warm >= 1800 {
                return Err("Model unavailable before recording".into());
            }
            std::thread::sleep(Duration::from_millis(6));
        }
    }
    for frame in 0..18000 {
        cursor.observe(&events);
        let raw = capture::input(
            size,
            density,
            (warm + frame) as f64 / 30.,
            std::mem::take(&mut events),
        );
        let result = ctx.run_ui(raw, |ui| {
            app.show(ui);
            cursor.paint(ui.ctx());
        });
        let revision = app.current().session.revision();
        let next = if frame < 6 {
            Ok(Some(vec![]))
        } else {
            driver.next(&app, &ctx, &result)
        };
        let end = matches!(next, Ok(None) | Err(_));
        if end
            || previous != revision
            || next.as_ref().is_ok_and(|steps| {
                steps.as_ref().is_some_and(|ev| {
                    ev.iter().any(|e| {
                        matches!(
                            e,
                            egui::Event::PointerButton { .. }
                                | egui::Event::Text(_)
                                | egui::Event::Key { pressed: true, .. }
                        )
                    })
                })
            })
        {
            let labels: Vec<_> = result
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) if s.clip_rect.contains(t.pos) => {
                        Some((t.pos.x, t.pos.y, t.galley.text()))
                    }
                    _ => None,
                })
                .collect();
            let receipt = serde_json::json!({"frame":frame,"mode":app.mode().title(),"revision":revision,"status":app.status(),"labels":labels,"next":format!("{next:?}")});
            writeln!(trace, "{receipt}")?;
            previous = revision;
        }
        surface.paint(&device, &queue, &ctx, result);
        if take.stream {
            stream.write_all(&surface.rgba(&device, &queue)?)?;
        }
        if end {
            surface.save(&device, &queue, &output.join("last.png"))?;
            next?;
            if take.snapshot {
                let p = app.current();
                let mut file = ProjectFile::new(p.session.document().clone())?;
                file.resources = p.resources.clone();
                project_file::write(
                    &file,
                    &mut fs::File::create_new(output.join("result.tcd"))?,
                    Default::default(),
                )?;
            }
            eprintln!("{} frames at 30 fps, revision {revision}", frame + 1);
            return Ok(());
        }
        events = next?.unwrap_or_default();
        std::thread::sleep(Duration::from_millis(2));
    }
    Err("Timeline exceeded ten minutes".into())
}
