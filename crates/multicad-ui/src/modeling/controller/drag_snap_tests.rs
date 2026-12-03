//! Primitive corner drags driven through real egui input and the production
//! native model worker (CAD-401). Every drag state the pointer can reach must
//! leave a draft that the native validation accepts.
use super::*;
use crate::{camera::Camera, modeling::native_fixture::NativeBackend};
use egui::{Event, Pos2, Rect, Vec2};
use multicad_core::{document::Document, model::ResolvedPrimitive};
use std::time::{Duration, Instant};

const SIZE: Vec2 = Vec2::new(800., 600.);

pub(super) struct PrimitiveHarness {
    pub session: Session,
    pub controller: ModelToolController,
    ctx: egui::Context,
    pub camera: Camera,
    pub rect: Rect,
    pub modifiers: egui::Modifiers,
}

impl PrimitiveHarness {
    pub fn new(camera: Camera) -> Self {
        let session = Session::new(Document::new("Primitive drag limits").unwrap()).unwrap();
        let mut controller = ModelToolController::default();
        controller.set_backend(Box::new(NativeBackend::new()));
        controller
            .begin_primitive(
                &session,
                &Default::default(),
                ModelingTool::Box,
                Channel::Ui,
            )
            .unwrap();
        let mut harness = Self {
            session,
            controller,
            ctx: egui::Context::default(),
            camera,
            rect: Rect::from_min_size(Pos2::ZERO, SIZE),
            modifiers: egui::Modifiers::NONE,
        };
        harness.wait();
        harness
    }
    pub fn screen(&self, p: [f64; 3]) -> Pos2 {
        let s = self.camera.project(p.map(|v| v as f32), self.rect);
        Pos2::new(s[0], s[1])
    }
    pub fn frame(&mut self, mut events: Vec<Event>) -> bool {
        let (camera, rect) = (self.camera, self.rect);
        events.insert(0, Event::ModifiersChanged(self.modifiers));
        let mut owned = false;
        self.ctx
            .run_ui(
                egui::RawInput {
                    focused: true,
                    screen_rect: Some(rect),
                    events,
                    ..Default::default()
                },
                |ui| {
                    ui.interact(
                        rect,
                        ui.id().with("viewport"),
                        egui::Sense::click_and_drag(),
                    );
                    owned = self.controller.primitive_viewport(
                        ui,
                        &self.session,
                        &Default::default(),
                        camera,
                        rect,
                        true,
                    );
                },
            )
            .drop_without_applying_deltas();
        owned
    }
    pub fn press(&mut self, pos: Pos2) {
        let modifiers = self.modifiers;
        assert!(
            self.frame(vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers,
                },
            ]),
            "the corner handle must own the press"
        );
    }
    pub fn drag(&mut self, pos: Pos2) {
        self.frame(vec![Event::PointerMoved(pos)]);
    }
    pub fn release(&mut self, pos: Pos2) {
        let modifiers = self.modifiers;
        self.frame(vec![Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers,
        }]);
    }
    /// Wait for the native receipt of the current draft.
    pub fn wait(&mut self) {
        let until = Instant::now() + Duration::from_secs(30);
        while self.controller.pending() && Instant::now() < until {
            self.controller.poll(&self.session, &Default::default());
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(!self.controller.pending(), "native preview did not settle");
    }
    /// Preview the current draft natively and require that it validates.
    pub fn assert_valid_preview(&mut self, state: &str) {
        self.controller
            .preview(&self.session, &Default::default(), Channel::Ui)
            .unwrap_or_else(|error| panic!("{state}: draft request refused: {error}"));
        self.wait();
        assert_eq!(self.controller.error, None, "{state}");
        assert!(
            self.controller
                .preview_visible(&self.session, &Default::default()),
            "{state}: native preview did not validate"
        );
        if !self.controller.transform_dragging() {
            assert!(
                self.controller
                    .can_apply(&self.session, &Default::default()),
                "{state}: validated draft cannot be applied"
            );
        }
    }
    pub fn shape(&self) -> ResolvedPrimitive {
        let Some(ModelRequest::Primitive(request)) =
            self.controller.request_for_tests(&self.session)
        else {
            panic!("primitive request");
        };
        request
            .parameters
            .resolve(self.session.parameters())
            .unwrap()
    }
    pub fn box_shape(&self) -> ([f64; 3], [f64; 3]) {
        let ResolvedPrimitive::Box { size_mm, frame } = self.shape() else {
            panic!("box remains a box");
        };
        (size_mm, frame.origin)
    }
}

/// Top view on the XY plane with an irregular zoom so pointer positions map
/// to long decimal millimetre values.
pub(super) fn top_camera(scale: f32) -> Camera {
    Camera {
        roll: 0.0,
        yaw: 0.,
        pitch: std::f32::consts::FRAC_PI_2,
        scale,
        target: [53.17, 29.41, 0.],
        perspective: false,
    }
}

#[test]
fn every_free_primitive_drag_state_previews_natively_without_arithmetic_errors() {
    let mut h = PrimitiveHarness::new(top_camera(3.713));
    h.assert_valid_preview("opened");
    let corner = h.screen([100., 60., 20.]);
    let low = h.screen([0., 0., 20.]);
    h.press(corner);
    // Start of the drag: below the movement threshold, then a first move.
    h.drag(corner + egui::vec2(1.3, 0.7));
    h.assert_valid_preview("drag start");
    h.drag(corner + egui::vec2(37.31, -11.93));
    h.assert_valid_preview("unrounded drag");
    // Through zero size onto the opposite corner, then across it.
    h.drag(low);
    h.assert_valid_preview("zero size");
    let (size, _) = h.box_shape();
    assert!(size.iter().all(|v| *v > 0.), "{size:?}");
    h.drag(low - egui::vec2(41.77, -23.19));
    h.assert_valid_preview("across the start point");
    let (size, _) = h.box_shape();
    assert!(size.iter().all(|v| *v > 0.), "{size:?}");
    // Far outside the viewport and outside model bounds.
    h.drag(Pos2::new(1.0e7, -3.3e6));
    h.assert_valid_preview("far away");
    h.drag(Pos2::new(f32::MAX, f32::MIN));
    h.assert_valid_preview("extreme pointer");
    // Back into a regular size and release.
    let back = h.screen([123.456_789, 71.234_567, 20.]);
    h.drag(back);
    h.release(back);
    h.assert_valid_preview("released");
}

#[test]
fn off_plane_perspective_drag_keeps_the_last_valid_draft() {
    let mut camera = Camera {
        roll: 0.0,
        yaw: 0.6,
        pitch: 0.9,
        scale: 3.1,
        target: [50., 30., 10.],
        perspective: true,
    };
    camera.fit(
        &[[0., 0., 0.], [100., 60., 20.]],
        Rect::from_min_size(Pos2::ZERO, SIZE),
    );
    let mut h = PrimitiveHarness::new(camera);
    let corner = h.screen([100., 60., 20.]);
    h.press(corner);
    h.drag(corner + egui::vec2(17.3, 9.1));
    h.assert_valid_preview("perspective drag");
    let before = h.box_shape();
    // Far above the horizon the pointer ray misses the drag plane.
    h.drag(Pos2::new(corner.x, -5.0e5));
    let feedback = h.controller.primitive_drag_feedback().unwrap().to_owned();
    assert!(
        feedback.contains("keeping the last valid size"),
        "{feedback}"
    );
    assert_eq!(h.box_shape(), before);
    h.assert_valid_preview("off plane");
    h.drag(Pos2::new(corner.x + 3.0e5, 4.0e5));
    h.assert_valid_preview("far below");
    h.drag(corner + egui::vec2(17.3, 9.1));
    assert_eq!(h.box_shape(), before);
    h.release(corner + egui::vec2(17.3, 9.1));
    h.assert_valid_preview("released");
}

#[test]
fn a_dragged_primitive_commits_as_one_undo_step_with_the_shown_dimensions() {
    let mut h = PrimitiveHarness::new(top_camera(3.713));
    let corner = h.screen([100., 60., 20.]);
    h.press(corner);
    let target = corner + egui::vec2(51.7, -33.3);
    h.drag(target);
    h.release(target);
    h.assert_valid_preview("released");
    let (size, origin) = h.box_shape();
    let revision = h.session.revision();
    let parts = h
        .controller
        .apply(&mut h.session, &Default::default())
        .unwrap();
    assert_eq!(parts.len(), 1);
    assert_eq!(h.session.revision(), revision + 1);
    let stored = model::read_primitive(h.session.document(), parts[0].feature).unwrap();
    let ResolvedPrimitive::Box {
        size_mm,
        frame: stored_frame,
    } = stored.parameters.resolve(h.session.parameters()).unwrap()
    else {
        panic!("box")
    };
    assert_eq!((size_mm, stored_frame.origin), (size, origin));
    h.session
        .undo(h.session.revision(), Actor::local(Channel::Ui))
        .unwrap();
    assert!(h.session.document().entities().next().is_none());
}

/// The host's per-frame grid report, as `SketchEditor` sends it.
fn show_grid(h: &mut PrimitiveHarness, base_mm: f64) -> f64 {
    let step = crate::viewport::grid_step(h.camera, h.rect, base_mm).unwrap();
    h.controller.set_drag_grid(Some(step));
    step
}

fn assert_on_grid(values: &[f64], step: f64) {
    for value in values {
        let units = value / step;
        assert_eq!(
            units.round() * step,
            *value,
            "{value} is not a multiple of {step}"
        );
    }
}

#[test]
fn primitive_corner_drags_snap_bit_exactly_to_the_displayed_grid_at_two_zoom_levels() {
    // Zoomed in: the floor grid shows 10 mm.
    let mut h = PrimitiveHarness::new(top_camera(3.713));
    assert_eq!(show_grid(&mut h, 10.), 10.);
    let corner = h.screen([100., 60., 20.]);
    h.press(corner);
    // The reported drag: 91.393323 × 41.678413 becomes exactly 90 × 40.
    let target = h.screen([91.393_323, 41.678_413, 20.]);
    h.drag(target);
    let feedback = h.controller.primitive_drag_feedback().unwrap().to_owned();
    let spacing = format!("grid {}", crate::preferences::format_mm(10.));
    assert!(feedback.contains(&spacing), "{feedback}");
    assert!(feedback.contains("Shift for free"), "{feedback}");
    h.release(target);
    assert_eq!(h.box_shape(), ([90., 40., 20.], [0.; 3]));
    h.assert_valid_preview("10 mm grid");
    // The low corner moves the position onto grid lines too.
    let low = h.screen([0., 0., 20.]);
    h.press(low);
    let target = h.screen([-23.4, -17.8, 20.]);
    h.drag(target);
    h.release(target);
    assert_eq!(h.box_shape(), ([110., 60., 20.], [-20., -20., 0.]));
    h.assert_valid_preview("moved low corner");
    // Dragging through and across the opposite corner stops one step short.
    let high = h.screen([90., 40., 20.]);
    h.press(high);
    h.drag(h.screen([-80., -70., 20.]));
    let (size, origin) = h.box_shape();
    assert_eq!((size, origin), ([10., 10., 20.], [-20., -20., 0.]));
    h.release(h.screen([-80., -70., 20.]));
    h.assert_valid_preview("one step");

    // Zoomed out: the floor grid coarsens to 100 mm and snapping follows it.
    let mut h = PrimitiveHarness::new(top_camera(0.5));
    assert_eq!(show_grid(&mut h, 10.), 100.);
    let corner = h.screen([100., 60., 20.]);
    h.press(corner);
    let target = h.screen([391.393_323, 241.678_413, 20.]);
    h.drag(target);
    let feedback = h.controller.primitive_drag_feedback().unwrap().to_owned();
    let spacing = format!("grid {}", crate::preferences::format_mm(100.));
    assert!(feedback.contains(&spacing), "{feedback}");
    h.release(target);
    // The fixed 20 mm height is not dragged and is kept.
    assert_eq!(h.box_shape(), ([400., 200., 20.], [0.; 3]));
    h.assert_valid_preview("100 mm grid");
}

#[test]
fn shift_frees_the_grid_and_typed_dimensions_override_the_snap() {
    let mut h = PrimitiveHarness::new(top_camera(3.713));
    show_grid(&mut h, 10.);
    let corner = h.screen([100., 60., 20.]);
    h.modifiers = egui::Modifiers::SHIFT;
    h.press(corner);
    let target = h.screen([91.393_323, 41.678_413, 20.]);
    h.drag(target);
    let feedback = h.controller.primitive_drag_feedback().unwrap().to_owned();
    assert!(feedback.contains("free (Shift)"), "{feedback}");
    h.release(target);
    let (size, origin) = h.box_shape();
    assert_eq!(origin, [0.; 3]);
    // Free sizes follow the pointer at the 0.001 mm resolution.
    for (value, pointer) in size[..2].iter().zip([91.393_323, 41.678_413]) {
        assert!((value - pointer).abs() < 0.05, "{size:?}");
        assert_ne!(value % 10., 0., "{size:?}");
        assert_eq!((value * 1000.).round() / 1000., *value, "{size:?}");
    }
    h.assert_valid_preview("free drag");

    // Releasing Shift mid-drag snaps again.
    h.press(h.screen([size[0], size[1], 20.]));
    let target = h.screen([131.7, 48.2, 20.]);
    h.drag(target);
    h.modifiers = egui::Modifiers::NONE;
    h.drag(target + egui::vec2(0.5, 0.));
    h.release(target + egui::vec2(0.5, 0.));
    assert_eq!(h.box_shape(), ([130., 50., 20.], [0.; 3]));

    h.assert_valid_preview("snapped again");

    // Add Primitive opens the corner inputs with Width focused; a typed
    // width is kept exactly while the grid is shown.
    let mut h = PrimitiveHarness::new(top_camera(3.713));
    show_grid(&mut h, 10.);
    h.frame(vec![]);
    h.frame(vec![]);
    assert!(h.controller.viewport_dimension_input_focused());
    h.frame(vec![Event::Text("91.393323".into())]);
    h.frame(vec![]);
    assert_eq!(h.box_shape(), ([91.393_323, 60., 20.], [0.; 3]));
    h.assert_valid_preview("typed width");
    let parts = h
        .controller
        .apply(&mut h.session, &Default::default())
        .unwrap();
    let stored = model::read_primitive(h.session.document(), parts[0].feature).unwrap();
    let ResolvedPrimitive::Box { size_mm, .. } =
        stored.parameters.resolve(h.session.parameters()).unwrap()
    else {
        panic!("box")
    };
    assert_eq!(size_mm, [91.393_323, 60., 20.]);
}

struct ExtrudeHarness {
    session: Session,
    controller: ModelToolController,
    ctx: egui::Context,
    camera: Camera,
    rect: Rect,
    modifiers: egui::Modifiers,
    scene: Option<std::sync::Arc<crate::viewport::Scene>>,
}

impl ExtrudeHarness {
    /// A 30 × 20 mm rectangle on XY, Extrude open with the default 10 mm,
    /// seen obliquely at the given zoom.
    fn new(scale: f32) -> Self {
        Self::with_document(scale, Document::new("Extrude snap").unwrap())
    }
    /// The same profile beside an existing 30 × 20 × `height` box whose
    /// faces the viewport reports as the canonical scene.
    fn with_box(scale: f32, height: f64) -> Self {
        let mut session = Session::new(Document::new("Extrude face snap").unwrap()).unwrap();
        let request = model::PrimitiveRequest::new(
            "Existing body",
            model::PrimitiveParameters::Box {
                size: [30., 20., height].map(model::length),
                frame: model::PrimitiveFrame {
                    origin: [40., 0., 0.].map(model::length),
                    ..Default::default()
                },
            },
        );
        let prepared = model::prepare_primitive(
            &session,
            session.revision(),
            Actor::local(Channel::Ui),
            &request,
        )
        .unwrap();
        session.commit(prepared.prepared).unwrap();
        let mut h = Self::with_document(scale, session.document().clone());
        let compiled = multicad_model::Compiler::default()
            .compile_with_backend(
                h.session.document(),
                h.session.revision(),
                multicad_model::GeometryBackend::Rust,
                None,
            )
            .unwrap();
        let scene =
            crate::modeling::native_fixture::scene(h.session.document(), compiled.snapshot(), 1)
                .unwrap();
        h.scene = Some(scene);
        h
    }
    fn with_document(scale: f32, document: Document) -> Self {
        use multicad_core::{constraint_sketch::source::Source, sketch::Datum, sketch_regions};
        let (sketch, edits) = Source::create(Datum::Xy, "Snap profile").unwrap();
        let document = document.edited(&edits).unwrap();
        let mut source = Source::read(&document, sketch).unwrap().0;
        source.add_rectangle([0., 0.], [30., 20.]).unwrap();
        let profiles = sketch_regions::extract(&source)
            .regions
            .iter()
            .map(|region| region.intent())
            .collect();
        let document = document
            .edited(&source.replace(&document, sketch).unwrap())
            .unwrap();
        let session = Session::new(document).unwrap();
        let mut controller = ModelToolController::default();
        controller.set_backend(Box::new(NativeBackend::new()));
        controller
            .begin(&session, &Default::default(), sketch, profiles, Channel::Ui)
            .unwrap();
        controller.set_profile_guide(crate::modeling::ProfileGuide {
            sketch,
            frame: multicad_core::sketch::Frame {
                origin: [0., 0., 0.],
                u: [1., 0., 0.],
                v: [0., 1., 0.],
                n: [0., 0., 1.],
            },
            anchor: [15., 10.],
            lines: vec![],
        });
        Self {
            session,
            controller,
            ctx: egui::Context::default(),
            camera: Camera {
                roll: 0.0,
                yaw: 0.6,
                pitch: 0.5,
                scale,
                target: [15., 10., 10.],
                perspective: false,
            },
            rect: Rect::from_min_size(Pos2::ZERO, SIZE),
            modifiers: egui::Modifiers::NONE,
            scene: None,
        }
    }
    fn screen(&self, p: [f64; 3]) -> Pos2 {
        let s = self.camera.project(p.map(|v| v as f32), self.rect);
        Pos2::new(s[0], s[1])
    }
    /// One viewport frame with the host's grid report and modifier state.
    fn frame(&mut self, mut events: Vec<Event>) -> PlacementViewportResult {
        let (camera, rect) = (self.camera, self.rect);
        events.insert(0, Event::ModifiersChanged(self.modifiers));
        let mut result = None;
        self.controller
            .set_drag_grid(crate::viewport::grid_step(camera, rect, 10.));
        self.controller.set_drag_scene(self.scene.as_deref());
        self.ctx
            .run_ui(
                egui::RawInput {
                    focused: true,
                    screen_rect: Some(rect),
                    events,
                    ..Default::default()
                },
                |ui| {
                    let _ = ui.allocate_exact_size(SIZE, egui::Sense::click_and_drag());
                    result = Some(
                        self.controller
                            .operation_viewport(
                                ui,
                                &mut self.session,
                                &Default::default(),
                                OperationViewport {
                                    camera,
                                    rect,
                                    start_allowed: true,
                                },
                            )
                            .unwrap(),
                    );
                },
            )
            .drop_without_applying_deltas();
        result.unwrap()
    }
    fn button(&mut self, p: [f64; 3], pressed: bool) {
        let pos = self.screen(p);
        let modifiers = self.modifiers;
        self.frame(vec![
            Event::PointerMoved(pos),
            Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers,
            },
        ]);
    }
    fn drag(&mut self, p: [f64; 3]) {
        let pos = self.screen(p);
        self.frame(vec![Event::PointerMoved(pos)]);
    }
    fn value(&self) -> f64 {
        self.controller.operation.entry.as_ref().unwrap().value()
    }
    fn typed(&mut self, text: &str) {
        self.frame(vec![
            Event::Text(text.into()),
            Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            },
        ]);
    }
    fn settle(&mut self) -> Option<ModelToolOutcome> {
        let until = Instant::now() + Duration::from_secs(30);
        while Instant::now() < until {
            if let Some(outcome) = self.frame(vec![]).outcome {
                return Some(outcome);
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        panic!("native preview did not settle: {:?}", self.controller.error);
    }
    fn stored_distance(&self) -> f64 {
        let document = self.session.document();
        let extrusion = document
            .entities()
            .find_map(|entity| model::read_extrude(document, entity.id).ok())
            .expect("one committed extrusion");
        let model::Extent::OneSided {
            end: model::Termination::Distance { distance },
        } = extrusion.parameters.extent
        else {
            panic!("one-sided distance")
        };
        distance
            .value_in(multicad_core::parameters::Unit::Millimeter, None)
            .unwrap()
    }
}

#[test]
fn extrude_distance_drags_snap_bit_exactly_to_the_displayed_grid_at_two_zoom_levels() {
    let mut h = ExtrudeHarness::new(3.713);
    assert_eq!(crate::viewport::grid_step(h.camera, h.rect, 10.), Some(10.));
    h.button([15., 10., 10.], true);
    h.drag([15., 10., 31.37]);
    assert_eq!(h.value(), 30.);
    let label = h.controller.operation_snap_label().unwrap();
    assert!(label.contains(&format!("grid {}", crate::preferences::format_mm(10.))));
    assert!(label.contains("Shift for free"), "{label}");
    // Reversed across the start plane snaps the same way and never to zero.
    h.drag([15., 10., 2.9]);
    assert_eq!(h.value(), 10.);
    h.drag([15., 10., -2.9]);
    assert_eq!(h.value(), -10.);
    h.drag([15., 10., -26.2]);
    assert_eq!(h.value(), -30.);
    h.drag([15., 10., 48.6]);
    assert_eq!(h.value(), 50.);
    h.button([15., 10., 48.6], false);
    let revision = h.session.revision();
    h.typed("");
    assert!(matches!(h.settle(), Some(ModelToolOutcome::Applied(_))));
    assert_eq!(h.session.revision(), revision + 1);
    assert_eq!(h.stored_distance(), 50.);

    // Zoomed out the grid shows 100 mm and the distance follows it.
    let mut h = ExtrudeHarness::new(0.5);
    assert_eq!(
        crate::viewport::grid_step(h.camera, h.rect, 10.),
        Some(100.)
    );
    h.button([15., 10., 10.], true);
    h.drag([15., 10., 263.7]);
    assert_eq!(h.value(), 300.);
    h.drag([15., 10., -137.]);
    assert_eq!(h.value(), -100.);
    let label = h.controller.operation_snap_label().unwrap();
    assert!(label.contains(&format!("grid {}", crate::preferences::format_mm(100.))));
    h.button([15., 10., -137.], false);
    h.typed("");
    assert!(matches!(h.settle(), Some(ModelToolOutcome::Applied(_))));
    assert_eq!(h.stored_distance(), -100.);
}

#[test]
fn shift_frees_the_extrude_distance_and_typed_values_override_the_snap() {
    let mut h = ExtrudeHarness::new(3.713);
    h.modifiers = egui::Modifiers::SHIFT;
    h.button([15., 10., 10.], true);
    h.drag([15., 10., 31.37]);
    let free = h.value();
    assert!((free - 31.37).abs() < 0.05, "{free}");
    assert_ne!(free % 10., 0.);
    assert_eq!((free * 1000.).round() / 1000., free);
    assert!(
        h.controller
            .operation_snap_label()
            .unwrap()
            .starts_with("free (Shift)")
    );
    // Releasing Shift during the same drag snaps again.
    h.modifiers = egui::Modifiers::NONE;
    h.drag([15., 10., 31.4]);
    assert_eq!(h.value(), 30.);
    assert_on_grid(&[h.value()], 10.);
    // Typing takes over exactly, even with the grid shown.
    h.typed("31.37");
    assert!(matches!(h.settle(), Some(ModelToolOutcome::Applied(_))));
    assert_eq!(h.stored_distance(), 31.37);
}

#[test]
fn extrude_distance_drags_snap_to_existing_face_planes_before_the_grid() {
    let mut h = ExtrudeHarness::with_box(3.713, 43.);
    h.frame(vec![]);
    let offsets = h
        .controller
        .drag_plane_offsets([15., 10., 0.], [0., 0., 1.]);
    assert!(offsets.contains(&43.), "{offsets:?}");
    h.button([15., 10., 10.], true);
    // Near the 43 mm top face of the other body: the face beats the grid.
    h.drag([15., 10., 41.6]);
    assert_eq!(h.value(), 43.);
    assert!(
        h.controller
            .operation_snap_label()
            .unwrap()
            .starts_with("face plane")
    );
    // Away from the face the grid applies again.
    h.drag([15., 10., 31.4]);
    assert_eq!(h.value(), 30.);
    assert!(
        h.controller
            .operation_snap_label()
            .unwrap()
            .starts_with("grid")
    );
    // Shift releases the face as well as the grid.
    h.modifiers = egui::Modifiers::SHIFT;
    h.drag([15., 10., 41.6]);
    let free = h.value();
    assert!(free != 43. && (free - 41.6).abs() < 0.05, "{free}");
    h.modifiers = egui::Modifiers::NONE;
    h.drag([15., 10., 44.1]);
    assert_eq!(h.value(), 43.);
    h.button([15., 10., 44.1], false);
    h.typed("");
    assert!(matches!(h.settle(), Some(ModelToolOutcome::Applied(_))));
    assert_eq!(h.stored_distance(), 43.);
}
