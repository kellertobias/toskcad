use super::*;
fn flight(s: &mut Session, form: StairForm) -> (EntityId, StairDefinition) {
    let ground = level(s, "Ground", 0.);
    let upper = level(s, "Upper", 3000.);
    let mut st = stair(ground, upper, form);
    st.start = pt(0., 0.);
    st.slab_thickness = Some(length(150.));
    let feature = commit(s, |s| {
        model::prepare_stair(s, s.revision(), actor(), "Flight", &st, None).unwrap()
    });
    (feature, st)
}

#[test]
fn real_stair_waist_has_an_open_underside_and_a_landing() {
    for form in [
        StairForm::Straight,
        StairForm::QuarterTurn { turn: Turn::Left },
        StairForm::HalfTurn { turn: Turn::Right },
    ] {
        let mut s = Session::new(Document::new("Stairs").unwrap()).unwrap();
        let (id, st) = flight(&mut s, form);
        let shape = compile(&s);
        let snap = shape.snapshot();
        assert_eq!(snap.shapes[&id].solid_count, 1);
        let resolved = model::resolve_stair(s.document(), s.parameters(), &st).unwrap();
        let p = &resolved.pieces[0];
        near(p.underside[1][0], 150. * 280. / 187.5, 1e-6);
        near(
            p.underside.last().unwrap()[1],
            if form == StairForm::Straight {
                2850.
            } else {
                1350.
            },
            1e-6,
        );
        assert!(snap.shapes[&id].volume_mm3 < 2.5e9, "{form:?}");
    }
}
