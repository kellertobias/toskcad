//! The native FDM placement surface picker on planar and curved faces.
use super::super::ModelForm;
use crate::{
    camera::Camera,
    egui,
    modeling::{ModelToolController, native_fixture},
    navigation::AxisView,
    viewport::{Scene, SurfacePoint},
};
use multicad_core::{
    commands::{Actor, Channel, Session},
    document::{Document, EntityId},
    model::{self, PrimitiveFrame, PrimitiveParameters, PrimitiveRequest, length},
    project_file::ContentHash,
};
use multicad_model::Compiler;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

fn add(s: &mut Session, request: &PrimitiveRequest) {
    let p = model::prepare_primitive(s, s.revision(), Actor::local(Channel::Ui), request).unwrap();
    s.commit(p.prepared).unwrap();
}
/// The review's knob (radius 8 at (100, 50, 1)) and a neighbour block
/// 2 mm off its -X side at x 80–90.
fn fixture() -> (Session, EntityId, EntityId) {
    let mut s = Session::new(Document::new("FDM placement").unwrap()).unwrap();
    let knob = PrimitiveRequest::new(
        "Knob",
        PrimitiveParameters::Cylinder {
            radius: length(8.),
            height: length(6.),
            frame: PrimitiveFrame {
                origin: [length(100.), length(50.), length(1.)],
                ..Default::default()
            },
        },
    );
    add(&mut s, &knob);
    let block = PrimitiveRequest::new(
        "Neighbour",
        PrimitiveParameters::Box {
            size: [length(10.), length(10.), length(5.)],
            frame: PrimitiveFrame {
                origin: [length(80.), length(45.), length(0.)],
                ..Default::default()
            },
        },
    );
    add(&mut s, &block);
    (s, knob.body, block.body)
}
fn canonical(s: &Session) -> Arc<Scene> {
    let model = Compiler::default()
        .compile(s.document(), s.revision())
        .unwrap();
    native_fixture::scene(s.document(), model.snapshot(), 0).unwrap()
}
fn rect() -> egui::Rect {
    egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900., 600.))
}
/// Look along an axis at `target`, which lands at the viewport centre.
fn camera(view: AxisView, target: [f32; 3]) -> Camera {
    let mut c = Camera {
        target,
        scale: 20.,
        ..Default::default()
    };
    c.orient(view);
    c
}
#[test]
fn a_crowding_bridge_is_shown_but_cannot_apply_and_cancel_is_source_neutral() {
    let (mut session, knob, neighbour) = fixture();
    let far = PrimitiveRequest::new(
        "Other anchor",
        PrimitiveParameters::Box {
            size: [length(10.), length(10.), length(5.)],
            frame: PrimitiveFrame {
                origin: [length(65.), length(45.), length(0.)],
                ..Default::default()
            },
        },
    );
    add(&mut session, &far);
    let source = ContentHash::document(session.document()).unwrap();
    let revision = session.revision();
    let mut controller = ModelToolController::default();
    controller.set_backend(Box::new(native_fixture::NativeBackend::new()));
    controller
        .begin_fdm_aid(&session, &Default::default(), &[knob], Channel::Ui)
        .unwrap();
    let Some(ModelForm::FdmAid(panel)) = controller.form.as_mut() else {
        panic!("FDM form");
    };
    let surface = |x, normal| SurfacePoint {
        point_mm: [x, 50., 4.],
        normal,
        exact_plane: true,
    };
    panel
        .pick_surface(session.document(), knob, surface(93., [-1., 0., 0.]))
        .unwrap();
    panel
        .pick_surface(session.document(), far.body, surface(74., [1., 0., 0.]))
        .unwrap();
    controller
        .preview(&session, &Default::default(), Channel::Ui)
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while controller.pending() && Instant::now() < deadline {
        controller.poll(&session, &Default::default());
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(!controller.pending(), "native worker did not reply");
    let review = controller.fdm_review().expect("native review");
    let native = review.result.as_ref().unwrap();
    assert_eq!(native.crowded.len(), 1);
    assert_eq!(native.crowded[0].0, neighbour);
    let blocked = review.blocked.expect("blocked");
    assert!(blocked.contains("Neighbour"), "{blocked}");
    assert!(
        controller
            .display_scene(&session, &Default::default())
            .is_some()
    );
    assert!(!controller.can_apply(&session, &Default::default()));
    let error = controller
        .apply(&mut session, &Default::default())
        .unwrap_err();
    assert!(error.contains("fit clearance"), "{error}");
    controller.cancel();
    assert!(!controller.fdm_aid_active());
    assert_eq!(ContentHash::document(session.document()).unwrap(), source);
    assert_eq!(session.revision(), revision);
}

#[test]
fn a_face_pick_gives_the_exact_plane_point_and_outward_normal() {
    use crate::viewport::{PickFilter, PickOptions};
    let (s, knob, block) = fixture();
    let scene = canonical(&s);
    let pick = |camera: Camera| {
        let hit = scene
            .pick_screen_with(
                camera,
                rect(),
                rect().center(),
                PickOptions {
                    filter: PickFilter::Faces,
                    ..Default::default()
                },
            )
            .expect("face hit");
        (hit.instance, scene.surface_at(&hit).unwrap())
    };
    // An oblique look at the neighbour's -Y face.
    for view in [AxisView::NegativeY, AxisView::PositiveY] {
        let mut camera = camera(view, [85., 45., 2.5]);
        camera.yaw += 0.3;
        camera.pitch += 0.2;
        let (part, surface) = pick(camera);
        if part != block || surface.normal[1] > -0.5 {
            continue;
        }
        assert!(surface.exact_plane);
        assert_eq!(surface.point_mm[1], 45.);
        assert!((surface.normal[1] + 1.).abs() < 1e-12, "{surface:?}");
        // The knob's curved side gives the display facet's outward normal.
        camera.target = [108., 50., 4.];
        camera.orient(AxisView::PositiveX);
        let (part, surface) = pick(camera);
        assert_eq!(part, knob);
        assert!(!surface.exact_plane);
        assert!(surface.normal[0] > 0.95, "{surface:?}");
        return;
    }
    panic!("no axis view looked at the -Y face");
}
