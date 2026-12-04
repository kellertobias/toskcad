use multicad_core::{
    commands::{Actor, Channel, Request, Session},
    constraint_sketch::{Curve, CurveKind, SplineBasis, source::Source},
    document::EntityId,
    sketch::{Datum, Geometry},
};

pub const START: [f64; 2] = [500., 500.];
pub const ARC_START: [f64; 2] = [2500., 500.];
pub const ARC_CENTER: [f64; 2] = [2500., 1500.];
pub const POLES: [[f64; 2]; 4] = [
    [3500., 1500.],
    [3500., 2300.],
    [4200., 3100.],
    [4900., 3100.],
];
pub const CIRCLE_CENTER: [f64; 2] = [6300., 4800.];
pub const CIRCLE_RADIUS: f64 = 1000.;

fn actor() -> Actor {
    Actor::local(Channel::Ui)
}

pub fn authored_sketch(
    session: &mut Session,
) -> (EntityId, [EntityId; 3], Vec<Geometry>, EntityId) {
    let (sketch, edits) =
        Source::create(Datum::Xy, "Chosen path with extra sketch entities").unwrap();
    session
        .apply(Request {
            expected_revision: session.revision(),
            actor: actor(),
            label: "New route sketch".into(),
            edits,
        })
        .unwrap();
    let mut source = Source::read(session.document(), sketch).unwrap().0;
    let [entry, arc_start, arc_center] = [START, ARC_START, ARC_CENTER];
    let poles = POLES;
    let start = source.add_point(entry);
    let tangent = source.add_point(arc_start);
    let center = source.add_point(arc_center);
    let pole_ids = poles.map(|point| source.add_point(point));
    let line = source.add_line(start, tangent);
    let arc = EntityId::new();
    let spline = EntityId::new();
    let basis = SplineBasis::open_uniform(3, 4).unwrap();
    source.sketch.curves.extend([
        Curve {
            id: arc,
            construction: false,
            kind: CurveKind::Arc {
                center,
                start: tangent,
                end: pole_ids[0],
                clockwise: false,
            },
        },
        Curve {
            id: spline,
            construction: false,
            kind: CurveKind::BSpline {
                poles: pole_ids.to_vec(),
                basis: basis.clone(),
            },
        },
    ]);
    let stray_start = source.add_point([500., 4500.]);
    let stray_end = source.add_point([1100., 4500.]);
    source.add_line(stray_start, stray_end);
    let circle_center = source.add_point(CIRCLE_CENTER);
    let circle = source.add_circle(circle_center, CIRCLE_RADIUS);
    let edits = source.replace(session.document(), sketch).unwrap();
    session
        .apply(Request {
            expected_revision: session.revision(),
            actor: actor(),
            label: "Draw mixed route and extra entities".into(),
            edits,
        })
        .unwrap();
    let equivalent = vec![
        Geometry::Line {
            id: EntityId::new(),
            a: entry,
            b: arc_start,
        },
        Geometry::Arc {
            id: EntityId::new(),
            center: arc_center,
            a: arc_start,
            b: poles[0],
            clockwise: false,
        },
        Geometry::BSpline {
            id: EntityId::new(),
            poles: poles.to_vec(),
            basis,
        },
    ];
    (sketch, [line, arc, spline], equivalent, circle)
}
