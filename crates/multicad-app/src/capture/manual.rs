//! Execute named manual recipes against the same production application as the shell reviews.
use super::*;
use multicad_core::commands::Channel;
use multicad_ui::application::external_control::{ControlRequest, ControlStatus, ExternalControl};
use multicad_ui::registry::Command;
use serde_json::{Value, json};
use std::collections::BTreeSet;

// Expose the desktop's disconnected state without opening a socket during capture.
impl ExternalControl for ReadOnly {
    fn status(&self) -> ControlStatus {
        ControlStatus::default()
    }
    fn poll(&mut self) -> Option<ControlRequest> {
        None
    }
    fn set_enabled(&mut self, _: bool) -> Result<(), String> {
        Err("Offscreen review cannot change local connections".into())
    }
}

pub struct Recipe {
    pub command_audit: bool,
    id: String,
    fixture: String,
    mode: Mode,
    steps: Vec<String>,
    expected: Vec<String>,
    bounds: Option<[[f64; 3]; 2]>,
}
impl Recipe {
    pub fn hardware(&self) -> bool {
        matches!(self.id.as_str(), "place-hardware" | "library")
    }
    fn preview_bounds(&self, p: &multicad_ui::application::Project) -> Option<[[f64; 3]; 2]> {
        let scene = p.sketch.model_preview_scene(&p.session, &p.resources)?;
        if self.id.starts_with("equipment-") {
            let base = p.scene.visible()?;
            let addition = scene
                .instances()
                .iter()
                .find(|i| !base.displays_instance(i.id))?;
            scene.instance_bounds(addition.id)
        } else {
            scene.world_bounds()
        }
    }
    fn standalone(&self) -> bool {
        self.fixture == "blank"
            || self.fixture.starts_with("stock-")
            || self.id.starts_with("equipment-")
    }
    pub fn scene(&self) -> bool {
        matches!(self.mode, Mode::Motion | Mode::Model)
    }
    pub fn drawings(&self) -> bool {
        self.mode == Mode::Drawings
    }
    pub fn setup(&self, app: &mut Application) -> Result<(), Error> {
        use multicad_model::GeometryBackend::Rust;
        app.mode = self.mode;
        if self.id == "add-to-library" {
            *app = Application::welcome(Box::new(ReadOnly))?;
            app.set_library_store(Box::new(ReviewLibrary(false)));
            app.request_open_documents([PathBuf::from("examples/drill-guide.tcd")]);
        }
        if matches!(self.id.as_str(), "mcp" | "mcp-history") {
            app.set_external_control(Box::new(ReadOnly));
        }
        app.set_sketch_queries(Arc::new(|| {
            Ok(Box::new(
                multicad_kernel::NativeRegionQueries::analytic(Default::default())
                    .map_err(|e| e.to_string())?,
            ))
        }));
        if matches!(
            self.id.as_str(),
            "import" | "import-source" | "import-artwork"
        ) {
            app.set_mechanical_import_backend(Arc::new(
                native_import::Backend::with_geometry_backend(Rust),
            ));
        }
        if matches!(self.id.as_str(), "flat" | "front-panel-inspector") {
            app.set_sheet_pattern_backends(Arc::new(|| {
                Box::new(native_sheet::Backend::new(Default::default(), Rust))
            }));
        }
        if self.id == "measure" {
            app.set_measurement_backends(Arc::new(|| {
                Box::new(native_inspection::Backend::with_geometry_backend(Rust))
            }));
        }

        if self.mode == Mode::Motion || self.id == "motion" {
            app.set_assembly_query_backends(Arc::new(|| {
                Box::new(native_assembly::Backend::with_geometry_backend(Rust))
            }));
        }
        if matches!(self.mode, Mode::Export | Mode::Parameters) || self.id == "cut-list" {
            app.set_export_backends(Arc::new(|| {
                Box::new(native_exchange::Backend::with_geometry_backend(Rust))
            }))?;
            app.set_print_backends(Arc::new(|| {
                Box::new(native_print::Backend::with_geometry_backend(Rust))
            }))?;
        }
        if matches!(self.id.as_str(), "sweep" | "loft") {
            let second = if self.id == "sweep" {
                "line 0 0 0 55"
            } else {
                "circle 0 45 4"
            };
            for line in [
                "new-sketch xy",
                "circle 0 0 8",
                "finish-sketch",
                "new-sketch xz",
                second,
                "finish-sketch",
            ] {
                let (command, args) = app.registry.parse_line(line)?;
                app.invoke(command, &args, Channel::CommandLine)?;
            }
        }
        if self.mode == Mode::Sketch {
            app.set_external_query_backends(Arc::new(|| {
                Ok(Box::new(native_external::Backend::with_geometry_backend(
                    Rust,
                )))
            }))?;
            app.mode = Mode::Model;
            for line in [
                "new-sketch xy",
                "rectangle 0 0 80 50",
                "circle 20 25 6",
                "circle 60 25 6",
            ] {
                let (command, args) = app.registry.parse_line(line)?;
                app.invoke(command, &args, Channel::CommandLine)?;
            }
            if self.id == "sketch-symmetric" {
                let (command, args) = app.registry.parse_line("line 40 4 40 46")?;
                app.invoke(command, &args, Channel::CommandLine)?;
            }
            app.current_mut().sketch.request_fit();
        }
        Ok(())
    }
}
fn strings(value: &Value) -> Result<Vec<String>, Error> {
    value
        .as_array()
        .ok_or("Expected recipe array")?
        .iter()
        .map(|s| {
            s.as_str()
                .map(str::to_owned)
                .ok_or_else(|| "Expected recipe text".into())
        })
        .collect()
}
fn key(value: &Value) -> Result<String, Error> {
    let s = value.as_str().ok_or("Missing recipe name")?;
    if s.is_empty()
        || !s
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
    {
        return Err("Invalid recipe name".into());
    }
    Ok(s.into())
}
pub fn run(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    path: &Path,
    out: &Path,
    command_audit: bool,
) -> Result<(), Error> {
    let data: Vec<Value> = serde_json::from_slice(&std::fs::read(path)?)?;
    let mut ids = BTreeSet::new();
    let mut failed = vec![];
    for item in &data {
        let recipe = Recipe {
            command_audit,
            id: key(&item["id"])?,
            fixture: key(&item["fixture"])?,
            mode: Mode::from_stored_name(item["mode"].as_str().ok_or("Missing workspace")?)
                .ok_or("Unknown workspace")?,
            steps: strings(&item["steps"])?,
            expected: strings(&item["expected"])?,
            bounds: serde_json::from_value(item["bounds"].clone())?,
        };
        if recipe.steps.is_empty()
            || recipe
                .expected
                .iter()
                .all(|e| e.is_empty() || e.starts_with('@'))
        {
            return Err(format!(
                "{} needs actions, visible evidence and scene bounds for a model",
                recipe.id
            )
            .into());
        }
        if !ids.insert(recipe.id.clone()) {
            return Err("Repeated recipe".into());
        }
        let source = match recipe.fixture.as_str() {
            "toskcad-logo" => PathBuf::from("assets/branding/toskcad-logo.tcd"),
            _ => PathBuf::from(format!("examples/{}.tcd", recipe.fixture)),
        };
        let project = match recipe.fixture.as_str() {
            "block" => block_project("Practice block", false)?,
            "roll" => fixtures::roll()?,
            "workshop" => {
                project_file::read(
                    &mut std::fs::File::open("tools/fixtures/website-screenshots/workshop.tcd")?,
                    Default::default(),
                    &project_file::supported_capabilities(),
                )?
                .project
            }
            "pair" => block_project("Overlapping parts", true)?,
            "boards" => fixtures::boards(false)?,
            "flush" => fixtures::boards(true)?,
            "wall" => fixtures::wall()?,
            "blank" => project_file::ProjectFile::new(Document::new("New part")?)?,
            stock if stock.starts_with("stock-") => fixtures::stock_only(&stock[6..])?,
            "empty" => project_file::ProjectFile::new(Document::new("Sketch example")?)?,
            "drawing" => project_file::ProjectFile::new(drawing::fixture()?.0.document().clone())?,
            _ => {
                project_file::read(
                    &mut std::fs::File::open(&source)?,
                    Default::default(),
                    &project_file::supported_capabilities(),
                )?
                .project
            }
        };
        let output = out.join(format!("{}.png", recipe.id));
        eprintln!("Rendering {}", recipe.id);
        if let Err(e) = render(device, queue, &project, &source, &output, &recipe) {
            eprintln!("FAILED {}: {e}", recipe.id);
            failed.push(recipe.id);
        }
    }
    if !failed.is_empty() {
        return Err(format!("Failed manual captures: {failed:?}").into());
    }
    Ok(())
}

#[derive(Default)]
pub struct Driver {
    next: usize,
    pause: usize,
    release: Option<(egui::Pos2, bool)>,
    pressed: Option<String>,
    command: Option<Command>,
    settled: Option<Instant>,
}
fn visible(output: &egui::FullOutput) -> Vec<String> {
    output
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Text(t) if s.clip_rect.contains(t.visual_bounding_rect().center()) => {
                Some(t.galley.text().to_owned())
            }
            _ => None,
        })
        .collect()
}
pub(crate) fn select_pointer(pos: egui::Pos2, pressed: bool, extend: bool) -> Vec<egui::Event> {
    let mut input = pointer(pos, pressed);
    if extend {
        for event in &mut input {
            if let egui::Event::PointerButton { modifiers, .. } = event {
                *modifiers = egui::Modifiers::COMMAND;
            }
        }
        input.insert(0, egui::Event::ModifiersChanged(egui::Modifiers::COMMAND));
        if !pressed {
            input.push(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
        }
    }
    input
}
impl Driver {
    pub fn advance(
        &mut self,
        r: &Recipe,
        app: &mut Application,
        output: &egui::FullOutput,
        events: &mut Vec<egui::Event>,
    ) -> Result<bool, Error> {
        if self.pause > 0 {
            self.pause -= 1;
            return Ok(false);
        }
        if let Some((pos, extend)) = self.release.take() {
            *events = select_pointer(pos, false, extend);
            self.pause = 2;
            return Ok(false);
        }
        if let Some(step) = r.steps.get(self.next) {
            self.next += 1;
            self.pause = 2;
            let (op, arg) = step.split_once(':').ok_or("Invalid step")?;
            match op {
                "sketch" => {
                    if !matches!(
                        arg.split_whitespace().next(),
                        Some("new-sketch" | "rectangle" | "rect" | "circle")
                    ) {
                        return Err("Expected sketch geometry".into());
                    }
                    let (command, args) = app.registry.parse_line(arg)?;
                    app.invoke(command, &args, Channel::CommandLine)?;
                }
                "view" => {
                    let (action, args) = app.registry.parse_line(arg)?;
                    if !matches!(action, Command::Extension("camera" | "cutaway")) {
                        return Err("View steps accept camera and cutaway only".into());
                    }
                    app.invoke(action, &args, Channel::CommandLine)?;
                    self.command = Some(action);
                }
                "invoke" => {
                    let tool = app
                        .registry
                        .tool(arg)
                        .ok_or_else(|| format!("Unknown registered tool {arg}"))?;
                    let action = tool.action;
                    if matches!(
                        action,
                        Command::Save
                            | Command::SaveAs
                            | Command::RecoverySnapshot
                            | Command::NewWindow
                            | Command::Open
                            | Command::CloseProject
                    ) || matches!(arg, "export-run" | "print-write" | "blender")
                    {
                        return Err("Use press for external actions".into());
                    }
                    if r.command_audit {
                        let (resolved, args) = app.registry.parse_line(arg)?;
                        if resolved != action {
                            return Err(format!("Ambiguous registry token {arg}").into());
                        }
                        app.invoke(resolved, &args, Channel::CommandLine)?;
                    } else {
                        app.invoke(action, &[], Channel::Ui)?;
                    }
                    self.command = Some(action);
                }
                "open-dxf" => {
                    let file = match arg {
                        "plate" => "crates/multicad-core/tests/fixtures/sketch_import/plate.dxf",
                        "panel" => "website/assets/front-panel-developed.dxf",
                        _ => return Err("Unknown DXF fixture".into()),
                    };
                    app.request_open_documents([PathBuf::from(file)]);
                }
                "import" => {
                    use multicad_ui::mechanical_import::{SourceKind, Target};
                    let p = app.current_mut();
                    let (file, kind, target) = match arg {
                        "step" => (
                            "exchange/freecad-drilled-box.step",
                            SourceKind::Step,
                            Target::New,
                        ),
                        "board" => (
                            "control_desk/control-panel.kicad_pcb",
                            SourceKind::Kicad,
                            Target::New,
                        ),
                        "update" => (
                            "control_desk/control-panel-revB.kicad_pcb",
                            SourceKind::Kicad,
                            Target::Update(
                                p.sketch.mechanical_update_target(p.session.document())?.1,
                            ),
                        ),
                        _ => return Err("Unknown import fixture".into()),
                    };
                    p.sketch.begin_mechanical_import(
                        Arc::new(native_import::Backend::with_geometry_backend(
                            multicad_model::GeometryBackend::Rust,
                        )),
                        kind,
                        Path::new("crates/multicad-app/tests/fixtures").join(file),
                        target,
                    )?;
                }
                "directory" => {
                    if let Some(message) = app.current_mut().exchange.set_directory("/tmp") {
                        return Err(message.into());
                    }
                }
                "wait" => {
                    let p = app.current_mut();
                    let ready = match arg {
                        "saved" => p.path.is_some(),
                        "sketches" => {
                            use multicad_ui::sketch_evaluation::EvaluationStatus;
                            match p.sketch.sketch_evaluation_status() {
                                EvaluationStatus::Ready => true,
                                EvaluationStatus::Pending | EvaluationStatus::Idle => false,
                                status => {
                                    return Err(format!("Sketch evaluation: {status:?}").into());
                                }
                            }
                        }
                        "import" => {
                            let import = p.sketch.mechanical_import();
                            if let Some(message) = import.error() {
                                return Err(message.to_owned().into());
                            }
                            import.can_apply(&p.session)
                        }
                        "print" => p.print.current(&p.session),
                        "export" => visible(output).iter().any(|label| {
                            label.contains("Output checks passed") || label == "Ready to export"
                        }),
                        _ => return Err("Unknown wait condition".into()),
                    };
                    if !ready {
                        self.next -= 1;
                    }
                }
                "cancel" => {
                    use multicad_ui::{exchange::ExportTool, print::PrintTool};
                    let (preview, cancel) = match arg {
                        "print" => (
                            Command::Print(PrintTool::Preview),
                            Command::Print(PrintTool::Cancel),
                        ),
                        "export" => (
                            Command::Export(ExportTool::Preview),
                            Command::Export(ExportTool::Cancel),
                        ),
                        _ => return Err("Unknown cancellation target".into()),
                    };
                    app.invoke(preview, &[], Channel::Ui)?;
                    let p = app.current();
                    if !(if arg == "print" {
                        p.print.pending()
                    } else {
                        p.exchange.pending()
                    }) {
                        return Err("Missing pending preview before cancel".into());
                    }
                    app.invoke(cancel, &[], Channel::Ui)?;
                    self.command = Some(cancel);
                }
                "scroll" => {
                    let pos = control(output, arg)?;
                    *events = vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::MouseWheel {
                            phase: egui::TouchPhase::Move,
                            unit: egui::MouseWheelUnit::Point,
                            delta: egui::vec2(0., -380.),
                            modifiers: egui::Modifiers::NONE,
                        },
                    ];
                    self.pause = 12;
                }
                "draft" => {
                    let p = app.current_mut();
                    let row = p
                        .editor
                        .rows
                        .iter_mut()
                        .find(|r| r.name == "guide_width")
                        .ok_or("Missing guide width parameter")?;
                    row.expression = arg.to_owned();
                    p.editor.refresh_preview(&p.session);
                    if !p.editor.can_apply(&p.session) {
                        return Err("Expected applicable parameter edit".into());
                    }
                }
                "commit-width" => {
                    app.invoke(
                        Command::Parameter,
                        &["guide_width", "mm", arg],
                        Channel::CommandLine,
                    )?;
                }
                "click" | "extend" | "press" | "hover" => {
                    let pos = if let Some(label) = arg.strip_prefix("@last,") {
                        output
                            .shapes
                            .iter()
                            .rev()
                            .find_map(|s| match &s.shape {
                                egui::Shape::Text(t) if t.galley.text() == label => {
                                    Some(t.pos + t.galley.size() * 0.5)
                                }
                                _ => None,
                            })
                            .ok_or_else(|| format!("Missing choice {label}"))?
                    } else if let Some(prefix) = arg.strip_prefix("@prefix,") {
                        let label = visible(output)
                            .into_iter()
                            .find(|s| s.starts_with(prefix))
                            .ok_or_else(|| format!("Missing {prefix}"))?;
                        control(output, &label)?
                    } else if let Some(label) = arg.strip_prefix("@second,") {
                        let mut boxes = output
                            .platform_output
                            .accesskit_update
                            .as_ref()
                            .ok_or("Missing controls")?
                            .nodes
                            .iter()
                            .filter(|(_, n)| {
                                n.role() == egui::accesskit::Role::CheckBox
                                    && n.label().is_some_and(|s| s.starts_with(label))
                            })
                            .filter_map(|(_, n)| n.bounds())
                            .collect::<Vec<_>>();
                        boxes.sort_by(|a, b| a.y0.total_cmp(&b.y0));
                        let b = boxes.get(1).ok_or("Missing second operand")?;
                        egui::pos2(((b.x0 + b.x1) * 0.5) as f32, ((b.y0 + b.y1) * 0.5) as f32)
                    } else if let Some(label) = arg.strip_prefix("@slider,") {
                        // Exercise the real pointer path halfway between the endpoints.
                        let nodes = &output
                            .platform_output
                            .accesskit_update
                            .as_ref()
                            .ok_or("Missing accessible slider controls")?
                            .nodes;
                        let bounds = nodes
                            .iter()
                            .find_map(|(_, slider)| {
                                (slider.role() == egui::accesskit::Role::Slider
                                    && nodes.iter().any(|(id, caption)| {
                                        slider.labelled_by().contains(id)
                                            && caption.value() == Some(label)
                                    }))
                                .then(|| slider.bounds())
                                .flatten()
                            })
                            .ok_or_else(|| format!("Missing slider {label}"))?;
                        egui::pos2(
                            ((bounds.x0 + bounds.x1) * 0.5) as f32,
                            ((bounds.y0 + bounds.y1) * 0.5) as f32,
                        )
                    } else if arg == "@projection" {
                        app.current()
                            .drawings
                            .sheet_point([110., 77.])
                            .ok_or("Missing paper")?
                    } else if let Some(point) = arg.strip_prefix("@xy,") {
                        let (x, y) = point.split_once(',').ok_or("Missing coordinate")?;
                        let pos = egui::pos2(x.parse()?, y.parse()?);
                        if !app
                            .current()
                            .sketch
                            .viewport_rect
                            .is_some_and(|rect| rect.contains(pos))
                        {
                            return Err("Expected point in viewport".into());
                        }
                        pos
                    } else if arg == "@center" {
                        app.current()
                            .sketch
                            .viewport_rect
                            .ok_or("Missing viewport")?
                            .center()
                    } else if matches!(arg, "@corner" | "@top" | "@edge" | "@front") {
                        let sketch = &app.current().sketch;
                        let [x, y, _] = sketch.camera.project(
                            match arg {
                                "@edge" => [40., 0., 30.],
                                "@corner" => [80., 0., 30.],
                                "@front" => [40., 0., 15.],
                                _ => [40., 25., 30.],
                            },
                            sketch.viewport_rect.ok_or("Missing viewport")?,
                        );
                        egui::pos2(x, y)
                    } else {
                        control(output, arg)?
                    };
                    if !egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1360., 860.))
                        .contains(pos)
                    {
                        return Err("Control outside viewport".into());
                    }
                    *events = if op == "hover" {
                        vec![egui::Event::PointerMoved(pos)]
                    } else {
                        select_pointer(pos, true, op == "extend")
                    };
                    if op == "click" || op == "extend" {
                        self.release = Some((pos, op == "extend"));
                    } else {
                        self.pressed = Some(arg.to_owned());
                    }
                }
                "field" => {
                    let pos = field_position(output, arg)?;
                    *events = pointer(pos, true);
                    self.release = Some((pos, false));
                }
                "type" => *events = replace_text(arg),
                "preview" => {
                    let p = app.current_mut();
                    p.sketch
                        .preview_model(&p.session, &p.resources, Channel::Ui)?;
                }
                _ => return Err(format!("Unknown capture step {op}").into()),
            }
            return Ok(false);
        }
        if self.settled.is_none() {
            if r.standalone() {
                let p = app.current_mut();
                let Some(bounds) = r.preview_bounds(p) else {
                    if let Some(message) = p.sketch.model_error() {
                        return Err(message.to_owned().into());
                    }
                    return Ok(false);
                };
                if r.id.starts_with("equipment-") {
                    p.sketch.camera.pitch = 0.48;
                    p.sketch.camera.yaw = 0.36;
                    p.sketch.camera.perspective = false;
                }
                p.sketch.camera.fit(
                    &bounds.map(|p| p.map(|x| x as f32)),
                    p.sketch.viewport_rect.ok_or("Missing viewport")?,
                );
            }
            if self.pressed.is_none() {
                *events = vec![egui::Event::PointerGone];
            }
            self.settled = Some(Instant::now());
            return Ok(false);
        }
        if app.mode() == Mode::Render && !app.render_ready() {
            return Ok(false);
        }
        let labels = visible(output);
        if labels.iter().any(|label| {
            matches!(
                label.as_str(),
                "Building the current schedule…"
                    | "Reading DXF…"
                    | "Building native preview…"
                    | "Generating native preview…"
                    | "Generating drawing…"
                    | "Checking native assembly…"
                    | "Inspecting exact native solids…"
            )
        }) {
            return Ok(false);
        }
        Ok(self.settled.is_some_and(|t| {
            t.elapsed() >= Duration::from_millis(if self.pressed.is_some() { 600 } else { 220 })
        }))
    }
    pub fn verify(
        &self,
        r: &Recipe,
        app: &Application,
        output: &egui::FullOutput,
        dest: &Path,
    ) -> Result<(), Error> {
        let p = app.current();
        let labels = visible(output);
        let geometry = if r.standalone() {
            r.preview_bounds(p)
        } else {
            p.scene.visible().and_then(|s| s.world_bounds())
        };
        let mode = r
            .expected
            .iter()
            .find_map(|s| s.strip_prefix("@mode:"))
            .unwrap_or(r.mode.title());
        if mode != app.mode().title() {
            return Err(format!("Expected {mode}, got {}", app.mode().title()).into());
        }
        if let Some(bounds) = r.bounds {
            let actual = geometry.ok_or("Missing scene bounds")?;
            if !actual
                .into_iter()
                .flatten()
                .zip(bounds.into_iter().flatten())
                .all(|(a, b)| (a - b).abs() < 1e-5)
            {
                return Err(
                    format!("Scene bounds changed: {actual:?}, expected {bounds:?}").into(),
                );
            }
        }
        for label in &labels {
            if label.contains("View placeholder")
                || label.contains("unavailable in this context")
                || label.contains("Unavailable in the current context")
                || label.contains("/var/folders/")
                || label.contains("/Users/")
            {
                return Err(format!("Unpublishable control or path: {label}").into());
            }
        }
        let mut state = json!({"id":r.id,"fixture":r.fixture,"steps":r.steps,"labels":labels,"mode":app.mode().title(),
            "expected":r.expected,"pressed":self.pressed,"geometry":geometry,
            "model":p.sketch.model_label(),"active":p.sketch.model_active(),"preview":p.sketch.model_can_apply(&p.session,&p.resources),
            "selection":p.sketch.selected_solid().is_some(),"error":p.sketch.model_error()});
        if r.command_audit {
            state["controls"] = json!(Application::command_fields(output));
        }
        std::fs::write(
            dest.with_extension("json"),
            serde_json::to_vec_pretty(&state)?,
        )?;
        if let Some(message) = p.sketch.model_error()
            && r.expected.iter().any(|v| v == "@preview")
        {
            return Err(message.to_owned().into());
        }
        if let Some(Command::Draw(draw)) = self.command
            && p.sketch.tool != Some(draw)
        {
            return Err("Incorrect drawing tool".into());
        }
        if r.scene()
            && (geometry.is_none()
                || p.sketch
                    .viewport_rect
                    .is_none_or(|v| v.width() < 400. || v.height() < 300.))
        {
            return Err("Missing visible native scene".into());
        }
        for expected in &r.expected {
            let valid = match expected.as_str() {
                e if e.starts_with("@mode:") => {
                    Some(app.mode().title()) == e.strip_prefix("@mode:")
                }
                e if e.starts_with("@model:") => {
                    p.sketch.model_active()
                        && Some(p.sketch.model_label()) == e.strip_prefix("@model:")
                }
                "@render" => app.render_ready(),
                "@preview" => p.sketch.model_can_apply(&p.session, &p.resources),
                "@selection" => p.sketch.selected_solid().is_some(),
                _ => labels.contains(expected),
            };
            if !valid {
                return Err(format!("Missing required state {expected}").into());
            }
        }
        Ok(())
    }
}
