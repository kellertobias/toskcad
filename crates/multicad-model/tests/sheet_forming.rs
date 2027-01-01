//! Sheet-metal forming: flanges, hems and jogs on base edges rebuild their
//! folded geometry from thickness, radius, angle and length; corner insets
//! and reliefs, cutouts in the base and in flange legs, the developed flat
//! pattern and bend records of the same feature; refused forming leaves the
//! last valid part. Every value is measured from native solids.
use multicad_core::{
    commands::{Actor, Channel, ErrorCode, Request, Session},
    constraint_sketch::Dimension,
    document::{Document, Entity, EntityData, EntityId, Mutation},
    materials::*,
    model::{
        self, BendDirection, BodyOutput, Cutout, CutoutFace, CutoutShape, Flange, FlangeKind,
        PanelPlane, Relief, SheetBase, SheetDefinition, SheetRequest, angle, length,
    },
    parameters::BoundExpression,
    project_file::{self, ProjectFile},
};
use multicad_model::{Compiler, Model, SheetRecord};
use std::f64::consts::PI;

fn actor() -> Actor {
    Actor::local(Channel::Ui)
}
fn near(a: f64, b: f64) {
    assert!((a - b).abs() <= 1e-6 * b.abs().max(1.), "{a} != {b}");
}
fn compile(s: &Session) -> Model {
    Compiler::default()
        .compile(s.document(), s.revision())
        .unwrap()
}
fn record(s: &Session) -> SheetRecord {
    compile(s).sheet_metal(s.document()).unwrap().remove(0)
}
fn bounds(s: &Session, part: EntityId) -> multicad_kernel::Bounds {
    let m = compile(s);
    m.solid(m.snapshot().bodies[&part])
        .unwrap()
        .bounds()
        .unwrap()
}

struct Fixture {
    s: Session,
    stock: EntityId,
    angle: EntityId,
}
fn fixture(k: f64) -> Fixture {
    let mut s = Session::new(Document::new("Forming").unwrap()).unwrap();
    let steel = Entity::new(
        "DC01",
        EntityData::Material {
            density_kg_m3: Some(7850.),
            color_rgba: [180, 184, 190, 255],
            section_hatch: None,
        },
    );
    let stock = LibraryDefinition::Stock(Stock {
        material: steel.id,
        paneling: None,
        specification: StockKind::Sheet {
            thickness_mm: 2.,
            length_mm: 2000.,
            width_mm: 1000.,
            inside_bend_radius_mm: 2.,
            k_factor: k,
        },
    })
    .entity(EntityId::new(), "DC01 2.0")
    .unwrap();
    let mut flange_angle = Entity::new(
        "flange_angle",
        EntityData::Parameter {
            expression: "90".into(),
            unit: "deg".into(),
            exposed: true,
            inputs: vec![],
        },
    );
    flange_angle.description = "Side flange angle".into();
    let ids = (stock.id, flange_angle.id);
    s.commit(prepare_library(&s, 0, actor(), &[steel, stock]).unwrap())
        .unwrap();
    s.apply(Request {
        expected_revision: s.revision(),
        actor: actor(),
        label: "Parameter".into(),
        edits: vec![Mutation::Insert(flange_angle)],
    })
    .unwrap();
    Fixture {
        s,
        stock: ids.0,
        angle: ids.1,
    }
}
fn bend(edge: u32, angle: Dimension, leg: f64) -> Flange {
    Flange {
        edge,
        kind: FlangeKind::Bend { angle },
        direction: BendDirection::Up,
        length: length(leg),
        inside_radius: None,
        start_inset: None,
        end_inset: None,
        relief: None,
    }
}
fn tray(f: &Fixture) -> SheetDefinition {
    let side = Dimension::Expression {
        expression: BoundExpression::bind(f.s.document(), "=$flange_angle", "deg", None).unwrap(),
    };
    SheetDefinition {
        output: BodyOutput {
            body: EntityId::new(),
        },
        stock: f.stock,
        placement: None,
        base: SheetBase::Rectangle {
            plane: PanelPlane::Xy,
            origin: [length(0.), length(0.), length(0.)],
            length: length(100.),
            width: length(60.),
        },
        reverse: false,
        inside_radius: None,
        k_factor: None,
        flanges: vec![bend(0, side.clone(), 20.), bend(2, side, 20.)],
        cutouts: vec![],
        welds: vec![],
        etchings: vec![],
        fasteners: vec![],
    }
}
/// Volume of one bend zone: angle/2 · ((r + t)² − r²) · width.
fn bend_volume(angle: f64, r: f64, t: f64, width: f64) -> f64 {
    angle / 2. * ((r + t).powi(2) - r * r) * width
}
fn apply(f: &mut Fixture, feature: EntityId, sheet: &SheetDefinition) {
    let p = model::prepare_sheet_edit(&f.s, f.s.revision(), actor(), feature, sheet).unwrap();
    Compiler::default()
        .compile(p.prepared.document(), f.s.revision() + 1)
        .unwrap();
    f.s.commit(p.prepared).unwrap();
}
/// Native evaluation of an edit that must be refused; nothing is committed.
fn refused(f: &Fixture, feature: EntityId, sheet: &SheetDefinition) -> String {
    let p = model::prepare_sheet_edit(&f.s, f.s.revision(), actor(), feature, sheet).unwrap();
    let Err(e) = Compiler::default().compile(p.prepared.document(), f.s.revision() + 1) else {
        panic!("the refused edit evaluated");
    };
    assert_eq!(e.entity, Some(feature));
    e.message
}

#[test]
fn flanges_rebuild_from_thickness_radius_angle_and_length() {
    let mut f = fixture(0.5);
    let request = SheetRequest::new("Tray", tray(&f));
    let p = model::prepare_sheet(&f.s, f.s.revision(), actor(), &request).unwrap();
    Compiler::default()
        .compile(p.prepared.document(), f.s.revision() + 1)
        .unwrap();
    f.s.commit(p.prepared).unwrap();
    let (t, r) = (2., 2.);
    let r0 = record(&f.s);
    assert!(r0.issues.is_empty(), "{:?}", r0.issues);
    let folded = 100. * 60. * t + 2. * (bend_volume(PI / 2., r, t, 100.) + 100. * 20. * t);
    near(r0.volume_mm3, folded);
    near(r0.measured_thickness_mm, t);
    assert_eq!(r0.solid_count, 1);
    // An up flange on v = 0 rises outside the edge by r + t.
    let b = bounds(&f.s, request.body);
    near(b.min[1], -(r + t));
    near(b.max[1], 60. + r + t);
    near(b.max[2], t + r + 20.);
    // Developed: base plus two legs of 20 mm and a bend allowance each.
    let allowance = PI / 2. * (r + 0.5 * t);
    near(r0.flat_size_mm[0], 100.);
    near(r0.flat_size_mm[1], 60. + 2. * (20. + allowance));
    // With K = 0.5 the neutral layer is mid-thickness: flat and folded volumes agree.
    near(r0.flat_area_mm2 * t, folded);
    assert_eq!(r0.bends.len(), 2);
    let b0 = &r0.bends[0];
    assert_eq!((b0.flange, b0.edge, b0.direction), (0, 0, "up"));
    near(b0.angle_deg, 90.);
    near(b0.allowance_mm, allowance);
    near(b0.line[0][1], -allowance / 2.);
    near(b0.line[1][0], 100.);

    // The angle parameter drives both flanges; Undo restores the document.
    let before = f.s.document().clone();
    let mut entity = f.s.document().get(f.angle).unwrap().clone();
    let EntityData::Parameter { expression, .. } = &mut entity.data else {
        unreachable!()
    };
    *expression = "120".into();
    let p =
        f.s.prepare(Request {
            expected_revision: f.s.revision(),
            actor: actor(),
            label: "Angle".into(),
            edits: vec![Mutation::Replace(entity)],
        })
        .unwrap();
    f.s.commit(p).unwrap();
    let a = 120f64.to_radians();
    let r1 = record(&f.s);
    near(
        r1.volume_mm3,
        100. * 60. * t + 2. * (bend_volume(a, r, t, 100.) + 100. * 20. * t),
    );
    near(r1.bends[0].angle_deg, 120.);
    near(r1.bends[1].allowance_mm, a * (r + 0.5 * t));
    f.s.undo(f.s.revision(), actor()).unwrap();
    assert_eq!(f.s.document(), &before);

    // Radius and leg length per flange; thickness from a stock edit.
    let mut sheet = model::read_sheet(f.s.document(), request.feature).unwrap();
    sheet.flanges[0].inside_radius = Some(length(5.));
    sheet.flanges[1].length = length(35.);
    apply(&mut f, request.feature, &sheet);
    let r2 = record(&f.s);
    near(
        r2.volume_mm3,
        100. * 60. * t
            + bend_volume(PI / 2., 5., t, 100.)
            + 100. * 20. * t
            + bend_volume(PI / 2., r, t, 100.)
            + 100. * 35. * t,
    );
    near(r2.bends[0].inside_radius_mm, 5.);
    near(r2.flat_area_mm2 * t, r2.volume_mm3);
    let stock = f.s.document().get(f.stock).unwrap().clone();
    let LibraryDefinition::Stock(mut spec) = read(&stock).unwrap().unwrap() else {
        unreachable!()
    };
    let StockKind::Sheet { thickness_mm, .. } = &mut spec.specification else {
        unreachable!()
    };
    *thickness_mm = 3.;
    let p = prepare_library(
        &f.s,
        f.s.revision(),
        actor(),
        &[LibraryDefinition::Stock(spec)
            .entity(f.stock, stock.name.clone())
            .unwrap()],
    )
    .unwrap();
    f.s.commit(p).unwrap();
    let r3 = record(&f.s);
    let t = 3.;
    near(
        r3.volume_mm3,
        100. * 60. * t
            + bend_volume(PI / 2., 5., t, 100.)
            + 100. * 20. * t
            + bend_volume(PI / 2., r, t, 100.)
            + 100. * 35. * t,
    );
    near(r3.measured_thickness_mm, 3.);
    near(r3.flat_area_mm2 * t, r3.volume_mm3);

    // Bend faces keep sheet provenance, distinct from ordinary fillets.
    let m = compile(&f.s);
    let topology = &m.snapshot().shapes[&request.feature].topology;
    for role in [
        "sheet.flange.0.bend.0.a",
        "sheet.flange.0.bend.0.b",
        "sheet.flange.1.leg.a",
        "sheet.flange.1.end",
    ] {
        assert!(
            topology
                .elements
                .iter()
                .any(|e| e.origins.iter().any(|o| o.role == role)),
            "no face with role {role}"
        );
    }
}

#[test]
fn hems_jogs_corners_reliefs_and_cutouts_keep_their_intent() {
    let mut f = fixture(0.4);
    let mut base = tray(&f);
    base.flanges.clear();
    let request = SheetRequest::new("Cover", base);
    let p = model::prepare_sheet(&f.s, f.s.revision(), actor(), &request).unwrap();
    f.s.commit(p.prepared).unwrap();
    let feature = request.feature;
    let (t, r, k) = (2., 2., 0.4);

    // Four 90° flanges meeting at the corners touch: refused, nothing changes.
    let mut sheet = model::read_sheet(f.s.document(), feature).unwrap();
    sheet.flanges = (0..4).map(|e| bend(e, angle(90.), 15.)).collect();
    let before = f.s.document().clone();
    let message = refused(&f, feature, &sheet);
    assert!(message.contains("touch at a corner"), "{message}");
    assert_eq!(f.s.document(), &before);
    // Insets on the short-edge flanges open the corners; reliefs cut the base.
    for i in [1, 3] {
        sheet.flanges[i].start_inset = Some(length(3.));
        sheet.flanges[i].end_inset = Some(length(3.));
        sheet.flanges[i].relief = Some(Relief {
            width: length(3.),
            depth: length(4.),
        });
    }
    apply(&mut f, feature, &sheet);
    let rec = record(&f.s);
    let quarter = bend_volume(PI / 2., r, t, 1.);
    let expected =
        100. * 60. * t + 2. * 100. * (quarter + 15. * t) + 2. * 54. * (quarter + 15. * t)
            - 4. * 3. * 4. * t;
    near(rec.volume_mm3, expected);
    assert_eq!(rec.bends.len(), 4);
    let allowance = PI / 2. * (r + k * t);
    near(
        rec.flat_area_mm2,
        100. * 60. + 2. * 100. * (15. + allowance) + 2. * 54. * (15. + allowance) - 4. * 12.,
    );

    // A hem and a jog replace the short-edge flanges and keep their values.
    sheet.flanges[1].kind = FlangeKind::Hem { gap: length(1.) };
    sheet.flanges[1].direction = BendDirection::Down;
    sheet.flanges[3].kind = FlangeKind::Jog {
        angle: angle(90.),
        offset: length(12.),
    };
    apply(&mut f, feature, &sheet);
    let reopened = model::read_sheet(f.s.document(), feature).unwrap();
    assert_eq!(
        reopened.flanges[1].kind,
        FlangeKind::Hem { gap: length(1.) }
    );
    let rec = record(&f.s);
    let hem = bend_volume(PI, 0.5, t, 54.) + 54. * 15. * t;
    // Jog: 12 = t + 2r + straight for 90° bends.
    let straight = 12. - t - 2. * r;
    let jog = 2. * bend_volume(PI / 2., r, t, 54.) + 54. * (straight + 15.) * t;
    let expected = 100. * 60. * t + 2. * 100. * (quarter + 15. * t) + hem + jog - 4. * 3. * 4. * t;
    near(rec.volume_mm3, expected);
    assert_eq!(rec.bends.len(), 5);
    let hem_bend = rec.bends.iter().find(|b| b.flange == 1).unwrap();
    assert_eq!(hem_bend.direction, "down");
    near(hem_bend.angle_deg, 180.);
    near(hem_bend.inside_radius_mm, 0.5);
    // The hem folds under the base: its leg lies 1 mm below the base face.
    let b = bounds(&f.s, request.body);
    near(b.min[2], -(1. + t));
    // The jog leg ends 12 mm above the base face (plus thickness).
    let jog_bends: Vec<_> = rec.bends.iter().filter(|b| b.flange == 3).collect();
    assert_eq!(jog_bends.len(), 2);
    assert_eq!(
        (jog_bends[0].direction, jog_bends[1].direction),
        ("up", "down")
    );
    near(jog_bends[1].zone_mm[0], allowance + straight);

    // Cutouts in the base and in a flange leg follow folded coordinates.
    sheet.cutouts = vec![
        Cutout {
            face: CutoutFace::Base,
            shape: CutoutShape::Circle {
                center: [length(50.), length(30.)],
                diameter: length(10.),
            },
        },
        Cutout {
            face: CutoutFace::Flange { index: 0 },
            shape: CutoutShape::Rectangle {
                center: [length(50.), length(8.)],
                size: [length(20.), length(6.)],
            },
        },
    ];
    apply(&mut f, feature, &sheet);
    let cut = record(&f.s);
    near(cut.volume_mm3, expected - PI * 25. * t - 120. * t);
    assert_eq!(cut.flat.loops.len(), 3);
    // The leg cutout sits beyond flange 0's bend allowance in the flat.
    let hole = cut
        .flat
        .loops
        .iter()
        .filter(|l| !l.outer)
        .map(|l| {
            let pts: Vec<_> = l.edges.iter().map(|e| e.ends().0).collect();
            let ys: Vec<_> = pts.iter().map(|p| p[1]).collect();
            ys.iter().copied().fold(f64::INFINITY, f64::min)
        })
        .fold(f64::INFINITY, f64::min);
    near(hole, -(allowance + 8. + 3.));
    // Moving the flange leg moves its cutout with it: a longer radius keeps
    // the cutout on the leg, and the folded volume stays consistent.
    sheet.flanges[0].inside_radius = Some(length(4.));
    apply(&mut f, feature, &sheet);
    near(
        record(&f.s).volume_mm3,
        expected - PI * 25. * t - 120. * t - 100. * quarter + bend_volume(PI / 2., 4., t, 100.),
    );

    // A cutout outside its face and an edge that does not exist are refused.
    let mut wrong = sheet.clone();
    wrong.cutouts[0].shape = CutoutShape::Circle {
        center: [length(2.), length(30.)],
        diameter: length(10.),
    };
    let message = refused(&f, feature, &wrong);
    assert!(message.contains("not fully inside"), "{message}");
    let mut wrong = sheet.clone();
    wrong.flanges[0].edge = 7;
    let message = refused(&f, feature, &wrong);
    assert!(message.contains("no edge 7"), "{message}");
    let mut wrong = sheet.clone();
    wrong.flanges[3].kind = FlangeKind::Jog {
        angle: angle(90.),
        offset: length(3.),
    };
    let e = model::prepare_sheet_edit(&f.s, f.s.revision(), actor(), feature, &wrong).unwrap_err();
    assert!(e.message.contains("too small"), "{}", e.message);
    // The last valid part is still the committed one.
    near(
        record(&f.s).volume_mm3,
        expected - PI * 25. * t - 120. * t - 100. * quarter + bend_volume(PI / 2., 4., t, 100.),
    );

    // Save and reopen keep every flange, hem, jog and cutout value.
    let mut bytes = vec![];
    project_file::write(
        &ProjectFile::new(f.s.document().clone()).unwrap(),
        &mut bytes,
        Default::default(),
    )
    .unwrap();
    let opened = project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project;
    assert_eq!(&opened.document, f.s.document());
    assert_eq!(model::read_sheet(&opened.document, feature).unwrap(), sheet);
    let reopened = Compiler::default().compile(&opened.document, 0).unwrap();
    assert_eq!(
        reopened.sheet_metal(&opened.document).unwrap(),
        vec![record(&f.s)]
    );
}

#[test]
fn s_bend_preserves_the_specified_straight_when_radius_changes_and_relief_is_cut() {
    let mut f = fixture(0.5);
    let mut sheet = tray(&f);
    sheet.flanges.clear();
    let request = SheetRequest::new("Sliding cover", sheet);
    let p = model::prepare_sheet(&f.s, f.s.revision(), actor(), &request).unwrap();
    f.s.commit(p.prepared).unwrap();
    let mut sheet = request.sheet.clone();
    for radius in [1.5, 3.] {
        sheet.flanges = vec![Flange {
            kind: FlangeKind::SBend {
                angle: angle(45.),
                straight: length(1.),
                reference: model::FlangeReference::Edge,
            },
            inside_radius: Some(length(radius)),
            start_inset: Some(length(3.)),
            end_inset: Some(length(4.)),
            relief: Some(Relief {
                width: length(2.),
                depth: length(5.),
            }),
            ..bend(0, angle(90.), 15.)
        }];
        apply(&mut f, request.feature, &sheet);
        let rec = record(&f.s);
        assert_eq!(rec.solid_count, 1);
        assert_eq!(rec.bends.len(), 2);
        near(rec.bends[1].zone_mm[0] - rec.bends[0].zone_mm[1], 1.);
        let offset = (2. * radius + 2.) * (1. - std::f64::consts::FRAC_1_SQRT_2)
            + std::f64::consts::FRAC_1_SQRT_2;
        near(bounds(&f.s, request.body).max[2], 2. + offset);
        let area = 6000. - 2. * 2. * 5. + 93. * (PI / 2. * (radius + 1.) + 1. + 15.);
        near(rec.flat_area_mm2, area);
        near(rec.volume_mm3, area * 2.);
    }
    let mut bytes = Vec::new();
    project_file::write(
        &ProjectFile::new(f.s.document().clone()).unwrap(),
        &mut bytes,
        Default::default(),
    )
    .unwrap();
    let opened = project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project
    .document;
    assert_eq!(
        model::read_sheet(&opened, request.feature).unwrap().flanges,
        sheet.flanges
    );
}

#[test]
fn positioned_sketch_flange_tracks_its_authored_line_in_fold_and_flat() {
    use multicad_core::{
        constraint_sketch::source::Source,
        model::{FlangeFoldSide, FlangePosition, FlangeReference},
        sketch::Datum,
    };

    let mut f = fixture(0.5);
    let (sketch, edits) = Source::create(Datum::Xy, "Bend lines").unwrap();
    f.s.apply(Request {
        expected_revision: f.s.revision(),
        actor: actor(),
        label: "Create bend sketch".into(),
        edits,
    })
    .unwrap();
    let mut source = Source::read(f.s.document(), sketch).unwrap().0;
    let [a, b] = [[12., 35.], [84., 35.]].map(|at| source.add_point(at));
    let selected = source.add_line(a, b);
    source.sketch.curves.last_mut().unwrap().construction = true;
    let [c, d] = [[0., 25.], [100., 25.]].map(|at| source.add_point(at));
    let other = source.add_line(c, d);
    let edits = source.replace(f.s.document(), sketch).unwrap();
    f.s.apply(Request {
        expected_revision: f.s.revision(),
        actor: actor(),
        label: "Draw bend candidates".into(),
        edits,
    })
    .unwrap();

    let mut sheet = tray(&f);
    sheet.flanges.clear();
    let request = SheetRequest::new("Sketch bend", sheet);
    let prepared = model::prepare_sheet(&f.s, f.s.revision(), actor(), &request).unwrap();
    f.s.commit(prepared.prepared).unwrap();
    let mut sheet = request.sheet.clone();
    let reference = FlangeReference::SketchLine {
        sketch,
        curve: selected,
        side: FlangeFoldSide::Left,
    };
    let flange = |position, degrees| Flange {
        kind: FlangeKind::PositionedBend {
            angle: angle(degrees),
            reference,
            position,
        },
        ..bend(0, angle(90.), 20.)
    };
    let allowance = (PI / 2.) * 3.;
    for (position, root_y, max_y) in [
        (FlangePosition::Inside, 33., 37.),
        (FlangePosition::Center, 32., 36.),
        (FlangePosition::Outside, 31., 35.),
    ] {
        sheet.flanges = vec![flange(position, 90.)];
        apply(&mut f, request.feature, &sheet);
        let model = compile(&f.s);
        let solid = model.solid(model.snapshot().bodies[&request.body]).unwrap();
        near(solid.bounds().unwrap().max[1], max_y);
        near(solid.bounds().unwrap().max[2], 24.);
        let guides = &model.sheet_flange_guides(f.s.document())[&request.body];
        assert_eq!(guides.len(), 1);
        let guide = &guides[0];
        assert_eq!(guide.reference, reference);
        for p in guide.span_mm {
            near(p[1], root_y);
        }
        for p in guide.reference_span_mm {
            near(p[1], 35.);
        }
        near(guide.width_mm(), 100.);
        near(guide.point_mm(guide.leg[1], 50.)[2], 24.);
        let flat = model.unfold(f.s.document(), request.body).unwrap();
        let [[_, min_y], [_, max_y]] = flat.cut.bounds_mm().unwrap();
        near(min_y, 0.);
        near(max_y, root_y + allowance + 20.);
        near(flat.area_mm2 * 2., solid.volume_mm3().unwrap());
        for p in flat.bends[0].record.line {
            near(p[1], root_y + allowance / 2.);
        }
    }

    // S bends start at the sketch line and return parallel to the sheet.
    sheet.flanges = vec![Flange {
        kind: FlangeKind::SBend {
            angle: angle(45.),
            straight: length(1.),
            reference,
        },
        ..bend(0, angle(45.), 20.)
    }];
    apply(&mut f, request.feature, &sheet);
    let folded = compile(&f.s);
    let guide = &folded.sheet_flange_guides(f.s.document())[&request.body][0];
    assert_eq!(guide.reference, reference);
    near(guide.span_mm[0][1], 35.);
    near(guide.leg[1][1], guide.leg[0][1]);
    let flat = folded.unfold(f.s.document(), request.body).unwrap();
    near(
        flat.cut.bounds_mm().unwrap()[1][1],
        35. + allowance + 1. + 20.,
    );

    sheet.flanges = vec![flange(FlangePosition::Center, -90.)];
    apply(&mut f, request.feature, &sheet);
    let mut source = Source::read(f.s.document(), sketch).unwrap().0;
    for point in &mut source.sketch.points {
        if [a, b].contains(&point.id) {
            point.position_mm[1] += 4.;
        }
    }
    assert!(source.sketch.curves.iter().any(|curve| curve.id == other));
    let edits = source.replace(f.s.document(), sketch).unwrap();
    f.s.apply(Request {
        expected_revision: f.s.revision(),
        actor: actor(),
        label: "Move the selected bend line".into(),
        edits,
    })
    .unwrap();

    let mut bytes = vec![];
    project_file::write(
        &ProjectFile::new(f.s.document().clone()).unwrap(),
        &mut bytes,
        Default::default(),
    )
    .unwrap();
    let opened = project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project
    .document;
    let saved = model::read_sheet(&opened, request.feature).unwrap();
    assert_eq!(
        saved.flanges[0].kind,
        flange(FlangePosition::Center, -90.).kind
    );
    let evaluated = Compiler::default().compile(&opened, 0).unwrap();
    let guides = evaluated.sheet_flange_guides(&opened);
    let guide = &guides[&request.body][0];
    assert_eq!(guide.reference, reference);
    assert_eq!(guide.direction, BendDirection::Down);
    for p in guide.span_mm {
        near(p[1], 36.);
    }
    for p in guide.reference_span_mm {
        near(p[1], 39.);
    }
    let solid = evaluated
        .solid(evaluated.snapshot().bodies[&request.body])
        .unwrap();
    near(solid.bounds().unwrap().max[1], 40.);
    near(solid.bounds().unwrap().min[2], -22.);
    let flat = evaluated.unfold(&opened, request.body).unwrap();
    assert_eq!(flat.bends[0].record.direction, "down");
    assert_eq!(flat.bends[0].record.reference, reference);
    assert_eq!(flat.bends[0].record.position, Some(FlangePosition::Center));
    near(flat.bends[0].record.angle_deg, 90.);
    for p in flat.bends[0].record.line {
        near(p[1], 36. + allowance / 2.);
    }
    near(flat.cut.bounds_mm().unwrap()[1][1], 36. + allowance + 20.);
}

#[test]
fn positioned_oblique_flange_keeps_other_edges_and_refuses_a_moving_opening() {
    use multicad_core::{
        constraint_sketch::source::Source,
        model::{FlangeFoldSide, FlangePosition, FlangeReference},
        sketch::Datum,
    };
    let mut f = fixture(0.5);
    let (sketch, edits) = Source::create(Datum::Xy, "Oblique bend").unwrap();
    f.s.apply(Request {
        expected_revision: f.s.revision(),
        actor: actor(),
        label: "Create an oblique bend sketch".into(),
        edits,
    })
    .unwrap();
    let mut source = Source::read(f.s.document(), sketch).unwrap().0;
    let [a, b] = [[-15., 35.], [115., 27.]].map(|at| source.add_point(at));
    let selected = source.add_line(a, b);
    let edits = source.replace(f.s.document(), sketch).unwrap();
    f.s.apply(Request {
        expected_revision: f.s.revision(),
        actor: actor(),
        label: "Draw an oblique bend across the sheet".into(),
        edits,
    })
    .unwrap();

    let mut sheet = tray(&f);
    sheet.flanges.truncate(1);
    let request = SheetRequest::new("Oblique formed sheet", sheet);
    let prepared = model::prepare_sheet(&f.s, f.s.revision(), actor(), &request).unwrap();
    f.s.commit(prepared.prepared).unwrap();
    let mut sheet = request.sheet.clone();
    sheet.flanges.push(Flange {
        kind: FlangeKind::PositionedBend {
            angle: angle(75.),
            reference: FlangeReference::SketchLine {
                sketch,
                curve: selected,
                side: FlangeFoldSide::Left,
            },
            position: FlangePosition::Center,
        },
        ..bend(0, angle(75.), 18.)
    });
    let opening = |center_y| Cutout {
        face: CutoutFace::Base,
        shape: CutoutShape::Circle {
            center: [length(50.), length(center_y)],
            diameter: length(4.),
        },
    };
    sheet.cutouts = vec![opening(12.)];
    apply(&mut f, request.feature, &sheet);
    let evaluated = compile(&f.s);
    let flat = evaluated.unfold(f.s.document(), request.body).unwrap();
    assert_eq!(flat.bends.len(), 2);
    assert_eq!(flat.cut.loops.len(), 2);
    let guides = &evaluated.sheet_flange_guides(f.s.document())[&request.body];
    assert_eq!(guides.len(), 2);
    let [p, q] = guides[1].reference_span_mm;
    let mut x = [p[0], q[0]];
    x.sort_by(f64::total_cmp);
    near(x[0], 0.);
    near(x[1], 100.);
    assert!(guides[1].outward[0] > 0. && guides[1].outward[1] > 0.);
    let before = f.s.document().clone();
    sheet.cutouts = vec![opening(45.)];
    let message = refused(&f, request.feature, &sheet);
    assert!(message.contains("inside its face"), "{message}");
    assert_eq!(f.s.document(), &before);

    let (cut_sketch, edits) = Source::create(Datum::Xy, "Downstream cut").unwrap();
    f.s.apply(Request {
        expected_revision: f.s.revision(),
        actor: actor(),
        label: "Create a cut sketch after the fold".into(),
        edits,
    })
    .unwrap();
    let mut source = Source::read(f.s.document(), cut_sketch).unwrap().0;
    let center = source.add_point([20., 10.]);
    source.add_circle(center, 1.5);
    let region = multicad_core::sketch_regions::extract(&source).regions[0].intent();
    let edits = source.replace(f.s.document(), cut_sketch).unwrap();
    f.s.apply(Request {
        expected_revision: f.s.revision(),
        actor: actor(),
        label: "Draw the cut profile".into(),
        edits,
    })
    .unwrap();
    let cut = model::SheetProfileCutDefinition {
        output: BodyOutput { body: request.body },
        input: model::BodyInput {
            body: request.body,
            producer: request.feature,
        },
        profile: model::ProfileSource {
            sketch: cut_sketch,
            region,
        },
        face: CutoutFace::Base,
    };
    let prepared =
        model::prepare_sheet_profile_cut(&f.s, f.s.revision(), actor(), EntityId::new(), &cut)
            .unwrap();
    f.s.commit(prepared.prepared).unwrap();
    let pierced = compile(&f.s);
    let pierced_flat = pierced.unfold(f.s.document(), request.body).unwrap();
    assert_eq!(pierced_flat.cut.loops.len(), 3);
    near(flat.area_mm2 - pierced_flat.area_mm2, PI * 1.5f64.powi(2));
    assert_eq!(flat.bends, pierced_flat.bends);
}

#[test]
fn a_bend_line_remains_attached_to_the_flat_sheet_after_apply_edit_and_reopen() {
    use multicad_core::{
        constraint_sketch::source::Source,
        model::{FlangeFoldSide, FlangePosition, FlangeReference},
        references::{
            AnalyticGeometry, GeometryIntent, ReferenceAddress, Resolution, TopologyKind,
        },
        sketch::{self, CreationPlane, PlaneOptions},
        sketch_external::{self, Behavior, CaptureInput, CaptureRequest, Method},
    };
    let mut f = fixture(0.5);
    let mut sheet = tray(&f);
    sheet.flanges.clear();
    let request = SheetRequest::new("Flat sheet for a fold sketch", sheet);
    let prepared = model::prepare_sheet(&f.s, f.s.revision(), actor(), &request).unwrap();
    f.s.commit(prepared.prepared).unwrap();
    let evaluated = compile(&f.s);
    let topology = &evaluated.snapshot().shapes[&request.feature].topology;
    let face = topology
        .elements
        .iter()
        .find(|element| {
            element.key.kind == TopologyKind::Face
                && matches!(element.geometry, Some(AnalyticGeometry::Plane { frame })
                if frame.normal()[2].abs() > 0.99 && (frame.origin_mm[2] - 2.).abs() < 1e-6)
                && !element.frames.is_empty()
        })
        .unwrap();
    let created = sketch::prepare_new(
        &f.s,
        f.s.revision(),
        actor(),
        "Bend lines on the sheet face",
        CreationPlane::Face {
            snapshot: topology,
            key: face.key,
            anchor: Some(&face.frames[0].origin),
        },
        PlaneOptions::default(),
    )
    .unwrap();
    let id = created.sketch;
    let frame = created.frame;
    f.s.commit(created.prepared).unwrap();
    let EntityData::Sketch { definition, .. } = &f.s.document().get(id).unwrap().data else {
        panic!("Expected a sketch");
    };
    let mut source = Source::from_definition(definition).unwrap();
    let [a, b] =
        [[12., 35., 2.], [84., 35., 2.]].map(|point| source.add_point(frame.coordinates(point)));
    let selected = source.add_line(a, b);
    let edits = source.replace(f.s.document(), id).unwrap();
    f.s.apply(Request {
        expected_revision: f.s.revision(),
        actor: actor(),
        label: "Draw the attached bend line".into(),
        edits,
    })
    .unwrap();

    let mut sheet = request.sheet.clone();
    sheet.flanges.push(Flange {
        kind: FlangeKind::PositionedBend {
            angle: angle(90.),
            reference: FlangeReference::SketchLine {
                sketch: id,
                curve: selected,
                side: FlangeFoldSide::Left,
            },
            position: FlangePosition::Center,
        },
        ..bend(0, angle(90.), 20.)
    });
    let before = f.s.document().clone();
    let (plane, anchor) = multicad_core::sketch_regions::supporting_face(&before, id).unwrap();
    assert_eq!(anchor.target, request.feature);
    let original_intent = anchor.geometry.clone().unwrap();

    // A projection from a later body producer still depends on the formed
    // result. Moving the cap attachment must not hide this separate path.
    let mut cyclic = Session::new(before.clone()).unwrap();
    let downstream = model::TransformRequest::new(
        model::BodyInput {
            body: request.body,
            producer: request.feature,
        },
        model::NumericTransform {
            translation: [3., 0., 0.].map(length),
            ..Default::default()
        },
    );
    let moved = model::prepare_transform(&cyclic, cyclic.revision(), actor(), &downstream).unwrap();
    cyclic.commit(moved.prepared).unwrap();
    let native = compile(&cyclic);
    let topology = native.snapshot().shapes[&downstream.feature]
        .topology
        .clone();
    let edge = topology
        .elements
        .iter()
        .find(|element| {
            matches!(element.geometry, Some(AnalyticGeometry::Line { a_mm, b_mm })
            if (a_mm[2] - 2.).abs() < 1e-6 && (b_mm[2] - 2.).abs() < 1e-6)
                && element.key.kind == TopologyKind::Edge
        })
        .unwrap();
    let input = CaptureInput {
        sketch: id,
        source: downstream.feature,
        intent: GeometryIntent::capture(&topology, edge.key).unwrap(),
        method: Method::Coplanar,
        behavior: Behavior::ReferenceOnly,
    };
    let topologies = [
        (downstream.feature, topology),
        (
            request.feature,
            native.snapshot().shapes[&request.feature].topology.clone(),
        ),
    ]
    .into();
    let projection =
        CaptureRequest::new(cyclic.document(), cyclic.revision(), input, &topologies).unwrap();
    let mutations = sketch_external::capture_edits(
        cyclic.document(),
        cyclic.revision(),
        &projection,
        &topologies,
    )
    .unwrap();
    cyclic
        .apply(Request {
            expected_revision: cyclic.revision(),
            actor: actor(),
            label: "Project the current sheet edge independently".into(),
            edits: mutations,
        })
        .unwrap();
    let cyclic_source = cyclic.document().clone();
    let error =
        model::prepare_sheet_edit(&cyclic, cyclic.revision(), actor(), request.feature, &sheet)
            .expect_err("The separate projection must still close a dependency cycle");
    assert_eq!(error.code, ErrorCode::InvalidRequest);
    assert!(error.message.contains("dependency cycle"), "{error}");
    assert_eq!(cyclic.document(), &cyclic_source);

    let prepared =
        model::prepare_sheet_edit(&f.s, f.s.revision(), actor(), request.feature, &sheet).unwrap();
    assert_eq!(f.s.document(), &before);
    let candidate = prepared.prepared.document();
    let (candidate_plane, link) =
        multicad_core::sketch_regions::supporting_face(candidate, id).unwrap();
    assert_eq!(candidate_plane, plane);
    assert_eq!(link.geometry.as_ref(), Some(&original_intent));
    let blank = link.target;
    assert_eq!(
        model::sheet_flat_support_owner(candidate, blank).unwrap(),
        request.feature
    );
    let inspect = |document: &Document, revision, y| {
        let compiler = Compiler::default();
        let report = compiler
            .sketch_reference_report(document, revision, id, None)
            .unwrap();
        let face = report
            .get(ReferenceAddress {
                owner: plane,
                reference: original_intent.id,
            })
            .unwrap();
        assert_eq!(face.source, blank);
        assert!(matches!(face.resolution, Resolution::Resolved { .. }));
        let folded = compiler.compile(document, revision).unwrap();
        assert_eq!(folded.snapshot().bodies[&request.body], request.feature);
        assert!(
            !folded
                .snapshot()
                .bodies
                .values()
                .any(|producer| *producer == blank)
        );
        let guides = folded.sheet_flange_guides(document);
        let guide = &guides[&request.body][0];
        let flat = folded.unfold(document, request.body).unwrap();
        assert_eq!(guide.reference, sheet.flanges[0].reference());
        assert_eq!(flat.bends[0].record.reference, guide.reference);
        for point in guide.reference_span_mm {
            near(point[1], y);
            near(point[2], 0.);
        }
        for point in flat.bends[0].record.line {
            near(point[1], y - 3. + PI * 3. / 4.);
        }
        folded.solid(request.feature).unwrap().bounds().unwrap()
    };
    let preview = inspect(candidate, f.s.revision() + 1, 35.);
    f.s.commit(prepared.prepared).unwrap();
    assert_eq!(inspect(f.s.document(), f.s.revision(), 35.), preview);

    let EntityData::Sketch { definition, .. } = &f.s.document().get(id).unwrap().data else {
        panic!("bend sketch")
    };
    let mut source = Source::from_definition(definition).unwrap();
    for (point, world) in [a, b].into_iter().zip([[12., 39., 2.], [84., 39., 2.]]) {
        source
            .sketch
            .points
            .iter_mut()
            .find(|entry| entry.id == point)
            .unwrap()
            .position_mm = frame.coordinates(world);
    }
    let edits = source.replace(f.s.document(), id).unwrap();
    f.s.apply(Request {
        expected_revision: f.s.revision(),
        actor: actor(),
        label: "Move the live bend line".into(),
        edits,
    })
    .unwrap();
    let changed = inspect(f.s.document(), f.s.revision(), 39.);
    assert_ne!(changed, preview);

    let mut bytes = vec![];
    project_file::write(
        &ProjectFile::new(f.s.document().clone()).unwrap(),
        &mut bytes,
        Default::default(),
    )
    .unwrap();
    let opened = project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project;
    assert!(
        opened
            .capabilities()
            .contains(model::SHEET_FLAT_SUPPORT_CAPABILITY)
    );
    assert_eq!(
        model::read_sheet(&opened.document, request.feature)
            .unwrap()
            .flanges[0],
        sheet.flanges[0]
    );
    let (_, anchor) = multicad_core::sketch_regions::supporting_face(&opened.document, id).unwrap();
    assert_eq!(anchor.target, blank);
    assert_eq!(anchor.geometry.as_ref(), Some(&original_intent));
    assert_eq!(inspect(&opened.document, 0, 39.), changed);

    let saved = Session::new(opened.document).unwrap();
    let mut resized = model::read_sheet(saved.document(), request.feature).unwrap();
    let SheetBase::Rectangle {
        length: base_length,
        ..
    } = &mut resized.base
    else {
        panic!("rectangular base")
    };
    *base_length = length(112.);
    let changed_base =
        model::prepare_sheet_edit(&saved, saved.revision(), actor(), request.feature, &resized)
            .unwrap();
    assert_ne!(
        multicad_core::references::dependency_hash(saved.document(), blank).unwrap(),
        multicad_core::references::dependency_hash(changed_base.prepared.document(), blank)
            .unwrap()
    );
}
