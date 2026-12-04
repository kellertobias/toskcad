//! CAD-395 wood box schematic: the envelope shows present and omitted
//! faces; callouts edit the staged outside size and placement.
use super::*;
use crate::modeling::diagram::{
    Mark,
    harness::{self, WIDTHS},
};

fn show<'a>(p: &'a mut WoodBoxPanel, d: &'a Document) -> impl FnMut(&mut egui::Ui) + 'a {
    move |ui| {
        let _ = p.show(ui, d, true, PreviewState::Idle);
    }
}

fn open_notes(diagram: &super::super::diagram::Diagram) -> Vec<String> {
    diagram
        .marks
        .iter()
        .filter_map(|m| match m {
            Mark::Note { text, .. } if text.ends_with(" open") => Some(text.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn the_envelope_marks_omitted_faces_and_names_only_staged_fields() {
    let (session, _) = super::super::panel_fixture::flat_panel();
    let d = session.document();
    let mut p = WoodBoxPanel::new(d, "Drawer".into()).unwrap();
    let open_top = visual::diagram(&p.diagram_values(d));
    assert_eq!(open_notes(&open_top), ["Top open"]);
    let fields: Vec<_> = p.linked_fields().into_iter().map(|(k, _)| k).collect();
    for key in open_top.keys() {
        assert!(fields.contains(&key), "{key} edits a staged field");
    }
    for key in visual::SIZE {
        assert!(open_top.keys().contains(&key));
    }
    assert!(
        open_top.marks.iter().any(
            |m| matches!(m, Mark::Note { text, .. } if text.contains("5 of 6 faces") && text.contains("mm panels"))
        ),
        "the stock thickness is noted"
    );
    p.source.definition.faces = WoodBoxFace::ALL.into_iter().collect();
    let closed = visual::diagram(&p.diagram_values(d));
    assert!(open_notes(&closed).is_empty());
    p.source.definition.faces.remove(&WoodBoxFace::Left);
    assert_eq!(
        open_notes(&visual::diagram(&p.diagram_values(d))),
        ["Left open"]
    );
}

#[test]
fn clicking_the_depth_callout_edits_the_outside_depth_at_both_widths() {
    let (session, _) = super::super::panel_fixture::flat_panel();
    let d = session.document();
    for width in WIDTHS {
        let ctx = egui::Context::default();
        let mut p = WoodBoxPanel::new(d, "Drawer".into()).unwrap();
        let painted =
            harness::edit_through_callout(&ctx, width, "Depth 400 mm", "450", &mut show(&mut p, d));
        assert!(painted.has("Depth 450 mm"));
        let WoodBoxChange::Set(request) = p.request(d, true).unwrap() else {
            panic!("set")
        };
        assert_eq!(request.definition.depth, length(450.));
        assert_eq!(request.definition.width, length(600.), "only depth changed");
        let schematic = visual::diagram(&p.diagram_values(d));
        harness::assert_callouts_apart(&schematic, width, 200., &|k| p.callout_value(k));
    }
}

#[test]
fn placement_is_collapsed_retained_and_revealed() {
    let (session, _) = super::super::panel_fixture::flat_panel();
    let d = session.document();
    let ctx = egui::Context::default();
    let mut p = WoodBoxPanel::new(d, "Drawer".into()).unwrap();
    p.origin[0].text = "100".into();
    p.rotation.text = "15".into();
    let painted = harness::settle(&ctx, 360., &mut show(&mut p, d));
    assert!(!painted.has("X"), "placement starts collapsed");
    assert!(painted.has_prefix("Placement · 100, 0, 0 mm · 15°"));
    let WoodBoxChange::Set(request) = p.request(d, true).unwrap() else {
        panic!("set")
    };
    assert_eq!(request.definition.origin[0], length(100.));
    let origin = painted.find("Origin 100, 0, 0 mm").expect("origin callout");
    harness::frame(
        &ctx,
        360.,
        harness::click(origin.center()),
        &mut show(&mut p, d),
    );
    let painted = harness::settle(&ctx, 360., &mut show(&mut p, d));
    assert!(painted.has("X"), "the origin callout opens placement");
    assert_eq!(p.link.active(), Some(visual::ORIGIN[0]));

    let ctx = egui::Context::default();
    let mut p = WoodBoxPanel::new(d, "Drawer".into()).unwrap();
    p.rotation.text = "=".into();
    let painted = harness::settle(&ctx, 360., &mut show(&mut p, d));
    assert_eq!(p.link.invalid, Some(visual::ROTATION));
    assert!(painted.has("Rotation"), "validation reveals placement");
}

#[test]
fn the_box_joint_controls_edit_one_present_seam_and_restore_its_default() {
    let (session, _) = super::super::panel_fixture::flat_panel();
    let document = session.document();
    let revision = session.revision();
    let mut panel = WoodBoxPanel::new(document, "Drawer".into()).unwrap();
    let ctx = egui::Context::default();
    let width = 250.;
    let click = |panel: &mut WoodBoxPanel, label: &str| {
        let painted = harness::settle(&ctx, width, &mut show(panel, document));
        let button = painted
            .find(label)
            .unwrap_or_else(|| panic!("missing {label} in {:?}", painted.texts));
        assert!(button.left() >= 0. && button.right() <= width, "{label}");
        harness::frame(
            &ctx,
            width,
            harness::click(button.center()),
            &mut show(panel, document),
        );
        harness::settle(&ctx, width, &mut show(panel, document))
    };

    click(&mut panel, "Butt");
    click(&mut panel, "Mitre");
    assert_eq!(panel.source.definition.joint, WoodBoxJoint::Mitre);
    let stamp = panel.stamp();
    let options = click(&mut panel, "Choose a seam");
    assert!(options.has("Left / Front"));
    assert!(!options.has("Left / Top"));
    let painted = click(&mut panel, "Left / Front");
    assert_eq!(panel.stamp(), stamp);
    assert_eq!(panel.selected_seam, Some(WoodBoxSeam::LeftFront));
    assert!(painted.has("A = Left"));
    assert!(painted.has("B = Front"));
    assert!(painted.has("Box default (Mitre)"));
    click(&mut panel, "Box default (Mitre)");
    click(&mut panel, "Finger joint");

    let WoodBoxChange::Set(request) = panel.request(document, true).unwrap() else {
        panic!("edit box")
    };
    assert_eq!(request.definition.joint, WoodBoxJoint::Mitre);
    assert_eq!(
        request.definition.seam_joint(WoodBoxSeam::LeftFront),
        Some(WoodBoxJoint::Finger)
    );
    assert_eq!(
        request.definition.seam_joint(WoodBoxSeam::RightFront),
        Some(WoodBoxJoint::Mitre)
    );
    assert_eq!(request.definition.seam_joint(WoodBoxSeam::LeftTop), None);
    assert_eq!(request.definition.width, length(600.));
    assert_eq!(session.revision(), revision);
    let mut reopened = WoodBoxPanel::from_source(*request).unwrap();
    assert_eq!(reopened.selected_seam, Some(WoodBoxSeam::LeftFront));
    click(&mut reopened, "Finger joint");
    click(&mut reopened, "Use box default (Mitre)");
    assert!(reopened.source.definition.seam_overrides.is_empty());
}

#[test]
fn the_box_viewport_highlights_only_the_selected_present_edge() {
    let (session, _) = super::super::panel_fixture::flat_panel();
    let mut panel = WoodBoxPanel::new(session.document(), "Drawer".into()).unwrap();
    panel.selected_seam = Some(WoodBoxSeam::LeftFront);
    let ctx = egui::Context::default();
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640., 480.));
    let camera = crate::camera::Camera {
        target: [300., 200., 150.],
        scale: 0.5,
        ..Default::default()
    };
    let expected = [[0., 0., 0.], [0., 0., 300.]].map(|point| {
        let [x, y, _] = camera.project(point, rect);
        egui::pos2(x, y)
    });
    let accent = ctx.global_style().visuals.selection.stroke.color;
    let render = |panel: &mut WoodBoxPanel| {
        let output = ctx.run_ui(Default::default(), |ui| {
            assert!(!panel.viewport(
                &session,
                crate::modeling::TerminationViewport {
                    scene: None,
                    report: None,
                    camera,
                    rect,
                    pointer: None,
                    clicked: false,
                    painter: ui.painter(),
                    section: None,
                }
            ));
        });
        let lines = output
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::LineSegment { points, stroke }
                    if stroke.width == 2.5 && stroke.color == accent =>
                {
                    Some(*points)
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        let guide_lines = output
            .shapes
            .iter()
            .filter(|s| matches!(&s.shape, egui::Shape::LineSegment { stroke, .. } if stroke.width == 0.7))
            .count();
        output.drop_without_applying_deltas();
        (lines, guide_lines)
    };

    let (selected, butt_guides) = render(&mut panel);
    assert_eq!(selected, [expected]);
    panel.source.definition.joint = WoodBoxJoint::Mitre;
    panel.stamp.changed();
    let (selected, mitre_guides) = render(&mut panel);
    assert_eq!(selected, [expected]);
    assert!(mitre_guides < butt_guides);
    panel.selected_seam = Some(WoodBoxSeam::LeftTop);
    assert!(render(&mut panel).0.is_empty());
}
