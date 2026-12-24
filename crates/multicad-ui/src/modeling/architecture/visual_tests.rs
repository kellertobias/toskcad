//! CAD-395 architecture schematics: stair, floor slab and pedestal callouts
//! edit the panel's own staged fields; secondary inputs are named sections.
use super::*;
use crate::modeling::diagram::{
    Mark,
    harness::{self, WIDTHS},
};
use multicad_core::{commands::Channel, model::Turn};

/// A document with one level (2750 mm floor-to-floor, 200 mm slab).
fn leveled() -> Session {
    let mut session = Session::new(Document::new("Architecture diagrams").unwrap()).unwrap();
    let panel = ArchitecturePanel::level(session.document(), "Ground".into(), None).unwrap();
    let prepared = panel
        .request(session.document(), true)
        .unwrap()
        .prepare(&session, Actor::local(Channel::Ui))
        .unwrap();
    session.commit(prepared.prepared).unwrap();
    session
}

fn panel(session: &Session, kind: ArchitectureKind) -> ArchitecturePanel {
    ArchitecturePanel::new(session.document(), kind.label().into(), kind).unwrap()
}

fn show<'a>(
    panel: &'a mut ArchitecturePanel,
    document: &'a Document,
) -> impl FnMut(&mut egui::Ui) + 'a {
    move |ui| {
        let _ = panel.show(ui, document, true, PreviewState::Idle);
    }
}

fn mm(field: &DimensionField, document: &Document) -> Dimension {
    field.resolve(document).unwrap()
}

#[test]
fn every_stair_form_draws_its_own_plan_with_callouts_on_linked_inputs() {
    let session = leveled();
    let document = session.document();
    let mut p = panel(&session, ArchitectureKind::Stair);
    let linked = [
        visual::STAIR_WIDTH,
        visual::STAIR_GOING,
        visual::STAIR_RISERS,
        visual::STAIR_DIRECTION,
        visual::STAIR_START,
    ];
    let mut seen = vec![];
    for form in visual::FORMS {
        p.form = form;
        let values = p.stair_values(document);
        assert!(
            (values.riser.unwrap() - 2750. / 16.).abs() < 1e-9,
            "the elevation uses the level's actual riser"
        );
        let schematic = visual::stair(form, &values);
        let mut keys = schematic.keys();
        keys.sort_unstable();
        let mut expected = linked.to_vec();
        expected.sort_unstable();
        assert_eq!(keys, expected, "{form:?}");
        assert!(schematic.marks.iter().any(
            |m| matches!(m, Mark::Note { text, .. } if text.starts_with(visual::form_label(form)))
        ));
        assert!(!seen.contains(&schematic), "{form:?} reuses another plan");
        seen.push(schematic);
    }
    // The tiles illustrate distinct flights and landings.
    let left = visual::form_art(StairForm::QuarterTurn { turn: Turn::Left });
    let right = visual::form_art(StairForm::QuarterTurn { turn: Turn::Right });
    assert_ne!(left, right);
    // Values only proportion the drawing; the request is unchanged by it.
    let before = p.request(document, true).unwrap();
    let _ = visual::stair(p.form, &p.stair_values(document));
    assert_eq!(
        format!("{:?}", p.request(document, true).unwrap()),
        format!("{before:?}")
    );
}

#[test]
fn clicking_the_going_callout_edits_the_stair_going_at_compact_and_ordinary_widths() {
    let session = leveled();
    let document = session.document();
    for width in WIDTHS {
        let ctx = egui::Context::default();
        let mut p = panel(&session, ArchitectureKind::Stair);
        let painted = harness::edit_through_callout(
            &ctx,
            width,
            "Going 270 mm",
            "300",
            &mut show(&mut p, document),
        );
        assert_eq!(mm(&p.going, document), length(300.));
        assert_eq!(mm(&p.width, document), length(1000.), "only going changed");
        assert!(painted.has("Going 300 mm"), "the list updates the drawing");
        let ArchitectureCommand::Stair { stair, .. } = p.request(document, true).unwrap() else {
            panic!("stair")
        };
        assert_eq!(stair.going, length(300.));
        // Every form and the slab and pedestal keep separate callout targets.
        for form in visual::FORMS {
            p.form = form;
            let schematic = visual::stair(form, &p.stair_values(document));
            harness::assert_callouts_apart(&schematic, width, 240., &|k| {
                p.callout_value(document, k)
            });
        }
        for kind in [ArchitectureKind::Slab, ArchitectureKind::Pedestal] {
            let mut q = panel(&session, kind);
            for override_thickness in [false, true] {
                q.override_thickness = override_thickness;
                let schematic = visual::slab(&q.slab_values(document));
                harness::assert_callouts_apart(&schematic, width, 240., &|k| {
                    q.callout_value(document, k)
                });
            }
        }
    }
}

#[test]
fn stair_position_is_collapsed_retained_and_revealed_by_its_callout() {
    let session = leveled();
    let document = session.document();
    let ctx = egui::Context::default();
    let mut p = panel(&session, ArchitectureKind::Stair);
    p.start = [1200., 300.];
    p.direction_deg = 90.;
    let painted = harness::settle(&ctx, 360., &mut show(&mut p, document));
    assert!(!painted.has("Direction"), "position starts collapsed");
    assert!(painted.has_prefix("Position · 1200, 300 mm · 90°"));
    let ArchitectureCommand::Stair { stair, .. } = p.request(document, true).unwrap() else {
        panic!("stair")
    };
    assert_eq!(stair.start, [length(1200.), length(300.)]);
    assert_eq!(stair.direction_deg, 90.);
    let callout = painted.find("∠ Direction 90°").expect("direction callout");
    harness::frame(
        &ctx,
        360.,
        harness::click(callout.center()),
        &mut show(&mut p, document),
    );
    let painted = harness::settle(&ctx, 360., &mut show(&mut p, document));
    assert!(painted.has("Direction"), "the callout opens its section");
    assert_eq!(p.link.active(), Some(visual::STAIR_DIRECTION));
    assert_eq!(p.direction_deg, 90.);
}

#[test]
fn clicking_the_pedestal_height_callout_edits_its_height_at_both_widths() {
    let session = leveled();
    let document = session.document();
    for width in WIDTHS {
        let ctx = egui::Context::default();
        let mut p = panel(&session, ArchitectureKind::Pedestal);
        let painted = harness::edit_through_callout(
            &ctx,
            width,
            "Height 200 mm",
            "450",
            &mut show(&mut p, document),
        );
        assert!(painted.has("Height 450 mm"));
        let ArchitectureCommand::Slab { slab, .. } = p.request(document, true).unwrap() else {
            panic!("slab")
        };
        assert_eq!(slab.kind, SlabKind::Pedestal);
        assert_eq!(slab.thickness, Some(length(450.)));
    }
}

#[test]
fn rectangular_pedestal_dimensions_are_direct_fields_and_survive_reopening() {
    use multicad_core::model::PedestalFootprint;

    let mut session = leveled();
    let mut p = panel(&session, ArchitectureKind::Pedestal);
    let ctx = egui::Context::default();
    let document = session.document();
    let painted = harness::edit_through_callout(
        &ctx,
        360.,
        "Width 1800 mm",
        "1500",
        &mut show(&mut p, document),
    );
    assert!(painted.has("Width 1500 mm"));
    assert!(painted.has("Depth 1200 mm"));
    assert!(painted.has("Place center in view"));
    assert!(painted.has("Top material") && painted.has("Side material"));
    let command = p.request(document, true).unwrap();
    let ArchitectureCommand::Slab { slab, .. } = &command else {
        panic!("pedestal");
    };
    assert!(slab.outline.is_empty());
    assert_eq!(
        slab.pedestal.as_ref().unwrap().footprint,
        Some(PedestalFootprint::Rectangle {
            center: Box::new([length(0.), length(0.)]),
            width: length(1500.),
            depth: length(1200.),
        })
    );

    let prepared = command
        .prepare(&session, Actor::local(Channel::Ui))
        .unwrap();
    session.commit(prepared.prepared).unwrap();
    let document = session.document();
    let feature = model::slabs(document).next().unwrap();
    let mut reopened =
        ArchitecturePanel::existing(document, feature.id, feature.name.clone()).unwrap();
    let painted = harness::settle(
        &egui::Context::default(),
        360.,
        &mut show(&mut reopened, document),
    );
    assert!(painted.has("Width 1500 mm"));
    assert!(painted.has("Depth 1200 mm"));
}

#[test]
fn pedestal_destination_replaces_level_destination_and_clearing_it_restores_floors() {
    let mut session = leveled();
    let p = panel(&session, ArchitectureKind::Pedestal);
    let prepared = p
        .request(session.document(), true)
        .unwrap()
        .prepare(&session, Actor::local(Channel::Ui))
        .unwrap();
    session.commit(prepared.prepared).unwrap();
    let document = session.document();
    let destination = model::slabs(document).next().unwrap().id;
    let mut stair_panel = panel(&session, ArchitectureKind::Stair);
    let ctx = egui::Context::default();

    let painted = harness::settle(&ctx, 360., &mut show(&mut stair_panel, document));
    assert!(painted.has("To level") && painted.has("To pedestal"));
    stair_panel.to_pedestal = Some(destination);
    let painted = harness::settle(&ctx, 360., &mut show(&mut stair_panel, document));
    assert!(!painted.has("To level") && painted.has("To pedestal"));
    assert!(painted.has("Rise 200 mm"));
    let ArchitectureCommand::Stair { stair, .. } = stair_panel.request(document, true).unwrap()
    else {
        panic!("stair");
    };
    assert_eq!(stair.to_pedestal, Some(destination));
    assert_eq!(stair.to_level, None);
    assert!(!stair.automatic_stairwell);

    stair_panel.to_pedestal = None;
    let ArchitectureCommand::Stair { stair, .. } = stair_panel.request(document, true).unwrap()
    else {
        panic!("stair");
    };
    assert!(stair.automatic_stairwell);
    assert_eq!(stair.to_pedestal, None);
}

#[test]
fn slab_thickness_override_is_collapsed_retained_and_revealed_by_validation() {
    let session = leveled();
    let document = session.document();
    let ctx = egui::Context::default();
    let mut p = panel(&session, ArchitectureKind::Slab);
    // Without an override the callout reads the level and opens the override.
    let painted = harness::settle(&ctx, 360., &mut show(&mut p, document));
    assert!(!painted.has("Override the level's slab thickness"));
    let callout = painted
        .find("Level thickness 200 mm")
        .expect("level callout");
    harness::frame(
        &ctx,
        360.,
        harness::click(callout.center()),
        &mut show(&mut p, document),
    );
    let painted = harness::settle(&ctx, 360., &mut show(&mut p, document));
    assert!(painted.has("Override the level's slab thickness"));
    assert_eq!(p.link.active(), Some(visual::SLAB_OVERRIDE));

    // A fresh form keeps a collapsed override in its request.
    let ctx = egui::Context::default();
    let mut p = panel(&session, ArchitectureKind::Slab);
    p.override_thickness = true;
    p.thickness.text = "250".into();
    let painted = harness::settle(&ctx, 360., &mut show(&mut p, document));
    assert!(!painted.has("Thickness"), "the section starts collapsed");
    assert!(painted.has_prefix("Thickness · 250 mm"));
    assert!(
        painted.has("Thickness 250 mm"),
        "the callout shows the override"
    );
    let ArchitectureCommand::Slab { slab, .. } = p.request(document, true).unwrap() else {
        panic!("slab")
    };
    assert_eq!(slab.thickness, Some(length(250.)));
    p.thickness.text = "=".into();
    let painted = harness::settle(&ctx, 360., &mut show(&mut p, document));
    assert_eq!(p.link.invalid, Some(visual::SLAB_THICKNESS));
    assert!(painted.has("Thickness"), "validation reveals the field");
}

fn click_stair_control(
    ctx: &egui::Context,
    panel: &mut ArchitecturePanel,
    document: &Document,
    width: f32,
    label: &str,
) {
    let mut draw = show(panel, document);
    let at = harness::settle(ctx, width, &mut draw)
        .find(label)
        .unwrap_or_else(|| panic!("missing {label}"));
    harness::frame(ctx, width, harness::click(at.center()), &mut draw);
}

#[test]
fn around_lift_requires_a_lift_and_releases_manual_placement() {
    let session = leveled();
    let document = session.document();
    for width in WIDTHS {
        let ctx = egui::Context::default();
        let mut p = ArchitecturePanel::stairs(document, "Stair".into()).unwrap();
        p.stair_start_pick = Some([200., 400.]);
        p.stair_corner_picked = true;
        click_stair_control(&ctx, &mut p, document, width, "Around lift");
        let painted = harness::settle(&ctx, width, &mut show(&mut p, document));
        assert!(painted.has_prefix("Add a lift in Architecture"));
        assert!(!painted.has("Place in view"));
        assert!(!p.stair_placing && !p.stair_corner_picked && p.stair_start_pick.is_none());
        assert!(p.request(document, true).is_err());
        click_stair_control(&ctx, &mut p, document, width, "Straight");
        assert!(p.stair_placing);
        assert_eq!(p.form, StairForm::Straight);
    }
}

#[test]
fn around_lift_selects_a_named_car_and_reopens_the_linked_stair() {
    use multicad_core::equipment::{self, Kind};
    let mut session = leveled();
    let actor = Actor::local(Channel::Ui);
    let ground = model::levels(session.document()).next().unwrap().id;
    let [east, west] = [("East lift", 500.), ("West lift", 8500.)].map(|(name, x)| {
        let kind = Kind::LiftHydraulic;
        let request = equipment::EquipmentPlaceRequest::new(
            &session,
            equipment::generic_definition(kind).unwrap(),
            name.into(),
            kind.preset().size_mm,
            ground,
            equipment::HostPlacement::Floor {
                xy: [length(x), length(750.)],
                height: length(0.),
                rotation: model::angle(90.),
            },
        )
        .unwrap();
        session
            .commit(
                equipment::prepare_place(&session, session.revision(), actor.clone(), &request)
                    .unwrap(),
            )
            .unwrap();
        request.placement.record
    });
    let document = session.document();
    let ctx = egui::Context::default();
    let mut p = ArchitecturePanel::stairs(document, "Lift stair".into()).unwrap();
    click_stair_control(&ctx, &mut p, document, 360., "Around lift");
    assert_eq!(
        p.form,
        StairForm::AroundLift {
            turn: Turn::Left,
            lift: east
        }
    );
    let left = visual::stair(p.form, &p.stair_values(document));
    assert!(
        !left
            .keys()
            .iter()
            .any(|key| visual::STAIR_POSITION.contains(key))
    );
    click_stair_control(&ctx, &mut p, document, 360., "East lift");
    click_stair_control(&ctx, &mut p, document, 360., "West lift");
    click_stair_control(&ctx, &mut p, document, 360., "Turn right");
    assert_eq!(
        p.form,
        StairForm::AroundLift {
            turn: Turn::Right,
            lift: west
        }
    );
    let values = p.stair_values(document);
    assert_eq!(
        values.lift_plan.unwrap().width,
        Kind::LiftHydraulic.preset().size_mm[0]
    );
    assert_ne!(left, visual::stair(p.form, &values));
    let prepared = p
        .request(document, true)
        .unwrap()
        .prepare(&session, actor)
        .unwrap();
    let feature = prepared.outputs[0].feature;
    session.commit(prepared.prepared).unwrap();
    let document = session.document();
    let mut edit = ArchitecturePanel::existing(document, feature, "Lift stair".into()).unwrap();
    let painted = harness::settle(&ctx, 360., &mut show(&mut edit, document));
    assert_eq!(edit.form, p.form);
    assert!(painted.has("West lift"));
    assert!(!painted.has_prefix("Position ·") && !painted.has("Place in view"));
    assert!(!edit.stair_placing);
    assert!(edit.request(document, true).is_ok());
}
