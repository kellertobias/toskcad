use crate::{Compiler, EvaluationCache};
use multicad_core::{
    commands::{Actor, Channel, Session},
    document::{Document, EntityId},
    equipment::{self, HostPlacement, Kind, ShaftAccess, VerticalRun},
    model::{self, LevelDefinition, SlabDefinition, SlabHole, SlabKind, angle, length},
};

fn actor() -> Actor {
    Actor::local(Channel::Ui)
}

fn slab(session: &mut Session, level: EntityId, x: f64, holes: Vec<SlabHole>) -> EntityId {
    let source = SlabDefinition {
        output: model::BodyOutput {
            body: EntityId::new(),
        },
        level,
        kind: SlabKind::Slab,
        outline: model::rectangle_corners([x, 2000.], 4000., 4000., 0.)
            .map(|p| p.map(length))
            .to_vec(),
        room_walls: vec![],
        thickness: None,
        pedestal: None,
        holes,
    };
    let floor =
        model::prepare_slab(session, session.revision(), actor(), "Floor", &source, None).unwrap();
    let body = floor.outputs[0].body;
    session.commit(floor.prepared).unwrap();
    body
}

#[test]
fn floor_hatches_follow_placement_without_cutting_other_or_already_open_slabs() {
    let mut session = Session::new(Document::new("Hatch clearance").unwrap()).unwrap();
    let [ground, upper] = [("Ground", 0.), ("Upper", 3000.)].map(|(name, z)| {
        let datum = LevelDefinition {
            elevation: length(z),
            height: length(2800.),
            slab_thickness: length(200.),
        };
        let (id, edit) =
            model::prepare_level(&session, session.revision(), actor(), name, &datum).unwrap();
        session.commit(edit).unwrap();
        id
    });
    let position = |x| HostPlacement::Floor {
        xy: [length(x), length(2000.)],
        height: length(0.),
        rotation: angle(30.),
    };
    let kind = Kind::ServiceShaft;
    let mut request = equipment::EquipmentPlaceRequest::new(
        &session,
        equipment::generic_definition(kind).unwrap(),
        "Riser".into(),
        kind.preset().size_mm,
        ground,
        position(2000.),
    )
    .unwrap();
    request.settings.vertical = Some(VerticalRun {
        access: Some(ShaftAccess::FloorHatches),
        end_level: upper,
        skipped_levels: vec![],
        pit_depth_mm: None,
        machine_room_height_mm: None,
    });
    session
        .commit(equipment::prepare_place(&session, session.revision(), actor(), &request).unwrap())
        .unwrap();
    let receiving = slab(&mut session, upper, 2000., vec![]);
    let existing = slab(
        &mut session,
        upper,
        10000.,
        vec![SlabHole {
            id: EntityId::new(),
            center: [length(10000.), length(2000.)],
            width: length(2000.),
            depth: length(2000.),
            rotation_deg: 0.,
        }],
    );
    let openings =
        equipment::floor_hatch_openings(session.document(), session.parameters(), upper).unwrap();
    let [(_, [a, b, _, d])] = openings.as_slice() else {
        panic!("expected one floor hatch")
    };
    let area = ((b[0] - a[0]) * (d[1] - a[1]) - (b[1] - a[1]) * (d[0] - a[0])).abs();
    assert!(area > 0.);
    let compiler = Compiler {
        omit_display: true,
        ..Default::default()
    };
    let mut cache = EvaluationCache::default();
    let mut check = |session: &Session, removed_area: f64| {
        let model = compiler
            .compile_cached(&mut cache, session.document(), session.revision(), None)
            .unwrap();
        for (body, opening) in [(receiving, removed_area), (existing, 2000. * 2000.)] {
            let solid = model.solid(body).unwrap();
            let expected = (4000. * 4000. - opening) * 200.;
            let volume = solid.volume_mm3().unwrap();
            assert!((volume - expected).abs() < 0.1, "{volume} vs {expected}");
        }
    };
    check(&session, area);

    // Reusing the cache must restore the old slab and respect the larger
    // authored opening at the new location, then recut after moving back.
    let mut edit = equipment::EquipmentEditRequest {
        record: request.placement.record,
        name: "Riser".into(),
        size_mm: kind.preset().size_mm,
        attachment: request.attachment,
        settings: request.settings,
        envelopes: request.envelopes,
    };
    for (x, access, skipped, expected) in [
        (10000., ShaftAccess::FloorHatches, vec![], 0.),
        (2000., ShaftAccess::FloorHatches, vec![], area),
        (2000., ShaftAccess::FloorHatches, vec![upper], 0.),
        (2000., ShaftAccess::WallDoors, vec![], 0.),
    ] {
        edit.attachment.placement = position(x);
        let run = edit.settings.vertical.as_mut().unwrap();
        run.access = Some(access);
        run.skipped_levels = skipped;
        session
            .commit(equipment::prepare_edit(&session, session.revision(), actor(), &edit).unwrap())
            .unwrap();
        check(&session, expected);
    }
}
