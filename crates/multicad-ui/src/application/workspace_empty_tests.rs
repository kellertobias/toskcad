use super::{ui_harness::Harness, *};
use multicad_core::{model, project_file};

const SIZES: [egui::Vec2; 2] = [egui::vec2(1360., 860.), egui::vec2(1024., 600.)];

fn assert_visible(h: &mut Harness, caption: &str) {
    let out = h.render(vec![]);
    let count = out
        .shapes
        .iter()
        .filter(|shape| {
            matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == caption
            && shape.clip_rect.contains_rect(text.visual_bounding_rect()))
        })
        .count();
    out.drop_without_applying_deltas();
    assert_eq!(count, 1, "visible instances of {caption}");
}

fn start(h: &mut Harness, label: &str, size: egui::Vec2) {
    if size.x > 1024. {
        h.click_label(label);
        return;
    }
    let out = h.render(vec![]);
    let target = out
        .platform_output
        .accesskit_update
        .as_ref()
        .unwrap()
        .nodes
        .iter()
        .find_map(|(id, node)| (node.label() == Some(label)).then_some(*id));
    out.drop_without_applying_deltas();
    let target = target.expect("the named workspace action");
    let mut traversal = Vec::new();
    for _ in 0..8 {
        h.key(egui::Key::Tab);
        let out = h.render(vec![]);
        let update = out.platform_output.accesskit_update.as_ref().unwrap();
        let focused = update.focus;
        let current_target = update
            .nodes
            .iter()
            .find_map(|(id, node)| (node.label() == Some(label)).then_some(*id));
        let focus_label = update.nodes.iter().find_map(|(id, node)| {
            (*id == focused)
                .then(|| node.label().or(node.value()))
                .flatten()
        });
        if traversal.len() < 8 {
            traversal.push(format!("{focused:?}:{focus_label:?}/{current_target:?}"));
        }
        out.drop_without_applying_deltas();
        if focused == target {
            h.key(egui::Key::Enter);
            return;
        }
    }
    panic!("keyboard could not reach {label} {target:?}: {traversal:?}");
}

fn material() -> Entity {
    Entity::new(
        "Shared birch",
        EntityData::Material {
            density_kg_m3: Some(700.),
            color_rgba: [160, 170, 180, 255],
            section_hatch: None,
        },
    )
}

#[test]
fn empty_model_opens_the_sketch_picker_and_a_populated_model_guides_selection() {
    let mut source = Document::new("Empty model").unwrap();
    source.insert(material()).unwrap();
    let mut populated = Session::new(source.clone()).unwrap();
    let request = model::PrimitiveRequest::new(
        "Solid example",
        model::PrimitiveParameters::Box {
            size: [45., 30., 12.].map(model::length),
            frame: Default::default(),
        },
    );
    let edit =
        model::prepare_primitive(&populated, 0, Actor::local(Channel::Ui), &request).unwrap();
    populated.commit(edit.prepared).unwrap();
    let part = populated.document().get(request.body).unwrap().name.clone();
    let select = "Select an object in the Model Tree or viewport to see its settings, or open a modeling tool.";

    for size in SIZES {
        let mut h = Harness::with_size(source.clone(), size);
        assert_visible(&mut h, "Start your model");
        assert_visible(&mut h, "Sketch");
        assert!(!h.texts().iter().any(|text| text == "Start a sketch"));
        h.click_label("Sketch");
        assert!(h.app.current().sketch.picking);
        assert_eq!(h.app.mode, Mode::Sketch);
        assert!(!h.texts().iter().any(|text| text == "Start your model"));
        assert_eq!(h.app.current().session.document(), &source);
        assert_eq!(h.revision(), 0);

        let mut h = Harness::with_size(populated.document().clone(), size);
        assert_visible(&mut h, select);
        assert!(!h.texts().iter().any(|text| text == "Start your model"));
        h.click_label(&part);
        assert!(
            h.app
                .current()
                .sketch
                .tree_selection_for_tests()
                .contains(&request.body)
        );
        assert!(!h.texts().iter().any(|text| text == select));
        assert_visible(&mut h, "Manufacturing properties");
        let out = h.render(vec![]);
        let tree = out.platform_output.accesskit_update.as_ref().unwrap();
        let button = |label| {
            tree.nodes
                .iter()
                .find_map(|(_, node)| {
                    (node.role() == egui::accesskit::Role::Button && node.label() == Some(label))
                        .then(|| node.bounds())
                        .flatten()
                })
                .unwrap_or_else(|| panic!("Missing accessible Inspector button: {label}"))
        };
        let edit = button("Edit");
        let rename = button("Rename…");
        let edit_box = button("Edit Box");
        assert_eq!(edit.size(), egui::accesskit::Size::new(24., 24.));
        assert!(edit.x0 > rename.x0 && edit.y1 <= rename.y0);
        assert!(rename.width() >= 150.);
        assert_eq!((rename.x0, rename.x1), (edit_box.x0, edit_box.x1));
        assert_eq!(rename.height(), edit_box.height());
        out.drop_without_applying_deltas();
        assert!(!h.texts().iter().any(|text| text == "Edit"));
        assert!(!h.texts().iter().any(|text| text == "Part tags"));
        h.click_label("Edit");
        assert_visible(&mut h, "Part tags");
        assert_eq!(h.app.current().session.document(), populated.document());
    }
}

#[test]
fn empty_model_starts_a_sketch_or_a_box_in_english_and_german() {
    use crate::localization::Language;
    for (language, sketch, box_action, apply) in [
        (Language::English, "Sketch", "Create a box", "Apply"),
        (Language::German, "Skizze", "Quader erstellen", "Übernehmen"),
    ] {
        for size in SIZES {
            let source = Document::new("Starting choices").unwrap();
            let mut h = Harness::with_size(source.clone(), size);
            h.app.set_system_language(language);
            assert_visible(&mut h, sketch);
            assert_visible(&mut h, box_action);
            h.click_label(sketch);
            assert!(h.app.current().sketch.picking);
            assert_eq!(h.revision(), 0);
            let camera = &mut h.app.current_mut().sketch.camera;
            camera.target = [0.; 3];
            camera.yaw = 0.;
            camera.pitch = std::f32::consts::FRAC_PI_2;
            camera.roll = 0.;
            h.frame(vec![]);
            let sketch_host = &h.app.current().sketch;
            let point = sketch_host.camera.project(
                [10., 10., 0.],
                sketch_host.viewport_rect.expect("viewport drawn"),
            );
            h.click_at(egui::pos2(point[0], point[1]));
            h.until("the first sketch", |app| app.current().sketch.editing);
            assert_eq!(h.revision(), 1);
            assert!(
                h.app
                    .current()
                    .session
                    .document()
                    .entities()
                    .any(|entity| { matches!(entity.data, EntityData::Sketch { .. }) })
            );

            let mut h = Harness::with_size(source.clone(), size);
            h.app.set_system_language(language);
            start(&mut h, box_action, size);
            assert!(h.app.current().sketch.primitive_form_active());
            assert_eq!(h.app.current().session.document(), &source);
            h.until("the Box preview", |app| {
                let p = app.current();
                p.sketch.model_can_apply(&p.session, &p.resources)
            });
            h.click_label(apply);
            h.until("the committed Box scene", |app| {
                let p = app.current();
                p.session.revision() == 1
                    && p.scene
                        .is_current(p.session.document().id(), p.session.revision())
            });
            let scene = h.app.current().scene.visible().unwrap();
            assert_eq!(scene.instances().len(), 1);
            let [min, max] = scene.world_bounds().unwrap();
            assert_eq!(
                std::array::from_fn(|axis| max[axis] - min[axis]),
                [100., 60., 20.]
            );
            h.app.invoke(Command::Undo, &[], Channel::Ui).unwrap();
            assert_eq!(h.app.current().session.document(), &source);
        }
    }
}

#[test]
fn model_start_guide_can_be_dismissed_once_or_hidden_after_restart() {
    use crate::preferences::{PreferenceStore, Preferences};
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Default)]
    struct Store(Arc<Mutex<Option<Preferences>>>);
    impl PreferenceStore for Store {
        fn load(&mut self) -> Result<Option<Preferences>, String> {
            Ok(self.0.lock().unwrap().clone())
        }
        fn save(&mut self, preferences: &Preferences) -> Result<(), String> {
            *self.0.lock().unwrap() = Some(preferences.clone());
            Ok(())
        }
    }

    for size in SIZES {
        let store = Store::default();
        let mut h = Harness::with_size(Document::new("First project").unwrap(), size);
        h.app.set_preference_store(Box::new(store.clone()));
        for caption in ["Start your model", "Dismiss", "Never show this again"] {
            assert_visible(&mut h, caption);
        }
        h.click_label("Dismiss");
        assert!(!h.texts().iter().any(|text| text == "Start your model"));
        assert!(h.app.enabled(Command::NewSketch));
        assert_eq!(h.revision(), 0);
        assert!(store.0.lock().unwrap().is_none());

        h.app.invoke(Command::New, &[], Channel::Ui).unwrap();
        h.app
            .invoke(Command::Mode(Mode::Model), &[], Channel::Ui)
            .unwrap();
        h.until("the second project's scene", |app| {
            let project = app.current();
            project
                .scene
                .is_current(project.session.document().id(), project.session.revision())
        });
        assert_visible(&mut h, "Start your model");
        h.click_label("Never show this again");
        assert_visible(&mut h, "Start your model");
        assert!(!h.app.preferences().hide_model_start_guide);
        h.click_label("Dismiss");
        assert!(h.app.preferences().hide_model_start_guide);
        assert!(!h.texts().iter().any(|text| text == "Start your model"));
        drop(h);

        let mut restarted = Harness::with_size(Document::new("After restart").unwrap(), size);
        restarted.app.set_preference_store(Box::new(store));
        assert!(restarted.app.preferences().hide_model_start_guide);
        assert!(
            !restarted
                .texts()
                .iter()
                .any(|text| text == "Start your model")
        );
        assert!(restarted.app.enabled(Command::NewSketch));
    }
}

#[test]
fn empty_materials_creates_a_shared_draft_and_existing_definitions_can_be_selected() {
    let mut populated = Document::new("Existing materials").unwrap();
    populated.insert(material()).unwrap();
    let empty = Document::new("First material").unwrap();
    for size in SIZES {
        let mut h = Harness::with_size(empty.clone(), size);
        h.app
            .invoke(Command::Extension("materials"), &[], Channel::Ui)
            .unwrap();
        assert_visible(&mut h, "No material definitions yet");
        assert_visible(&mut h, "Create your first material");
        let out = h.render(vec![]);
        let empty_row = out
            .shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text)
                    if text.galley.text() == "No materials"
                        && clipped.clip_rect.contains_rect(text.visual_bounding_rect()) =>
                {
                    Some((text, clipped.clip_rect))
                }
                _ => None,
            })
            .expect("visible empty material row");
        let (text, clip) = empty_row;
        // The category body is indented inside the sidebar scroll area.
        assert!((text.visual_bounding_rect().center().x - clip.center().x).abs() <= 16.);
        assert_eq!(
            text.galley.job.sections[0].format.color,
            h.ctx.style_of(h.ctx.theme()).visuals.weak_text_color()
        );
        out.drop_without_applying_deltas();
        h.click_label("Panel stock");
        for _ in 0..12 {
            h.render(vec![]).drop_without_applying_deltas();
        }
        assert_eq!(
            h.texts()
                .iter()
                .filter(|label| *label == "No materials")
                .count(),
            2
        );
        h.click_label("Panel stock");
        for _ in 0..12 {
            h.render(vec![]).drop_without_applying_deltas();
        }
        assert_visible(&mut h, "No materials");
        for duplicate in [
            "No definitions yet",
            "Choose or create a reusable definition.",
            "Select a definition to see its sample.",
        ] {
            assert!(!h.texts().iter().any(|text| text == duplicate));
        }
        start(&mut h, "Create your first material", size);
        assert!(h.app.current().sketch.material_library().dirty());
        assert_eq!(h.revision(), 0);
        assert_eq!(h.app.current().session.document(), &empty);
        assert_visible(&mut h, "Configuration");
        assert!(!h.texts().iter().any(|text| text == "No materials"));
        assert!(
            !h.texts()
                .iter()
                .any(|text| text == "Create your first material")
        );
        h.click_label("Apply");
        h.until("the saved material", |app| {
            app.current().session.revision() == 1
        });
        assert!(
            h.app
                .current()
                .session
                .document()
                .entities()
                .any(|entity| matches!(entity.data, EntityData::Material { .. }))
        );

        let mut h = Harness::with_size(populated.clone(), size);
        h.app
            .invoke(Command::Extension("materials"), &[], Channel::Ui)
            .unwrap();
        assert_visible(&mut h, "No definition selected");
        assert_visible(&mut h, "Shared birch");
        assert!(!h.texts().iter().any(|text| text == "No materials"));
        assert!(
            !h.texts()
                .iter()
                .any(|text| text == "Create your first material")
        );
        h.click_label("Shared birch");
        assert_visible(&mut h, "Configuration");
        assert_visible(&mut h, "Preview");
        assert_visible(&mut h, "700 kg/m³");
        assert!(
            !h.texts()
                .iter()
                .any(|text| text == "No definition selected")
        );
        assert_eq!(h.app.current().session.document(), &populated);
    }
}

#[test]
fn empty_exports_create_a_draft_and_saved_outputs_expose_their_controls_when_selected() {
    let bytes = include_bytes!("../../../../examples/front-panel.tcd");
    let fixture = project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project;
    let empty = Document::new("First export").unwrap();
    for size in SIZES {
        let mut h = Harness::with_size(empty.clone(), size);
        h.app
            .invoke(Command::Mode(Mode::Export), &[], Channel::Ui)
            .unwrap();
        assert_visible(&mut h, "No saved outputs yet");
        assert_visible(&mut h, "Create your first export");
        for duplicate in [
            "Choose a saved set or create one.",
            "Choose a saved export or use Add export in the ribbon.",
        ] {
            assert!(!h.texts().iter().any(|text| text == duplicate));
        }
        start(&mut h, "Create your first export", size);
        assert!(h.app.current().exchange.dirty());
        assert_visible(&mut h, "Output settings");
        assert_visible(&mut h, "Save set");
        assert!(!h.texts().iter().any(|text| text == "No saved outputs yet"));
        assert_eq!(h.app.current().session.document(), &empty);
        assert_eq!(h.revision(), 0);

        let mut h = Harness::with_size(fixture.document.clone(), size);
        h.app.current_mut().resources = fixture.resources.clone();
        h.app
            .invoke(Command::Mode(Mode::Export), &[], Channel::Ui)
            .unwrap();
        assert_visible(&mut h, "No output selected");
        assert!(
            !h.texts()
                .iter()
                .any(|text| text == "Create your first export")
        );
        h.click_label("Front panel drawings");
        assert_visible(&mut h, "Output settings");
        assert_visible(&mut h, "Output preview");
        assert!(!h.texts().iter().any(|text| text == "No output selected"));
        assert_eq!(h.app.current().session.document(), &fixture.document);
        assert_eq!(h.revision(), 0);
    }
}

#[test]
fn an_unselected_saved_print_plate_counts_as_an_output() {
    use multicad_core::exchange::{PrintPlateDefinition, prepare_print_plate};

    let mut session = Session::new(Document::new("Saved print layout").unwrap()).unwrap();
    let plate = EntityId::new();
    let prepared = prepare_print_plate(
        &session,
        0,
        Actor::local(Channel::Ui),
        plate,
        "Saved print plate",
        &PrintPlateDefinition::default(),
    )
    .unwrap();
    session.commit(prepared).unwrap();
    let mut h = Harness::with_size(session.document().clone(), SIZES[1]);
    h.app
        .invoke(Command::Mode(Mode::Export), &[], Channel::Ui)
        .unwrap();
    assert_visible(&mut h, "No output selected");
    assert!(
        !h.texts()
            .iter()
            .any(|text| text == "Create your first export")
    );
    h.click_label("Saved print plate");
    assert_visible(&mut h, "Print plate settings");
    assert_eq!(h.app.current().plate.selected(), Some(plate));
    assert_eq!(h.app.current().session.document(), session.document());
}
