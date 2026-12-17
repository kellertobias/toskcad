//! Native offscreen controls shared by release captures and UI diagnostics.
//! No changes are written back to the input document.
mod drawing;
mod fixtures;
pub(crate) mod manual;
mod surface;
use crate::{
    assembly_inspection as native_assembly, drawings as native_drawings,
    exchange as native_exchange, external_queries as native_external,
    inspection as native_inspection, mechanical_imports as native_import, modeling,
    print as native_print, sheet_pattern as native_sheet,
};
use eframe::{egui, egui_wgpu, wgpu};
use multicad_core::{
    document::{Document, EntityId},
    project_file::{self, ProjectCard, info::PreviewImage},
};
use multicad_ui::registry::Mode;
use multicad_ui::{
    application::{Application, DocumentStorage},
    library::{LibraryEntry, LibraryStore, RegisterReceipt, RegisterRequest},
};
use std::{
    future::Future,
    path::{Path, PathBuf},
    sync::Arc,
    task::{Context, Poll, Wake, Waker},
    time::{Duration, Instant},
};
pub(crate) use surface::Surface;
pub(crate) type Error = Box<dyn std::error::Error>;
pub(crate) struct ReadOnly;
impl DocumentStorage for ReadOnly {
    fn open_project(
        &mut self,
        path: &Path,
    ) -> Result<multicad_ui::storage::LoadedProject, multicad_ui::storage::StorageError> {
        use multicad_ui::storage::{FileStamp, LoadedProject, StorageError};
        use std::io::Read;
        if path != Path::new("examples/drill-guide.tcd") {
            return Err(StorageError::Message(
                "Only the manual example can be opened".into(),
            ));
        }
        let mut file = std::fs::File::open(path)?;
        let opened = project_file::read(
            &mut file,
            Default::default(),
            &project_file::supported_capabilities(),
        )
        .map_err(StorageError::Message)?;
        let mut header = [0; 52];
        std::fs::File::open(path)?.read_exact(&mut header)?;
        let stamp = FileStamp {
            manifest: project_file::ContentHash(header[20..].try_into().expect("fixed length")),
            length: file.metadata()?.len(),
        };
        Ok(LoadedProject {
            file: opened.project,
            stamp: Some(stamp),
            diagnostics: vec![],
        })
    }

    fn save(&mut self, _: &Path, _: &Document) -> Result<(), String> {
        Err("Offscreen review does not write project files".into())
    }
    fn load(&mut self, _: &Path) -> Result<Document, String> {
        Err("Project is supplied directly".into())
    }
}
pub(crate) struct ReviewLibrary(pub(crate) bool);
impl LibraryStore for ReviewLibrary {
    fn load(&mut self) -> Result<Vec<LibraryEntry>, String> {
        if self.0 {
            fixtures::hardware()
        } else {
            Ok(vec![])
        }
    }
    fn register(
        &mut self,
        _: &RegisterRequest,
    ) -> Result<(RegisterReceipt, Vec<LibraryEntry>), String> {
        Err("Read-only offscreen review".into())
    }
    fn remove(&mut self, _: EntityId) -> Result<Vec<LibraryEntry>, String> {
        Err("Read-only offscreen review".into())
    }
    fn card(&mut self, _: &Path) -> Result<ProjectCard, String> {
        Err("No catalog cards requested by this review".into())
    }
    fn read_preview(&mut self, _: &Path) -> Result<PreviewImage, String> {
        Err("Uses the native project's existing preview".into())
    }
}
pub(crate) fn wait<T>(future: impl Future<Output = T>) -> T {
    struct Thread(std::thread::Thread);
    impl Wake for Thread {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = Waker::from(Arc::new(Thread(std::thread::current())));
    let mut context = Context::from_waker(&waker);
    let mut future = Box::pin(future);
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Poll::Ready(value) = future.as_mut().poll(&mut context) {
            return value;
        }
        assert!(Instant::now() < deadline, "Offscreen GPU request timed out");
        std::thread::park_timeout(Duration::from_millis(5));
    }
}
pub(crate) fn control(output: &egui::FullOutput, label: &str) -> Result<egui::Pos2, Error> {
    // Feed egui's logical node bounds directly back to RawInput; native DPI
    // belongs to the viewport and readback dimensions, not these positions.
    let node = output
        .platform_output
        .accesskit_update
        .as_ref()
        .ok_or("No accessible controls")?
        .nodes
        .iter()
        .filter_map(|(_, node)| {
            (node.label() == Some(label))
                .then(|| node.bounds())
                .flatten()
        })
        .max_by(|a, b| (a.y1 - a.y0).total_cmp(&(b.y1 - b.y0)))
        .map(|node| {
            egui::pos2(
                (node.x0 + node.x1) as f32 / 2.,
                (node.y0 + node.y1) as f32 / 2.,
            )
        });
    node.or_else(|| {
        output.shapes.iter().find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text() == label => Some(t.pos + t.galley.size() * 0.5),
            _ => None,
        })
    })
    // Earlier trusted website timelines used the singular Camera tab.
    .or_else(|| {
        if label == "Camera" {
            control(output, "Cameras").ok()
        } else {
            None
        }
    })
    .ok_or_else(|| format!("Missing painted control: {label}").into())
}
pub(crate) fn block_project(name: &str, pair: bool) -> Result<project_file::ProjectFile, Error> {
    use multicad_core::{
        commands::{Actor, Channel, Session},
        model::{self, PrimitiveParameters, PrimitiveRequest},
    };
    let mut session = Session::new(Document::new(name)?)?;
    let stock = PrimitiveRequest::new(
        "Box 1",
        PrimitiveParameters::Box {
            size: [80., 50., 30.].map(model::length),
            frame: Default::default(),
        },
    );
    let candidate = model::prepare_primitive(&session, 0, Actor::local(Channel::Ui), &stock)?;
    session.commit(candidate.prepared)?;
    if pair {
        let cutter = PrimitiveRequest::new(
            "Box 2",
            PrimitiveParameters::Box {
                size: [35., 25., 50.].map(model::length),
                frame: model::PrimitiveFrame {
                    origin: [55., 10., -10.].map(model::length),
                    ..Default::default()
                },
            },
        );
        let second = model::prepare_primitive(
            &session,
            session.revision(),
            Actor::local(Channel::Ui),
            &cutter,
        )?;
        session.commit(second.prepared)?;
    }
    Ok(project_file::ProjectFile::new(session.document().clone())?)
}

pub(crate) fn field_position(output: &egui::FullOutput, label: &str) -> Result<egui::Pos2, Error> {
    let (left, caption) = output
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text() == label => {
                Some((t.pos.x, t.pos.y + t.galley.size().y))
            }
            _ => None,
        })
        .ok_or_else(|| format!("Missing field caption {label}"))?;
    let nodes = &output
        .platform_output
        .accesskit_update
        .as_ref()
        .ok_or("Missing accessible fields")?
        .nodes;
    // Side-by-side controls have the same baseline. Prefer the actual label
    // association and retain the spatial fallback for older controls.
    let fields = nodes
        .iter()
        .filter(|(_, n)| n.role() == egui::accesskit::Role::TextInput);
    let field = fields
        .clone()
        .filter(|(_, n)| {
            n.labelled_by().iter().any(|id| {
                nodes
                    .iter()
                    .any(|(key, node)| key == id && node.label().or(node.value()) == Some(label))
            })
        })
        .find_map(|(_, n)| n.bounds())
        .or_else(|| {
            fields
                .filter_map(|(_, n)| n.bounds())
                .filter(|b| {
                    (caption - 1. ..=caption + 40.).contains(&(b.y0 as f32))
                        && (b.x0 as f32 - left).abs() <= 70.
                })
                .min_by(|a, b| a.y0.total_cmp(&b.y0))
        })
        .ok_or_else(|| format!("Missing input for {label}"))?;
    Ok(egui::pos2(
        ((field.x0 + field.x1) * 0.5) as f32,
        ((field.y0 + field.y1) * 0.5) as f32,
    ))
}

pub(crate) fn replace_text(value: &str) -> Vec<egui::Event> {
    let select = |pressed| egui::Event::Key {
        key: egui::Key::A,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: egui::Modifiers::COMMAND,
    };
    vec![select(true), select(false), egui::Event::Text(value.into())]
}

pub(crate) fn pointer(pos: egui::Pos2, pressed: bool) -> Vec<egui::Event> {
    vec![
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        },
    ]
}

pub(crate) use manual::run as recipes;
pub(crate) fn run(manifest: &Path, output: &Path) -> Result<(), Error> {
    if std::fs::metadata(manifest)?.len() > 8 * 1024 * 1024 {
        return Err("Capture manifest exceeds 8 MiB".into());
    }
    std::fs::create_dir(output)?;
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = wait(instance.request_adapter(&Default::default()))?;
    let (device, queue) = wait(adapter.request_device(&Default::default()))?;
    recipes(&device, &queue, manifest, &output.canonicalize()?, false)
}

pub(crate) fn context() -> egui::Context {
    let ctx = egui::Context::default();
    multicad_ui::theme::configure(&ctx);
    ctx.enable_accesskit();
    ctx.all_styles_mut(|style| style.animation_time = 0.);
    ctx
}

pub(crate) fn input(
    size: [u32; 2],
    density: f32,
    time: f64,
    events: Vec<egui::Event>,
) -> egui::RawInput {
    let mut input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(size[0] as f32, size[1] as f32),
        )),
        focused: true,
        time: Some(time),
        events,
        ..Default::default()
    };
    input
        .viewports
        .get_mut(&egui::ViewportId::ROOT)
        .expect("root viewport")
        .native_pixels_per_point = Some(density);
    input
}
fn application(file: &project_file::ProjectFile, source: &Path) -> Result<Application, Error> {
    let mut app = Application::with_document(Box::new(ReadOnly), file.document.clone())?;
    app.current_mut().resources = file.resources.clone();
    app.current_mut().path = Some(source.to_path_buf());
    app.set_scene_backends(Arc::new(|| Box::new(modeling::Backend::new())));
    app.set_model_backends(Arc::new(|| Box::new(modeling::Backend::new())));
    Ok(app)
}

// There is no NSWindow in the offscreen renderer. Match the 40-point
// header and the 20-point button pitch in native_window.mm::position_buttons.
// Paint in logical points so egui handles the display scale.
#[cfg(target_os = "macos")]
fn window_controls(ui: &egui::Ui) {
    use egui::{Color32, Stroke, pos2};
    let painter = ui.ctx().layer_painter(egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::new("capture-window-controls"),
    ));
    for (x, [r, g, b]) in [
        (20., [255, 95, 87]),
        (40., [255, 189, 46]),
        (60., [40, 200, 64]),
    ] {
        painter.circle(
            pos2(x, 20.),
            6.,
            Color32::from_rgb(r, g, b),
            Stroke::new(0.5, Color32::from_black_alpha(42)),
        );
    }
}

fn render(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    file: &project_file::ProjectFile,
    source: &Path,
    dest: &Path,
    recipe: &manual::Recipe,
) -> Result<(), Error> {
    let mut app = application(file, source)?;
    app.set_library_store(Box::new(ReviewLibrary(recipe.hardware())));
    if recipe.drawings() {
        use multicad_model::GeometryBackend::Rust;
        app.set_drawing_backends(Arc::new(|| {
            Box::new(native_drawings::Backend::with_geometry_backend(Rust))
        }));
        app.set_export_backends(Arc::new(|| {
            Box::new(native_exchange::Backend::with_geometry_backend(Rust))
        }))?;
    }
    recipe.setup(&mut app)?;
    let ctx = context();
    let size = [1360, 860];
    let mut surface = Surface::new(device, size, 2.);
    let start = Instant::now();
    let mut fitted = None;
    let mut driver = manual::Driver::default();
    let mut events = vec![];
    let mut stable = 0;
    for index in 0.. {
        if start.elapsed() > Duration::from_secs(60) {
            return Err(format!("Timed out preparing {}", app.mode().title()).into());
        }
        let raw = input(
            size,
            2.,
            start.elapsed().as_secs_f64(),
            std::mem::take(&mut events),
        );
        let output = ctx.run_ui(raw, |ui| {
            app.show(ui);
            #[cfg(target_os = "macos")]
            if !recipe.command_audit {
                window_controls(ui);
            }
        });
        let p = app.current();
        let current = p
            .scene
            .is_current(p.session.document().id(), p.session.revision())
            && p.scene.visible().is_some();
        let drawing_ready=!recipe.drawings() || start.elapsed()>=Duration::from_secs(1) && !output.shapes.iter().any(|s|matches!(&s.shape,egui::epaint::Shape::Text(t) if t.galley.job.text=="Generating drawing…"));
        let ready = (!recipe.scene() || current)
            && drawing_ready
            && (app.mode() != Mode::Render || app.render_ready());
        if recipe.scene() && ready && fitted.is_none() {
            app.current_mut().sketch.request_fit();
            fitted = Some(Instant::now());
        }
        let mut result;
        if ready && index >= 5 && fitted.is_none_or(|t| t.elapsed() >= Duration::from_millis(500)) {
            result = driver.advance(recipe, &mut app, &output, &mut events);
        } else {
            result = Ok(false);
        }
        if matches!(result, Ok(true)) {
            stable += 1;
        } else {
            stable = 0;
        }
        if stable == 4 {
            result = driver.verify(recipe, &app, &output, dest).map(|_| true);
        }
        surface.paint(device, queue, &ctx, output);
        result?;
        if stable == 4 {
            if !recipe.command_audit {
                surface.save(device, queue, dest)?;
                let meta = dest.with_extension("json");
                let mut state: serde_json::Value = serde_json::from_slice(&std::fs::read(&meta)?)?;
                state["png_sha256"] = project_file::ContentHash::of(&std::fs::read(dest)?)
                    .to_string()
                    .into();
                std::fs::write(meta, serde_json::to_vec_pretty(&state)?)?;
            }
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    unreachable!()
}
