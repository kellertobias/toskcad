//! CAD-458: fillets and chamfers on an extruded plate with a round hole,
//! through the model commands that the UI and MCP share. A sketch on the
//! top face of a box holds a rectangle and a circle inside it; the region
//! between them is extruded as a new body. Its top cap edges and the rim of
//! the hole are then filleted or chamfered.
use multicad_core::{
    commands::{Actor, Channel, Request, Session},
    constraint_sketch::{Curve, CurveKind, source::Source},
    document::{Document, EntityId},
    model::{
        self, BodyInput, EdgeTreatmentParameters, EdgeTreatmentProfile, EdgeTreatmentRequest,
        Extent, ExtrudeParameters, ExtrudeRequest, PrimitiveFrame, PrimitiveParameters,
        PrimitiveRequest, Termination, length,
    },
    references::{AnalyticGeometry, GeometryIntent, TopologyKind},
    sketch::{self, CreationPlane, PlaneOptions},
};
use multicad_kernel::NativeRegionQueries;
use multicad_model::{Compiler, GeometryBackend, Model};
use std::f64::consts::PI;

/// The plate: a 30 x 20 rectangle from `(5, 5)` on the box top at z = 10,
/// extruded 6 mm, with a round hole of radius 6 at its center.
const W: f64 = 30.;
const D: f64 = 20.;
const H: f64 = 6.;
const R: f64 = 6.;
const TOP: f64 = 16.;

fn actor() -> Actor {
    Actor::local(Channel::Ui)
}

fn compile(document: &Document, revision: u64) -> Result<Model, String> {
    Compiler::default()
        .compile_with_backend(document, revision, GeometryBackend::Rust, None)
        .map_err(|error| error.to_string())
}

fn plate() -> (Session, BodyInput) {
    let mut session = Session::new(Document::new("Holed plate").unwrap()).unwrap();
    let stock = PrimitiveRequest::new(
        "Box",
        PrimitiveParameters::Box {
            size: [length(40.), length(30.), length(10.)],
            frame: PrimitiveFrame::default(),
        },
    );
    let prepared = model::prepare_primitive(&session, session.revision(), actor(), &stock).unwrap();
    session.commit(prepared.prepared).unwrap();
    let compiled = compile(session.document(), session.revision()).unwrap();
    let topology = &compiled.snapshot().shapes[&stock.feature].topology;
    let top = topology
        .elements
        .iter()
        .find(|e| {
            e.key.kind == TopologyKind::Face
                && matches!(e.geometry, Some(AnalyticGeometry::Plane { frame })
                    if frame.normal()[2] > 0.9 && (frame.origin_mm[2] - 10.).abs() < 1e-9)
        })
        .unwrap();
    let anchor = top.frames.first().unwrap().origin.clone();
    let created = sketch::prepare_new(
        &session,
        session.revision(),
        actor(),
        "Plate",
        CreationPlane::Face {
            snapshot: topology,
            key: top.key,
            anchor: Some(&anchor),
        },
        PlaneOptions::default(),
    )
    .unwrap();
    let (sketch, frame) = (created.sketch, created.frame);
    session.commit(created.prepared).unwrap();
    let report = compile(session.document(), session.revision())
        .unwrap()
        .snapshot()
        .references
        .clone();
    let mut source = Source::read_for_evaluation(
        session.document(),
        sketch,
        session.revision(),
        Some(&report),
    )
    .unwrap()
    .0;
    let corners = [[5., 5.], [35., 5.], [35., 25.], [5., 25.]]
        .map(|[x, y]| source.add_point(frame.coordinates([x, y, 10.])));
    for i in 0..4 {
        source.add_line(corners[i], corners[(i + 1) % 4]);
    }
    let center = source.add_point(frame.coordinates([20., 15., 10.]));
    source.sketch.curves.push(Curve {
        id: EntityId::new(),
        construction: false,
        kind: CurveKind::Circle {
            center,
            radius_mm: R,
        },
    });
    session
        .apply(Request {
            expected_revision: session.revision(),
            actor: actor(),
            label: "Plate with a round hole".into(),
            edits: source.replace(session.document(), sketch).unwrap(),
        })
        .unwrap();
    let report = compile(session.document(), session.revision())
        .unwrap()
        .snapshot()
        .references
        .clone();
    let queries = NativeRegionQueries::analytic(Default::default()).unwrap();
    let semantic = multicad_solver::evaluate_document_sketch(
        session.document(),
        session.revision(),
        sketch,
        Some(&report),
    )
    .unwrap();
    let inside = semantic.frame.coordinates([7., 7., 10.]);
    let region = semantic
        .regions_with_queries(&queries)
        .unwrap()
        .regions
        .into_iter()
        .find(|r| r.contains_with_queries(inside, &queries).unwrap())
        .expect("the plate region around the hole");
    let request = ExtrudeRequest::new(
        sketch,
        vec![region.intent()],
        ExtrudeParameters {
            extent: Extent::OneSided {
                end: Termination::Distance {
                    distance: length(H),
                },
            },
            ..Default::default()
        },
    );
    let output = BodyInput {
        body: request.outputs[0].body,
        producer: request.outputs[0].feature,
    };
    let prepared = model::prepare_extrude(&session, session.revision(), actor(), &request).unwrap();
    session.commit(prepared.prepared).unwrap();
    (session, output)
}

/// The four straight top edges of the plate and the top rim of its hole.
fn top_edges(session: &Session, body: &BodyInput) -> (Vec<GeometryIntent>, GeometryIntent) {
    let compiled = compile(session.document(), session.revision()).unwrap();
    let topology = &compiled.snapshot().shapes[&body.producer].topology;
    let capture = |e: &multicad_core::references::TopologyElement| {
        GeometryIntent::capture(topology, e.key).unwrap()
    };
    let edges = topology
        .elements
        .iter()
        .filter(|e| e.key.kind == TopologyKind::Edge);
    let lines: Vec<_> = edges
        .clone()
        .filter(|e| {
            matches!(e.geometry, Some(AnalyticGeometry::Line { a_mm, b_mm })
                if (a_mm[2] - TOP).abs() < 1e-9 && (b_mm[2] - TOP).abs() < 1e-9)
        })
        .map(capture)
        .collect();
    assert_eq!(lines.len(), 4, "four straight top edges");
    let rims: Vec<_> = edges
        .filter(|e| {
            matches!(e.geometry, Some(AnalyticGeometry::CircularArc { frame, radius_mm, .. })
                if (frame.origin_mm[2] - TOP).abs() < 1e-9 && (radius_mm - R).abs() < 1e-9)
        })
        .map(capture)
        .collect();
    let [rim] = &rims[..] else {
        panic!("one hole rim on the top, found {}", rims.len());
    };
    (lines, rim.clone())
}

fn request(
    body: BodyInput,
    profile: EdgeTreatmentProfile,
    size: f64,
    edges: Vec<GeometryIntent>,
) -> EdgeTreatmentRequest {
    EdgeTreatmentRequest::new(
        body,
        EdgeTreatmentParameters {
            profile,
            size: length(size),
        },
        edges,
    )
}

/// Closed-form volumes. A horizontal section of the plate at inset `delta`
/// from its treated top edges is a `(W - 2 delta) x (D - 2 delta)` rectangle;
/// its area integrated over the blend height is a polynomial in the blend
/// angle (fillet) or the inset (chamfer). The treated hole rim removes a
/// ring whose volume follows from Pappus: section area times the path of
/// its centroid about the hole axis.
fn expected(profile: EdgeTreatmentProfile, s: f64, outer: bool, rim: bool) -> f64 {
    let fillet = profile == EdgeTreatmentProfile::Fillet;
    let band = if !outer {
        W * D * s
    } else if fillet {
        W * D * s - 2. * (W + D) * s * s * (1. - PI / 4.) + 4. * s.powi(3) * (5. / 3. - PI / 2.)
    } else {
        W * D * s - (W + D) * s * s + 4. * s.powi(3) / 3.
    };
    let (area, centroid) = if fillet {
        (
            s * s * (1. - PI / 4.),
            s * (10. - 3. * PI) / (12. - 3. * PI),
        )
    } else {
        (s * s / 2., s / 3.)
    };
    let ring = if rim {
        area * 2. * PI * (R + centroid)
    } else {
        0.
    };
    W * D * (H - s) + band - PI * R * R * H - ring
}

fn near(a: f64, b: f64) {
    assert!((a - b).abs() <= 1e-7 * b.abs(), "{a} != {b}");
}

#[test]
fn plate_with_round_hole_top_edges_and_rim_through_model_commands() {
    let (session, body) = plate();
    let revision = session.revision();
    let base = compile(session.document(), session.revision())
        .unwrap()
        .snapshot()
        .shapes[&body.producer]
        .volume_mm3;
    near(base, W * D * H - PI * R * R * H);
    let temporary = tempfile::tempdir().unwrap();
    for profile in [EdgeTreatmentProfile::Fillet, EdgeTreatmentProfile::Chamfer] {
        for (outer, rim) in [(true, false), (false, true), (true, true)] {
            let (lines, hole) = top_edges(&session, &body);
            let mut edges = if outer { lines } else { vec![] };
            if rim {
                edges.push(hole);
            }
            let request = request(body.clone(), profile, 1.5, edges);
            let prepared =
                model::prepare_edge_treatment(&session, session.revision(), actor(), &request)
                    .unwrap();
            let compiled = compile(prepared.prepared.document(), session.revision() + 1)
                .unwrap_or_else(|error| panic!("{profile:?} {outer} {rim}: {error}"));
            let volume = expected(profile, 1.5, outer, rim);
            near(
                compiled.snapshot().shapes[&request.feature].volume_mm3,
                volume,
            );
            let solid = compiled.solid(request.feature).unwrap();
            assert_eq!(solid.solid_count().unwrap(), 1);
            let receipt = solid
                .manufacturing_mesh_with_receipt(Default::default())
                .unwrap();
            assert_eq!(receipt.edge_pairs as usize * 2, receipt.mesh.indices.len());
            let path = temporary
                .path()
                .join(format!("{profile:?}-{outer}-{rim}.step"));
            solid.write_step(&path).unwrap();
            let step = std::fs::read_to_string(&path).unwrap();
            if rim {
                let surface = if profile == EdgeTreatmentProfile::Fillet {
                    "TOROIDAL_SURFACE"
                } else {
                    "CONICAL_SURFACE"
                };
                assert_eq!(step.matches(surface).count(), 1);
            }
            let readback = multicad_kernel::Solid::import_rust_step(
                &step,
                request.feature,
                Default::default(),
            )
            .unwrap();
            assert_eq!(readback.solid_count().unwrap(), 1);
            near(readback.volume_mm3().unwrap(), volume);
            // Preparing and compiling the candidate leaves the session untouched.
            assert_eq!(session.revision(), revision);
        }
    }
}

#[test]
fn rim_treatment_reaching_the_plate_sides_refuses_and_keeps_the_request() {
    let (session, body) = plate();
    let (_, hole) = top_edges(&session, &body);
    // The hole is 4 mm from the long sides of the plate.
    let request = request(body, EdgeTreatmentProfile::Fillet, 4.5, vec![hole.clone()]);
    let prepared =
        model::prepare_edge_treatment(&session, session.revision(), actor(), &request).unwrap();
    let error = compile(prepared.prepared.document(), session.revision() + 1)
        .err()
        .expect("a 4.5 mm rim fillet reaches the plate sides");
    assert!(error.contains("round hole too close"), "{error}");
    assert!(!error.contains("full circle"), "{error}");
    assert_eq!(request.edges, vec![hole], "the edge selection is kept");
}

/// The four vertical edges of the plate.
fn vertical_edges(session: &Session, body: &BodyInput) -> Vec<GeometryIntent> {
    let compiled = compile(session.document(), session.revision()).unwrap();
    let topology = &compiled.snapshot().shapes[&body.producer].topology;
    let edges: Vec<_> = topology
        .elements
        .iter()
        .filter(|e| {
            e.key.kind == TopologyKind::Edge
                && matches!(e.geometry, Some(AnalyticGeometry::Line { a_mm, b_mm })
                    if (a_mm[2] - b_mm[2]).abs() > 1.)
        })
        .map(|e| GeometryIntent::capture(topology, e.key).unwrap())
        .collect();
    assert_eq!(edges.len(), 4, "four vertical plate edges");
    edges
}

#[test]
fn plate_with_round_hole_vertical_edges_through_model_commands() {
    let (session, body) = plate();
    let hole = PI * R * R * H;
    for (profile, size, corner) in [
        (EdgeTreatmentProfile::Fillet, 3., 9. * (1. - PI / 4.)),
        (EdgeTreatmentProfile::Chamfer, 2., 2.),
    ] {
        let request = request(body.clone(), profile, size, vertical_edges(&session, &body));
        let prepared =
            model::prepare_edge_treatment(&session, session.revision(), actor(), &request).unwrap();
        let compiled = compile(prepared.prepared.document(), session.revision() + 1)
            .unwrap_or_else(|error| panic!("{profile:?}: {error}"));
        let volume = (W * D - 4. * corner) * H - hole;
        near(
            compiled.snapshot().shapes[&request.feature].volume_mm3,
            volume,
        );
        let solid = compiled.solid(request.feature).unwrap();
        assert_eq!(solid.solid_count().unwrap(), 1);
        solid
            .manufacturing_mesh_with_receipt(Default::default())
            .unwrap();
        assert!(solid.supports_step_export());
    }
    // Rounded vertical edges together with filleted top edges and rim.
    let (lines, rim) = top_edges(&session, &body);
    let mut edges = vertical_edges(&session, &body);
    edges.extend(lines);
    edges.push(rim);
    let request = request(body, EdgeTreatmentProfile::Fillet, 1.5, edges);
    let prepared =
        model::prepare_edge_treatment(&session, session.revision(), actor(), &request).unwrap();
    let compiled = compile(prepared.prepared.document(), session.revision() + 1).unwrap();
    let solid = compiled.solid(request.feature).unwrap();
    assert_eq!(solid.solid_count().unwrap(), 1);
    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().join("rounded.step");
    solid.write_step(&path).unwrap();
    let step = std::fs::read_to_string(&path).unwrap();
    assert_eq!(step.matches("SPHERICAL_SURFACE").count(), 4);
    assert_eq!(step.matches("TOROIDAL_SURFACE").count(), 1);
    let readback =
        multicad_kernel::Solid::import_rust_step(&step, request.feature, Default::default())
            .unwrap();
    near(
        readback.volume_mm3().unwrap(),
        compiled.snapshot().shapes[&request.feature].volume_mm3,
    );
}
