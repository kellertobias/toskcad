use multicad_core::{
    commands::{Actor, Channel, Request, Session},
    constraint_sketch::{Curve, CurveKind, SplineBasis, source::Source},
    document::{Document, EntityId},
    model::{self, BodyInput, BodyOutput, LevelDefinition, SlabDefinition, SlabKind, length},
    sketch::{Datum, Geometry},
};

pub const MAIN_SLAB: &str = "Main slab";
pub const OTHER_SLAB: &str = "Upper slab";
pub const SLAB_SIZE: [f64; 2] = [9000., 7000.];
pub const THICKNESS: f64 = 200.;
pub const CENTER: [f64; 2] = [6350., 4000.];
pub const RADIUS: f64 = 550.;
pub const START: [f64; 2] = [1000., 900.];
pub const ARC_START: [f64; 2] = [2600., 900.];
pub const ARC_CENTER: [f64; 2] = [2600., 1700.];
pub const ARC_THROUGH: [f64; 2] = [3_165.685_424_949_238, 1_134.314_575_050_762];
pub const POLES: [[f64; 2]; 4] = [
    [3400., 1700.],
    [3400., 2250.],
    [4000., 2850.],
    [4700., 2850.],
];
pub const CLOSURE: [[f64; 2]; 3] = [[4700., 3900.], [1000., 3900.], START];
pub const MIXED_INTERIOR: [f64; 2] = [1800., 2400.];

fn actor() -> Actor {
    Actor::local(Channel::Ui)
}

pub fn slabs() -> (Session, [BodyInput; 2]) {
    let mut session = Session::new(Document::new("Architecture outline cutouts").unwrap()).unwrap();
    let [width, depth] = SLAB_SIZE;
    let receivers = [
        (MAIN_SLAB, "Ground floor", 0.),
        (OTHER_SLAB, "Second floor", 3000.),
    ]
    .map(|(name, floor, elevation)| {
        let (level, prepared) = model::prepare_level(
            &session,
            session.revision(),
            actor(),
            floor,
            &LevelDefinition {
                elevation: length(elevation),
                height: length(3000.),
                slab_thickness: length(THICKNESS),
            },
        )
        .unwrap();
        session.commit(prepared).unwrap();
        let prepared = model::prepare_slab(
            &session,
            session.revision(),
            actor(),
            name,
            &SlabDefinition {
                pedestal: None,
                room_walls: vec![],
                output: BodyOutput {
                    body: EntityId::new(),
                },
                level,
                kind: SlabKind::Slab,
                outline: [[0., 0.], [width, 0.], SLAB_SIZE, [0., depth]]
                    .map(|point| point.map(length))
                    .to_vec(),
                thickness: None,
                holes: vec![],
            },
            None,
        )
        .unwrap();
        let output = prepared.outputs[0].clone();
        session.commit(prepared.prepared).unwrap();
        BodyInput {
            body: output.body,
            producer: output.feature,
        }
    });
    (session, receivers)
}

pub fn mixed_outline() -> Vec<Geometry> {
    let mut curves = vec![
        Geometry::Line {
            id: EntityId::new(),
            a: START,
            b: ARC_START,
        },
        Geometry::Arc {
            id: EntityId::new(),
            center: ARC_CENTER,
            a: ARC_START,
            b: POLES[0],
            clockwise: false,
        },
        Geometry::BSpline {
            id: EntityId::new(),
            poles: POLES.to_vec(),
            basis: SplineBasis::open_uniform(3, 4).unwrap(),
        },
    ];
    let [finish, back, start] = CLOSURE;
    for (a, b) in [(POLES[3], finish), (finish, back), (back, start)] {
        curves.push(Geometry::Line {
            id: EntityId::new(),
            a,
            b,
        });
    }
    curves
}

pub fn sketch_with_multiple_outlines(session: &mut Session) -> (EntityId, EntityId, Vec<EntityId>) {
    let (sketch, edits) = Source::create(Datum::Xy, "Two candidate openings").unwrap();
    session
        .apply(Request {
            expected_revision: session.revision(),
            actor: actor(),
            label: "New plan sketch".into(),
            edits,
        })
        .unwrap();
    let mut source = Source::read(session.document(), sketch).unwrap().0;
    let center = source.add_point(CENTER);
    let circle_id = source.add_circle(center, RADIUS);
    let start = source.add_point(START);
    let arc_start = source.add_point(ARC_START);
    let arc_center = source.add_point(ARC_CENTER);
    let poles = POLES.map(|point| source.add_point(point));
    let line = source.add_line(start, arc_start);
    let arc = EntityId::new();
    let spline = EntityId::new();
    source.sketch.curves.extend([
        Curve {
            id: arc,
            construction: false,
            kind: CurveKind::Arc {
                center: arc_center,
                start: arc_start,
                end: poles[0],
                clockwise: false,
            },
        },
        Curve {
            id: spline,
            construction: false,
            kind: CurveKind::BSpline {
                poles: poles.to_vec(),
                basis: SplineBasis::open_uniform(3, 4).unwrap(),
            },
        },
    ]);
    let corner = source.add_point(CLOSURE[0]);
    let back = source.add_point(CLOSURE[1]);
    let mixed = vec![
        line,
        arc,
        spline,
        source.add_line(poles[3], corner),
        source.add_line(corner, back),
        source.add_line(back, start),
    ];
    let stray_start = source.add_point([5800., 1600.]);
    let stray_end = source.add_point([7100., 1600.]);
    source.add_line(stray_start, stray_end);
    let edits = source.replace(session.document(), sketch).unwrap();
    session
        .apply(Request {
            expected_revision: session.revision(),
            actor: actor(),
            label: "Draw two outlines and a stray line".into(),
            edits,
        })
        .unwrap();
    (sketch, circle_id, mixed)
}
