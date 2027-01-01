use super::*;
use model::{
    CabinetCompartment as Bay, CabinetFitting as Fitting, CabinetHinge as Hinge, CabinetLip as Lip,
    DrawerPiece,
};

fn wardrobe(f: &Fixture) -> CarcassDefinition {
    let mut def = explicit_cabinet(f);
    def.width = length(1236.);
    let c = def.cabinet.as_mut().unwrap();
    c.shelves.truncate(1);
    c.columns = 3;
    c.compartments = vec![
        Bay {
            span: 2,
            drawers: 2,
            ..Default::default()
        },
        Bay {
            column: 2,
            doors: 1,
            right_hinge: true,
            ..Default::default()
        },
        Bay {
            bay: 1,
            span: 2,
            doors: 2,
            keep_dividers: true,
            hinge: Hinge::Piano,
            lip: Lip::Left,
            left_percent: 200. / 3.,
            ..Default::default()
        },
        Bay {
            bay: 1,
            column: 2,
            rail_drop_mm: 80,
            drawers: 2,
            ..Default::default()
        },
    ];
    def
}

fn fitting(s: &Session, key: Fitting) -> Option<EntityId> {
    model::cabinet_fittings(s.document()).find_map(|e| {
        let part = model::read_cabinet_fitting(s.document(), e.id).unwrap();
        (part.fitting == key).then_some(part.output.body)
    })
}

#[test]
fn joined_drawers_split_doors_wardrobe_hardware_and_editing_preserve_real_parts() {
    let mut f = fixture();
    let def = wardrobe(&f);
    let created = model::prepare_carcass(
        &f.s,
        f.s.revision(),
        actor(),
        &CarcassRequest::new("Wardrobe", def),
    )
    .unwrap();
    let id = created.carcass;
    checked(&mut f.s, created.model.prepared);
    let s = &mut f.s;
    let native = compile(s);
    let part = |role| {
        created
            .panels
            .iter()
            .find(|(r, _)| *r == role)
            .map(|(_, body)| body.body)
    };
    let front = part(PanelRole::Drawer {
        bay: 0,
        index: 0,
        piece: DrawerPiece::Front,
    })
    .unwrap();
    let wide = bounds(&native, s, front);
    pair([wide.min[0], wide.max[0]], [20., 810.]);
    assert!(part(PanelRole::Divider { bay: 0, after: 1 }).is_none());
    let divider = part(PanelRole::Divider { bay: 1, after: 1 }).unwrap();
    let b = bounds(&native, s, divider);
    pair([b.min[0], b.max[0]], [406., 424.]);
    pair([b.min[2], b.max[2]], [518., 1982.]);
    let cuts = native.cut_list(s.document()).unwrap();
    assert_eq!(
        cuts.iter()
            .filter(|cut| cut.name.contains("divider"))
            .count(),
        3
    );
    let left = part(PanelRole::Door {
        bay: 1,
        right: false,
    })
    .unwrap();
    let l = bounds(&native, s, left);
    let r = bounds(
        &native,
        s,
        part(PanelRole::Door {
            bay: 1,
            right: true,
        })
        .unwrap(),
    );
    near(l.max[0] - l.min[0], 2. * (r.max[0] - r.min[0]));
    near(r.min[0] - l.max[0], 2.);
    let hardware = |role| bounds(&native, s, fitting(s, role).unwrap());
    let hinge = hardware(Fitting::PianoHinge {
        bay: 1,
        right: true,
    });
    pair([hinge.min[2], hinge.max[2]], [520., 1980.]);
    let lip = hardware(Fitting::MeetingLip {
        bay: 1,
        right: false,
    });
    near(lip.min[0], l.max[0] - 16.);
    near(lip.max[0], r.min[0] + 8.);
    let last = model::opening_key(1, 2);
    let rail = Fitting::ClothesRail { bay: last };
    let rod = hardware(rail);
    pair([rod.min[0], rod.max[0]], [830., 1218.]);
    pair([rod.min[2], rod.max[2]], [1889.5, 1914.5]);
    let top_drawer = part(PanelRole::Drawer {
        bay: last,
        index: 1,
        piece: DrawerPiece::Front,
    })
    .unwrap();
    assert!(bounds(&native, s, top_drawer).max[2] < 1250.);
    let lower = model::opening_key(0, 2);
    let cup = hardware(Fitting::SwingCup {
        bay: lower,
        right: true,
        upper: true,
    });
    near(cup.max[0] - cup.min[0], 35.);
    near(cup.max[2] - cup.min[2], 35.);
    let pivot = hardware(Fitting::Hinge {
        bay: lower,
        right: true,
        upper: true,
    });
    assert!(pivot.min[0] >= 1218. - 1e-6);
    let slide = hardware(Fitting::Slide {
        bay: 0,
        right: true,
        index: 0,
    });
    near(slide.max[0], 812.);

    let mut bytes = Vec::new();
    project_file::write(
        &ProjectFile::new(s.document().clone()).unwrap(),
        &mut bytes,
        Default::default(),
    )
    .unwrap();
    let reopened = project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project
    .document;
    let mut def = model::read_carcass(&reopened, id).unwrap();
    assert_eq!(def, model::read_carcass(s.document(), id).unwrap());
    let saved = Compiler::default().compile(&reopened, 0).unwrap();
    same_cut_records(&saved.cut_list(&reopened).unwrap(), &cuts);
    let rail_id = fitting(s, rail).unwrap();
    let row = &mut def.cabinet.as_mut().unwrap().compartments[2];
    row.hinge = Hinge::Swing;
    row.keep_dividers = false;
    row.lip = Lip::Right;
    row.left_percent = 50.;
    def.rotation = angle(90.);
    let edit = model::prepare_carcass_edit(s, s.revision(), actor(), id, &def).unwrap();
    checked(s, edit.model.prepared);
    let after = compile(s);
    assert!(s.document().get(divider).is_none());
    assert_eq!(fitting(s, rail), Some(rail_id));
    let turned = bounds(&after, s, rail_id);
    pair([turned.min[1], turned.max[1]], [830., 1218.]);
    let half = bounds(&after, s, left);
    near(half.max[1] - half.min[1], 402.);
    assert!(
        fitting(
            s,
            Fitting::PianoHinge {
                bay: 1,
                right: true
            }
        )
        .is_none()
    );
    assert!(
        fitting(
            s,
            Fitting::MeetingLip {
                bay: 1,
                right: true
            }
        )
        .is_some()
    );
    s.undo(s.revision(), actor()).unwrap();
    assert_eq!(s.document(), &reopened);
}

#[test]
fn invalid_column_ranges_blocked_rails_and_unbuildable_splits_are_refused_before_commit() {
    let f = fixture();
    let original = f.s.document().clone();
    let check = |row: Bay, reason: &str| {
        let mut def = wardrobe(&f);
        def.cabinet.as_mut().unwrap().compartments[0] = row;
        let err = model::prepare_carcass(
            &f.s,
            f.s.revision(),
            actor(),
            &CarcassRequest::new("Test", def),
        )
        .unwrap_err();
        assert!(err.to_string().contains(reason), "{err}");
        assert_eq!(f.s.document(), &original);
    };
    check(
        Bay {
            span: 3,
            ..Default::default()
        },
        "Overlapping",
    );
    check(
        Bay {
            span: 0,
            ..Default::default()
        },
        "within",
    );
    check(
        Bay {
            span: 2,
            drawers: 1,
            keep_dividers: true,
            ..Default::default()
        },
        "dividers",
    );
    check(
        Bay {
            rail_drop_mm: 5,
            ..Default::default()
        },
        "rail",
    );
    check(
        Bay {
            doors: 2,
            left_percent: 1.,
            ..Default::default()
        },
        "leaf",
    );
    check(
        Bay {
            doors: 1,
            lip: Lip::Left,
            ..Default::default()
        },
        "lip",
    );
}
