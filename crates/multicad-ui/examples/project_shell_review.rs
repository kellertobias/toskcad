//! Render production Project or Architecture UI offscreen with a real native project.
//! This creates no window and provides no macOS interaction acceptance evidence.
#[allow(dead_code)]
#[path = "../../multicad-app/src/modeling.rs"]
mod modeling;
#[allow(dead_code)]
#[path = "../../multicad-app/src/assembly_inspection.rs"]
mod native_assembly;
#[allow(dead_code)]
#[path = "../../multicad-app/src/drawings.rs"]
mod native_drawings;
#[allow(dead_code)]
#[path = "../../multicad-app/src/exchange.rs"]
mod native_exchange;
#[allow(dead_code)]
#[path = "../../multicad-app/src/external_queries.rs"]
mod native_external;
#[allow(dead_code)]
#[path = "../../multicad-app/src/mechanical_imports.rs"]
mod native_import;
#[allow(dead_code)]
#[path = "../../multicad-app/src/inspection.rs"]
mod native_inspection;
#[allow(dead_code)]
#[path = "../../multicad-app/src/print.rs"]
mod native_print;
#[allow(dead_code)]
#[path = "../../multicad-app/src/sheet_pattern.rs"]
mod native_sheet;

use native_assembly as assembly_inspection;
use native_drawings as drawings;
use native_exchange as exchange;
use native_external as external_queries;
use native_import as mechanical_imports;
use native_inspection as inspection;
use native_print as print;
use native_sheet as sheet_pattern;
#[path = "../../multicad-app/src/capture/mod.rs"]
mod capture;
use capture::{
    Error, ReadOnly, ReviewLibrary, Surface, block_project, control, field_position, pointer,
    replace_text, wait,
};
use eframe::{egui, wgpu};
use multicad_core::project_file;
use multicad_ui::{
    application::Application, architecture_navigation::Category, registry::Mode,
    viewport::SceneStamp,
};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
#[derive(Clone, Copy)]
enum Review {
    Project,
    Model,
    Architecture(Option<Category>),
    ArchitecturePlan,
    WebsiteApartment,
    MoveFace,
    CompoundCutout(bool),
    WoodBox(bool),
    FdmAid,
    Materials(u8),
    Drawings(u8),
    DrawingInspector { selected_view: bool },
}
impl Review {
    fn name(self) -> String {
        match self {
            Self::Project => "project".into(),
            Self::Model => "model".into(),
            Self::DrawingInspector { selected_view } => if selected_view {
                "model-view-inspector"
            } else {
                "sheet-inspector"
            }
            .into(),
            Self::Drawings(kind) => [
                "drawing-sidebar",
                "drawing-other-book",
                "drawing-pdf-dialog",
            ][kind as usize]
                .into(),
            Self::FdmAid => "fdm-aid".into(),
            Self::Materials(kind) => {
                ["materials-sheet", "materials-profile", "materials-preview"][kind as usize].into()
            }
            Self::WoodBox(omitted) => if omitted {
                "wood-box-omitted-side"
            } else {
                "wood-box-open-top"
            }
            .into(),
            Self::Architecture(None) => "architecture-root".into(),
            Self::MoveFace => "move-face".into(),
            Self::WebsiteApartment => "apartment".into(),
            Self::ArchitecturePlan => "architecture-plan".into(),
            Self::CompoundCutout(plan) => if plan {
                "compound-cutout-plan"
            } else {
                "compound-cutout-3d"
            }
            .into(),
            Self::Architecture(Some(category)) => {
                format!("architecture-{}", category.label().to_ascii_lowercase())
            }
        }
    }
}
struct Capture<'a> {
    source: &'a Path,
    output: &'a Path,
    size: [u32; 2],
    density: f32,
    review: Review,
}
fn render(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    file: &project_file::ProjectFile,
    capture: Capture<'_>,
) -> Result<Option<SceneStamp>, Error> {
    let Capture {
        source,
        output,
        size,
        density,
        review,
    } = capture;
    let mut app = Application::with_document(Box::new(ReadOnly), file.document.clone())?;
    app.current_mut().resources = file.resources.clone();
    app.current_mut().path = Some(source.to_path_buf());

    app.set_library_store(Box::new(ReviewLibrary(false)));
    let native_model = matches!(
        review,
        Review::Model
            | Review::Architecture(_)
            | Review::ArchitecturePlan
            | Review::WebsiteApartment
            | Review::MoveFace
            | Review::CompoundCutout(_)
            | Review::WoodBox(_)
            | Review::FdmAid
    );
    let materials = matches!(review, Review::Materials(_));

    let drawing = matches!(
        review,
        Review::Drawings(_) | Review::DrawingInspector { .. }
    );
    if drawing {
        app.mode = Mode::Drawings;
        use multicad_model::GeometryBackend::Rust;
        app.set_drawing_backends(Arc::new(|| {
            Box::new(native_drawings::Backend::with_geometry_backend(Rust))
        }));
        app.set_export_backends(Arc::new(|| {
            Box::new(native_exchange::Backend::with_geometry_backend(Rust))
        }))?;
        app.current_mut()
            .exchange
            .set_directory(std::env::temp_dir().to_str().unwrap());
    }
    if native_model || materials {
        if native_model {
            app.mode = Mode::Model;
        }
        app.set_scene_backends(Arc::new(|| Box::new(modeling::Backend::new())));
        app.set_model_backends(Arc::new(|| Box::new(modeling::Backend::new())));
    }
    let source_hash = project_file::ContentHash::document(app.current().session.document())?;
    let mut routes: std::collections::VecDeque<_> = match review {
        Review::MoveFace => [
            "Selection · Auto",
            "Faces (surfaces)",
            "Top face",
            "Move / Copy",
            "Z offset",
        ]
        .into_iter()
        .collect(),
        Review::Project | Review::Model => [].into_iter().collect(),
        Review::DrawingInspector { selected_view } => std::iter::once("A1 · Plate overview")
            .chain(selected_view.then_some("Top projection"))
            .collect(),
        Review::Drawings(0) => ["A1 · Plate overview"].into_iter().collect(),
        Review::Drawings(1) => ["H1 · Fastener schedule"].into_iter().collect(),
        Review::Drawings(_) => ["A1 · Plate overview", "Export as PDF"]
            .into_iter()
            .collect(),
        Review::Materials(0) => ["Materials", "Steel sheet 2"].into_iter().collect(),
        Review::Materials(1) => ["Materials", "Steel tube 30x20x2"].into_iter().collect(),
        Review::Materials(_) => ["Materials", "New material"].into_iter().collect(),
        Review::WoodBox(_) => ["Wood"].into_iter().collect(),
        Review::FdmAid => ["Other"].into_iter().collect(),
        Review::Architecture(None) | Review::WebsiteApartment => {
            ["Architecture"].into_iter().collect()
        }
        Review::ArchitecturePlan | Review::CompoundCutout(true) => {
            ["Architecture", "2D plan"].into_iter().collect()
        }
        Review::CompoundCutout(false) => ["Architecture"].into_iter().collect(),
        Review::Architecture(Some(category)) => {
            ["Architecture", category.label()].into_iter().collect()
        }
    };
    let mut release = None;
    let mut events = vec![];
    let mut fitted = false;
    let mut fitted_at = None;
    let mut stable = 0;
    let mut initial_scene = None;
    let mut wood_face_omitted = false;
    let mut tool_opened = false;
    let mut tool_preview_requested = false;
    let mut material_preview_frame = None;
    let mut drawing_settled_at = None;
    let started = Instant::now();
    let context = egui::Context::default();
    multicad_ui::theme::configure(&context);
    context.enable_accesskit();
    if matches!(review, Review::DrawingInspector { .. }) && size[0] == 1024 {
        context.data_mut(|data| {
            data.insert_persisted(
                egui::Id::new("drawing-inspector"),
                egui::PanelState {
                    outer_rect: egui::Rect::from_min_max(
                        egui::pos2(size[0] as f32 - 180., 0.),
                        egui::pos2(size[0] as f32, size[1] as f32),
                    ),
                },
            );
        });
    }
    let mut surface = Surface::new(device, size, density);
    let mut index = 0;
    loop {
        if started.elapsed() > Duration::from_secs(120) {
            let library = app.current().sketch.material_library();
            return Err(format!("Native offscreen view did not become ready: material draft={}, pending={}, error={:?}", library.dirty(), library.pending(), library.error()).into());
        }
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(size[0] as f32, size[1] as f32),
            )),
            focused: true,
            time: Some(started.elapsed().as_secs_f64()),
            events: std::mem::take(&mut events),
            ..Default::default()
        };
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .expect("root viewport")
            .native_pixels_per_point = Some(density);
        let mut output = context.run_ui(input, |ui| app.show(ui));
        if material_preview_frame.is_some_and(|frame| index == frame + 4) {
            let library = app.current().sketch.material_library();
            eprintln!(
                "Material capture state: draft={}, pending={}, can_preview={}, can_apply={}, error={:?}",
                library.dirty(),
                library.pending(),
                library.can_preview(&app.current().session),
                library.can_apply(&app.current().session, &app.current().resources),
                library.error()
            );
        }
        if matches!(review, Review::Materials(2))
            && tool_preview_requested
            && let Some(error) = app.current().sketch.material_library().error()
        {
            let error = format!("Native material preview: {error}");
            output.textures_delta.clear();
            return Err(error.into());
        }
        if materials && stable >= 2 {
            let check = || -> Result<(), Error> {
                if egui::PanelState::load(&context, egui::Id::new("ribbon")).is_some() {
                    return Err("Project Materials restored a ribbon".into());
                }
                let metadata =
                    egui::PanelState::load(&context, egui::Id::new("parameters-metadata"))
                        .ok_or("Missing metadata sidebar")?
                        .outer_rect;
                for label in [
                    "Apply and Rebuild",
                    "Discard Edit",
                    "Preview",
                    "Undo",
                    "Redo",
                    "Parameters",
                    "Materials",
                ] {
                    let center = control(&output, label)?;
                    if center.y >= size[1] as f32 || center.x >= metadata.left() {
                        return Err(format!("Clipped or misplaced Project control {label}").into());
                    }
                }
                if matches!(review, Review::Materials(2)) {
                    let library = app.current().sketch.material_library();
                    if !library.can_apply(&app.current().session, &app.current().resources) {
                        return Err("Native material preview did not authorize Apply".into());
                    }
                    let scene = library
                        .preview_scene(&app.current().session, &app.current().resources)
                        .ok_or("Missing material preview scene")?;
                    if scene.instances().len() != 3 {
                        return Err("Material preview lost a fixture Part".into());
                    }
                    if !output.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Callback(callback) if callback.rect.height() > 160. && callback.rect.right() <= metadata.left())) {
                        return Err("Native material preview is missing or crosses the metadata sidebar".into());
                    }
                } else {
                    for label in if matches!(review, Review::Materials(0)) {
                        ["Thickness", "K factor"]
                    } else {
                        ["Stock length", "Wall"]
                    } {
                        if !output.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == label && shape.clip_rect.contains_rect(egui::Rect::from_min_size(text.pos, text.galley.size())))) {
                            return Err(format!("Clipped stock definition input {label}").into());
                        }
                    }
                }
                Ok(())
            };
            if let Err(error) = check() {
                output.textures_delta.clear();
                return Err(error);
            }
        }
        if tool_opened && matches!(review, Review::CompoundCutout(_)) && stable >= 2 {
            let check = || -> Result<(), Error> {
                let (callback_index, viewport) = output
                    .shapes
                    .iter()
                    .enumerate()
                    .filter_map(|(i, shape)| {
                        if let egui::epaint::Shape::Callback(callback) = &shape.shape {
                            Some((i, callback.rect))
                        } else {
                            None
                        }
                    })
                    .max_by(|a, b| a.1.area().total_cmp(&b.1.area()))
                    .ok_or("Native viewport callback is missing")?;
                let source = multicad_core::model::compound_cutouts(&file.document)
                    .next()
                    .ok_or("Missing compound source")?;
                let definition =
                    multicad_core::model::read_compound_cutout(&file.document, source.id)?;
                let mut occupied: Vec<egui::Rect> = vec![];
                for index in 0..definition.boxes.len() {
                    let label = format!("Box {}", index + 1);
                    let (paint_index, bounds) = output
                        .shapes
                        .iter()
                        .enumerate()
                        .find_map(|(i, shape)| {
                            if let egui::epaint::Shape::Text(text) = &shape.shape {
                                (text.galley.job.text == label && viewport.contains(text.pos)).then(
                                    || (i, egui::Rect::from_min_size(text.pos, text.galley.size())),
                                )
                            } else {
                                None
                            }
                        })
                        .ok_or_else(|| format!("{label} is missing from the native viewport"))?;
                    if paint_index <= callback_index {
                        return Err(format!("{label} is painted behind the native solids").into());
                    }
                    if occupied.iter().any(|other| other.intersects(bounds)) {
                        return Err("Compound box labels overlap".into());
                    }
                    occupied.push(bounds);
                }
                for label in ["Add box", "Move box", "Resize box", "Remove box"] {
                    let visible = output.shapes.iter().any(|shape| {
                        if let egui::epaint::Shape::Text(text) = &shape.shape {
                            let bounds = egui::Rect::from_min_size(text.pos, text.galley.size());
                            text.galley.job.text == label
                                && shape.clip_rect.contains(bounds.min)
                                && shape.clip_rect.contains(bounds.max)
                        } else {
                            false
                        }
                    });
                    if !visible {
                        return Err(format!("{label} is clipped in the compound inspector").into());
                    }
                }
                Ok(())
            };
            if let Err(error) = check() {
                output.textures_delta.clear();
                return Err(error);
            }
        }
        if tool_opened && matches!(review, Review::WoodBox(_)) && stable >= 2 {
            for label in [
                "Left", "Right", "Front", "Back", "Bottom", "Top", "Preview", "Apply", "Cancel",
            ] {
                let visible = output.shapes.iter().any(|shape| {
                    if let egui::epaint::Shape::Text(text) = &shape.shape {
                        let bounds = egui::Rect::from_min_size(text.pos, text.galley.size());
                        text.galley.job.text == label
                            && shape.clip_rect.contains(bounds.min)
                            && shape.clip_rect.contains(bounds.max)
                    } else {
                        false
                    }
                });
                if !visible {
                    output.textures_delta.clear();
                    return Err(format!("Wood Box control clipped: {label}").into());
                }
            }
        }
        if tool_opened && matches!(review, Review::WoodBox(_)) && stable >= 2 {
            let check = || -> Result<(), Error> {
                let (callback_index, viewport) = output
                    .shapes
                    .iter()
                    .enumerate()
                    .filter_map(|(i, shape)| {
                        if let egui::epaint::Shape::Callback(callback) = &shape.shape {
                            Some((i, callback.rect))
                        } else {
                            None
                        }
                    })
                    .max_by(|a, b| a.1.area().total_cmp(&b.1.area()))
                    .ok_or("Missing Wood Box native callback")?;
                let mut occupied: Vec<egui::Rect> = vec![];
                let left = if matches!(review, Review::WoodBox(true)) {
                    "Left (off)"
                } else {
                    "Left"
                };
                for label in [left, "Right", "Front", "Back", "Bottom", "Top (off)"] {
                    let (index, bounds) = output
                        .shapes
                        .iter()
                        .enumerate()
                        .find_map(|(i, shape)| {
                            if let egui::epaint::Shape::Text(text) = &shape.shape {
                                (text.galley.job.text == label && viewport.contains(text.pos)).then(
                                    || (i, egui::Rect::from_min_size(text.pos, text.galley.size())),
                                )
                            } else {
                                None
                            }
                        })
                        .ok_or_else(|| format!("Missing native Wood Box label {label}"))?;
                    if index <= callback_index
                        || !viewport.contains(bounds.min)
                        || !viewport.contains(bounds.max)
                        || occupied.iter().any(|other| other.intersects(bounds))
                    {
                        return Err(format!(
                            "Clipped, overlapping or obscured Wood Box label {label}"
                        )
                        .into());
                    }
                    occupied.push(bounds);
                }
                Ok(())
            };
            if let Err(error) = check() {
                output.textures_delta.clear();
                return Err(error);
            }
        }
        if tool_opened && matches!(review, Review::FdmAid) && stable >= 2 {
            let check = || -> Result<(), Error> {
                let (callback_index, viewport) = output
                    .shapes
                    .iter()
                    .enumerate()
                    .filter_map(|(index, shape)| {
                        if let egui::epaint::Shape::Callback(callback) = &shape.shape {
                            Some((index, callback.rect))
                        } else {
                            None
                        }
                    })
                    .max_by(|a, b| a.1.area().total_cmp(&b.1.area()))
                    .ok_or("Missing FDM native callback")?;
                let guide = match app.current().sketch.fdm_aid_kind() {
                    Some(multicad_core::model::AidKind::Bridge) => "Bridge ·",
                    Some(multicad_core::model::AidKind::Support) => "Support ·",
                    _ => return Err("Project has no bridge or removable support".into()),
                };
                for prefix in [guide, "Native bounds:"] {
                    let found = output.shapes.iter().enumerate().any(|(index, shape)| {
                        if let egui::epaint::Shape::Text(text) = &shape.shape {
                            let bounds = egui::Rect::from_min_size(text.pos, text.galley.size());
                            index > callback_index
                                && text.galley.job.text.starts_with(prefix)
                                && viewport.contains(bounds.min)
                                && viewport.contains(bounds.max)
                        } else {
                            false
                        }
                    });
                    if !found {
                        return Err(
                            format!("Missing, clipped or obscured FDM guide {prefix}").into()
                        );
                    }
                }
                if control(&output, "Tab").is_ok() {
                    return Err("The retired Tab control was rendered".into());
                }
                for label in ["Bridge", "Support", "Apply", "Cancel"] {
                    let center = control(&output, label)?;
                    if center.y >= size[1] as f32 || center.y < 0. {
                        return Err(format!("Clipped FDM control {label}").into());
                    }
                }
                Ok(())
            };
            if let Err(error) = check() {
                output.textures_delta.clear();
                return Err(error);
            }
        }
        let drawing_ready = if matches!(review, Review::DrawingInspector { .. }) {
            let project = app.current();
            match project.drawings.preview_outcome(&project.session) {
                Some(Ok(count)) => count > 0,
                Some(Err(error)) => {
                    output.textures_delta.clear();
                    return Err(error.into());
                }
                None => false,
            }
        } else {
            !drawing || (started.elapsed() >= Duration::from_secs(1) && !output.shapes.iter().any(|s| matches!(&s.shape, egui::epaint::Shape::Text(t) if t.galley.job.text == "Generating drawing…")))
        };
        let ready = drawing_ready
            && (!native_model
                || app.current().scene.is_current(
                    app.current().session.document().id(),
                    app.current().session.revision(),
                ) && app.current().scene.visible().is_some());
        if native_model && ready && !fitted {
            initial_scene = app.current().scene.visible().map(|scene| scene.stamp());
            if matches!(review, Review::MoveFace) {
                app.current_mut().sketch.camera = multicad_ui::camera::Camera {
                    target: [40., 25., 20.],
                    yaw: 0.65,
                    pitch: 0.55,
                    scale: 5.5,
                    perspective: false,
                    ..Default::default()
                };
            } else {
                app.current_mut().sketch.request_fit();
            }
            fitted = true;
            fitted_at = Some(Instant::now());
        }
        if ready
            && index >= 5
            && (!native_model
                || fitted_at
                    .is_some_and(|time: Instant| time.elapsed() >= Duration::from_millis(500)))
        {
            if let Some(pos) = release.take() {
                events = pointer(pos, false);
            } else if matches!(review, Review::MoveFace) && !tool_opened {
                // Let any opened popover or inspector settle before clicking its next field.
                tool_opened = true;
            } else if let Some(label) = routes.pop_front() {
                tool_opened = false;
                let position = if matches!(review, Review::MoveFace) && label == "Top face" {
                    let sketch = &app.current().sketch;
                    let [x, y, _] = sketch.camera.project(
                        [40., 25., 30.],
                        sketch.viewport_rect.ok_or("Missing viewport")?,
                    );
                    Ok(egui::pos2(x, y))
                } else if matches!(review, Review::MoveFace) && label == "Z offset" {
                    field_position(&output, "Z")
                } else if matches!(
                    review,
                    Review::DrawingInspector {
                        selected_view: true
                    }
                ) && label == "Top projection"
                {
                    app.current()
                        .drawings
                        .sheet_point([110., 77.])
                        .ok_or_else(|| "No paper coordinates for the native projection".into())
                } else {
                    control(&output, label)
                };
                let pos = match position {
                    Ok(pos) => pos,
                    Err(error) => {
                        output.textures_delta.clear();
                        return Err(error);
                    }
                };
                events = pointer(pos, true);
                release = Some(pos);
            } else if matches!(review, Review::MoveFace) && !tool_preview_requested {
                if app.current().sketch.model_label() != "Move face" {
                    return Err("Face edit did not activate".into());
                }
                events = replace_text("10");
                tool_preview_requested = true;
            } else if matches!(review, Review::Materials(2)) && !tool_preview_requested {
                // New material is created after the left actions were painted.
                // Wait for their enabled state before queuing a pointer press.
                let enabled = output
                    .platform_output
                    .accesskit_update
                    .as_ref()
                    .is_some_and(|update| {
                        update.nodes.iter().any(|(_, node)| {
                            node.label() == Some("Preview")
                                && !node.is_disabled()
                                && node.bounds().is_some_and(|b| b.y1 - b.y0 >= 30.)
                        })
                    });
                if enabled {
                    let pos = control(&output, "Preview")?;
                    events = pointer(pos, true);
                    release = Some(pos);
                    tool_preview_requested = true;
                    material_preview_frame = Some(index);
                }
            } else if matches!(
                review,
                Review::CompoundCutout(_) | Review::WoodBox(_) | Review::FdmAid
            ) && !tool_opened
            {
                let source = if matches!(review, Review::FdmAid) {
                    file.document
                        .entities()
                        .find(|entity| {
                            multicad_core::model::read_aid(&file.document, entity.id).is_ok_and(
                                |aid| aid.shape.kind() != multicad_core::model::AidKind::Tab,
                            )
                        })
                        .ok_or("Project has no bridge or removable support")?
                        .id
                } else if matches!(review, Review::WoodBox(_)) {
                    multicad_core::model::wood_boxes(&file.document)
                        .next()
                        .ok_or("Project has no Wood Box")?
                        .id
                } else {
                    multicad_core::model::compound_cutouts(&file.document)
                        .next()
                        .ok_or("Project has no compound Cutout")?
                        .id
                };
                let active = app.current_mut();
                active.sketch.begin_feature_edit(
                    &active.session,
                    &active.resources,
                    &active.scene,
                    source,
                    multicad_core::commands::Channel::Ui,
                )?;
                active.sketch.request_fit();
                tool_opened = true;
                fitted_at = Some(Instant::now());
            } else if matches!(review, Review::WoodBox(true)) && !wood_face_omitted {
                let pos = control(&output, "Left")?;
                events = pointer(pos, true);
                release = Some(pos);
                wood_face_omitted = true;
            } else if matches!(review, Review::CompoundCutout(_) | Review::WoodBox(_))
                && !tool_preview_requested
            {
                let pos = control(&output, "Preview")?;
                events = pointer(pos, true);
                release = Some(pos);
                tool_preview_requested = true;
            } else {
                if stable == 0 {
                    if matches!(review, Review::WebsiteApartment) {
                        // Frame the actual scene before painting its screen-space floor list.
                        let camera = &mut app.current_mut().sketch.camera;
                        camera.pitch = 0.88;
                        camera.zoom(230.);
                    }
                    events = vec![egui::Event::PointerGone];
                }
                if drawing {
                    let context_ready = match review {
                        Review::DrawingInspector { selected_view } => selected_view == output.shapes.iter().any(|shape| matches!(
                            &shape.shape, egui::Shape::Text(text) if text.galley.text() == "Parts shown"
                        )),
                        _ => true,
                    };
                    if context_ready
                        && drawing_settled_at
                            .get_or_insert_with(Instant::now)
                            .elapsed()
                            >= Duration::from_millis(500)
                    {
                        stable += 1;
                    }
                } else if matches!(review, Review::Materials(2)) {
                    if app
                        .current()
                        .sketch
                        .material_library()
                        .can_apply(&app.current().session, &app.current().resources)
                    {
                        stable += 1;
                    } else {
                        stable = 0;
                    }
                } else if !matches!(
                    review,
                    Review::CompoundCutout(_)
                        | Review::WoodBox(_)
                        | Review::FdmAid
                        | Review::MoveFace
                ) || app
                    .current()
                    .sketch
                    .model_can_apply(&app.current().session, &app.current().resources)
                {
                    stable += 1;
                } else {
                    stable = 0;
                }
            }
        }
        surface.paint(device, queue, &context, output);
        index += 1;
        if ready && routes.is_empty() && release.is_none() && events.is_empty() && stable >= 4 {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let current_scene = app.current().scene.visible().map(|scene| scene.stamp());
    if native_model && current_scene != initial_scene {
        return Err("Category navigation regenerated the native scene".into());
    }
    if project_file::ContentHash::document(app.current().session.document())? != source_hash
        || app.current().session.revision() != 0
    {
        return Err("Offscreen navigation mutated the source".into());
    }

    surface.save(device, queue, output)?;
    Ok(current_scene)
}
fn main() -> Result<(), Error> {
    let mut args = std::env::args_os().skip(1);
    let source = PathBuf::from(
        args.next()
            .ok_or("Usage: project_shell_review PROJECT.tcd OUTPUT_DIRECTORY")?,
    );
    let output = PathBuf::from(args.next().ok_or("Missing output directory")?);
    let review_mode = match args.next() {
        None => 0,
        Some(arg) if arg == "--architecture" => 1,
        Some(arg) if arg == "--architecture-views" => 2,
        Some(arg) if arg == "--compound-cutout" => 3,
        Some(arg) if arg == "--wood-box" => 4,
        Some(arg) if arg == "--fdm-aid" => 5,
        Some(arg) if arg == "--materials" => 6,
        Some(arg) if arg == "--drawings" => 7,
        Some(arg) if arg == "--drawing-inspector" => 8,
        Some(arg) if arg == "--model" => 9,
        Some(arg) if arg == "--website-apartment" => 10,
        Some(arg) if arg == "--move-face" => 11,
        Some(arg) if arg == "--manual" => 12,
        Some(arg) if arg == "--command-audit" => 13,
        _ => {
            return Err(
                "Expected optional --command-audit, --manual, --move-face, --website-apartment, --model, --architecture, --architecture-views, --compound-cutout, --wood-box, --fdm-aid, --materials, --drawings or --drawing-inspector"
                    .into(),
            );
        }
    };
    if args.next().is_some() {
        return Err("Unexpected argument".into());
    }
    if review_mode == 12 && !output.exists() {
        return capture::run(&source, &output);
    }
    std::fs::create_dir_all(&output)?;
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = wait(instance.request_adapter(&Default::default()))?;
    let (device, queue) = wait(adapter.request_device(&Default::default()))?;
    if matches!(review_mode, 12 | 13) {
        return capture::recipes(&device, &queue, &source, &output, review_mode == 13);
    }
    let project = if review_mode == 11 {
        block_project("Move a face", false)?
    } else {
        project_file::read(
            &mut std::fs::File::open(&source)?,
            Default::default(),
            &project_file::supported_capabilities(),
        )?
        .project
    };
    let mut images = vec![];
    let reviews: Vec<_> = if review_mode == 1 {
        std::iter::once(Review::Architecture(None))
            .chain(Category::ALL.map(|c| Review::Architecture(Some(c))))
            .collect()
    } else if review_mode == 2 {
        vec![Review::Architecture(None), Review::ArchitecturePlan]
    } else if review_mode == 3 {
        vec![Review::CompoundCutout(false), Review::CompoundCutout(true)]
    } else if review_mode == 4 {
        vec![Review::WoodBox(false), Review::WoodBox(true)]
    } else if review_mode == 5 {
        vec![Review::FdmAid]
    } else if review_mode == 7 {
        vec![
            Review::Drawings(0),
            Review::Drawings(1),
            Review::Drawings(2),
        ]
    } else if review_mode == 8 {
        vec![
            Review::DrawingInspector {
                selected_view: false,
            },
            Review::DrawingInspector {
                selected_view: true,
            },
        ]
    } else if review_mode == 11 {
        vec![Review::MoveFace]
    } else if review_mode == 10 {
        vec![Review::WebsiteApartment]
    } else if review_mode == 9 {
        vec![Review::Model]
    } else if review_mode == 6 {
        vec![
            Review::Materials(0),
            Review::Materials(1),
            Review::Materials(2),
        ]
    } else {
        vec![Review::Project]
    };
    let sizes: &[_] = if matches!(review_mode, 10 | 11) {
        &[([1360, 860], 2.)]
    } else if review_mode == 8 {
        &[([1024, 600], 1.), ([1360, 860], 1.)]
    } else if review_mode == 9 {
        &[([1360, 860], 1.)]
    } else {
        &[([1100, 700], 1.), ([1360, 860], 1.), ([1360, 860], 2.)]
    };
    for &(size, density) in sizes {
        for review in &reviews {
            let name = format!(
                "{}-{}x{}-{}x.png",
                review.name(),
                size[0],
                size[1],
                density as u32
            );
            let destination = output.join(&name);
            let stamp = render(
                &device,
                &queue,
                &project,
                Capture {
                    source: &source,
                    output: &destination,
                    size,
                    density,
                    review: *review,
                },
            )?;
            images.push(serde_json::json!({"file":name,"logical_size":size,"pixels_per_point":density,"native_scene":stamp.map(|stamp|serde_json::json!({"document":stamp.document,"revision":stamp.revision,"generation":stamp.generation}))}));
            println!("Rendered {name}");
        }
    }
    let report = serde_json::json!({"source":source,"document":project.document.id(),"gpu":format!("{:?}",adapter.get_info()),"images":images,"evidence":"Offscreen rendering of production Application/egui controls with real project data. No native window or macOS interaction."});
    std::fs::write(
        output.join("report.json"),
        serde_json::to_vec_pretty(&report)?,
    )?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}
