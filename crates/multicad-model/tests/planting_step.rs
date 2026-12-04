use multicad_core::{
    commands::{Actor, Channel, Session},
    document::{Document, Placement},
    plants::{self, PlantKind, PlantPlaceRequest},
};
use multicad_kernel::Solid;
use multicad_model::Compiler;

#[test]
fn resized_plants_round_trip_as_exact_step_solids() {
    let compiler = Compiler::default();
    let temporary = tempfile::tempdir().unwrap();
    for (kind, initial, edited, count) in [
        (PlantKind::Tree, [6000., 4000.], [5000., 3000.], 2),
        (PlantKind::Shrub, [800., 1000.], [1175.3, 1540.8], 1),
    ] {
        let actor = Actor::local(Channel::Mcp);
        let mut session = Session::new(Document::new("Plant STEP").unwrap()).unwrap();
        let position = [5000., 6000., 200.];
        let request = PlantPlaceRequest::new(
            &session,
            plants::generic_definition(kind).unwrap(),
            "Plant".into(),
            initial[0],
            initial[1],
            Placement {
                translation_mm: position,
                ..Default::default()
            },
        )
        .unwrap();
        session
            .commit(plants::prepare_place(&session, 0, actor.clone(), &request).unwrap())
            .unwrap();
        session
            .commit(
                plants::prepare_edit(
                    &session,
                    1,
                    actor,
                    request.placement.record,
                    edited[0],
                    edited[1],
                    request.settings,
                )
                .unwrap(),
            )
            .unwrap();
        let model = compiler.compile(session.document(), 2).unwrap();
        let native = model.solid(request.placement.instance).unwrap();
        let path = temporary.path().join(format!("{kind:?}.step"));
        native.write_step(&path).unwrap();
        let exact = Solid::read_step(&path, compiler.policy).unwrap();
        assert_eq!(exact.solid_count().unwrap(), count);
        let bounds = exact.bounds().unwrap();
        let radius = edited[1] / 2.;
        for (actual, expected) in bounds
            .min
            .into_iter()
            .zip([position[0] - radius, position[1] - radius, position[2]])
            .chain(bounds.max.into_iter().zip([
                position[0] + radius,
                position[1] + radius,
                position[2] + edited[0],
            ]))
        {
            assert!(
                (actual - expected).abs() < 1e-5,
                "{kind:?}: {actual} vs {expected}"
            );
        }
        let volume = native.volume_mm3().unwrap();
        assert!((exact.volume_mm3().unwrap() - volume).abs() < volume * 1e-9);
    }
}
