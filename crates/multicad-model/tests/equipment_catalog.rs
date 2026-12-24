use multicad_core::{
    commands::{Actor, Channel, Session},
    document::{Document, Placement},
    equipment::{self, Kind, MountClass},
    symbols::{self, SymbolPlaceRequest},
};
use multicad_core::{document::EntityId, drawings::*, references::ReferenceFrame};
use multicad_model::Compiler;
use multicad_model::DrawingProviders;

fn open_front(kind: Kind, [w, d, h]: [f64; 3]) -> Option<f64> {
    let reach = match kind {
        Kind::Dishwasher => h * 0.84,
        Kind::CookerOven => h * 0.62,
        Kind::Refrigerator => w * 0.94,
        Kind::WashingMachine | Kind::Dryer => 2. * w * h / (w + h) * 0.44,
        _ => return None,
    };
    Some(-d / 2. - reach)
}

fn plan_view(instance: EntityId, denominator: u32) -> DrawingView {
    DrawingView {
        id: EntityId::new(),
        name: "Equipment plan".into(),
        source: ViewSource::Model {
            entities: vec![instance],
        },
        frame: ReferenceFrame {
            origin_mm: [0., 0., 1100.],
            u: [1., 0., 0.],
            v: [0., 1., 0.],
        },
        kind: ViewKind::Projection,
        position_mm: [100., 100.],
        scale: Scale {
            numerator: 1,
            denominator,
        },
        hidden_lines: false,
        tangent_edges: false,
        paper_chord_tolerance_mm: 0.01,
        guide: None,
        equipment_categories: None,
    }
}

#[test]
fn every_generic_equipment_family_compiles_to_its_declared_native_envelope() {
    let actor = Actor::local(Channel::Mcp);
    for kind in Kind::ALL {
        let definition = equipment::generic_definition(kind).unwrap();
        let mut session = Session::new(Document::new("Equipment native fixture").unwrap()).unwrap();
        let imported = symbols::prepare_import(&session, 0, actor.clone(), &definition).unwrap();
        let id = imported.definition;
        session.commit(imported.prepared).unwrap();
        let request = SymbolPlaceRequest::new(
            session.document(),
            id,
            "Equipment",
            Default::default(),
            Placement::default(),
        )
        .unwrap();
        session
            .commit(
                symbols::prepare_place(&session, session.revision(), actor.clone(), &request)
                    .unwrap()
                    .prepared,
            )
            .unwrap();
        let model = Compiler {
            omit_display: true,
            ..Default::default()
        }
        .compile(session.document(), session.revision())
        .unwrap_or_else(|e| panic!("{kind:?}: {e}"));
        let bounds = model.snapshot().occurrences[&request.instance].bounds;
        let preset = kind.preset();
        let [w, d, h] = preset.size_mm;
        let z = match preset.mount {
            MountClass::WallCenter => -h / 2.,
            MountClass::CeilingTop | MountClass::CounterTop => -h,
            _ => 0.,
        };
        let y = if matches!(
            preset.mount,
            MountClass::WallCenter | MountClass::WallBottom
        ) {
            -d
        } else {
            -d / 2.
        };
        for (actual, expected) in bounds
            .min
            .into_iter()
            .zip([-w / 2., open_front(kind, [w, d, h]).unwrap_or(y), z])
            .chain(bounds.max.into_iter().zip([w / 2., y + d, z + h]))
        {
            assert!(
                (actual - expected).abs() < 1e-4,
                "{kind:?}: native bound {actual} vs {expected}"
            );
        }
        assert!(!model.snapshot().leaf_occurrences.is_empty(), "{kind:?}");
        for denominator in [50, 100] {
            let view = plan_view(request.instance, denominator);
            let result = model
                .drawing_view(
                    session.document(),
                    session.revision(),
                    &view,
                    &DrawingProviders::default(),
                )
                .unwrap_or_else(|e| panic!("{kind:?}: {e}"));
            let ViewEvaluation::Ready { vectors, .. } = result else {
                panic!("{kind:?}: plan not ready")
            };
            if preset.category == equipment::Category::Lifts {
                // In plan, separate jambs and recessed sliding doors interrupt
                // the perimeter. The combined footprint must still be exact.
                let mut min = [f64::INFINITY; 2];
                let mut max = [f64::NEG_INFINITY; 2];
                for point in vectors.iter().flat_map(|v| &v.preview_mm) {
                    for i in 0..2 {
                        min[i] = min[i].min(point[i]);
                        max[i] = max[i].max(point[i]);
                    }
                }
                for (actual, expected) in
                    min.into_iter()
                        .chain(max)
                        .zip([-w / 2., -d / 2., w / 2., d / 2.])
                {
                    assert!(
                        (actual - expected).abs() < 1e-5,
                        "{kind:?}: lift footprint at 1:{denominator}: {actual} vs {expected}"
                    );
                }
            } else {
                assert!(
                    vectors.iter().any(
                        |v| matches!(v.curve, VectorCurve::Line {a,b} if (a[0]-b[0]).abs() > w - 1e-5)
                    ),
                    "{kind:?}: missing true-size footprint"
                );
            }
            if kind == Kind::PowerOutletTypeF {
                assert!(vectors.iter().any(|v| matches!(v.curve, VectorCurve::Ellipse {major_mm,..} if (major_mm * 2. / denominator as f64 - 3.5).abs() < 1e-7)), "fixed-paper electrical mark");
            }
        }
    }
}

#[test]
fn resized_dishwasher_and_washer_keep_attached_open_geometry_and_distinct_plan_symbols() {
    let actor = || Actor::local(Channel::Ui);
    for kind in [Kind::Dishwasher, Kind::WashingMachine] {
        let definition = equipment::generic_definition(kind).unwrap();
        let template = equipment::template_for(&definition.template, definition.root)
            .unwrap()
            .unwrap();
        assert!(template.mark.is_none());
        let mut session = Session::new(Document::new("Narrow equipment").unwrap()).unwrap();
        let imported = symbols::prepare_import(&session, 0, actor(), &definition).unwrap();
        session.commit(imported.prepared).unwrap();
        let [w, d, h] = [410., 720., 930.];
        let overrides = [
            template.width_parameter,
            template.depth_parameter,
            template.height_parameter,
        ]
        .into_iter()
        .zip([w, d, h])
        .map(|(id, value)| {
            (
                id,
                symbols::SymbolValue {
                    value,
                    unit: "mm".into(),
                },
            )
        })
        .collect();
        let request = SymbolPlaceRequest::new(
            session.document(),
            imported.definition,
            "Narrow appliance",
            overrides,
            Placement::default(),
        )
        .unwrap();
        session
            .commit(
                symbols::prepare_place(&session, session.revision(), actor(), &request)
                    .unwrap()
                    .prepared,
            )
            .unwrap();
        let document = session.document();
        let compiled = Compiler {
            omit_display: true,
            ..Default::default()
        }
        .compile(document, session.revision())
        .unwrap();
        let snapshot = compiled.snapshot();
        let front = open_front(kind, [w, d, h]).unwrap();
        let check = |actual: f64, expected: f64| {
            assert!(
                (actual - expected).abs() < 1e-4,
                "{kind:?}: {actual} vs {expected}"
            );
        };
        let bounds = snapshot.occurrences[&request.instance].bounds;
        for (actual, expected) in bounds
            .min
            .into_iter()
            .zip([-w / 2., front, 0.])
            .chain(bounds.max.into_iter().zip([w / 2., d / 2., h]))
        {
            check(actual, expected);
        }
        let door = snapshot
            .leaf_occurrences
            .values()
            .filter(|leaf| leaf.path.root == request.instance)
            .min_by(|a, b| a.bounds.min[1].total_cmp(&b.bounds.min[1]))
            .unwrap();
        check(door.bounds.min[1], front);
        check(
            door.bounds.max[1],
            if kind == Kind::WashingMachine {
                -d / 2.
            } else {
                -d * 0.48
            },
        );
        assert!(door.bounds.min[0] > -w / 2. && door.bounds.max[0] < w / 2.);
        let ViewEvaluation::Ready { vectors, .. } = compiled
            .drawing_view(
                document,
                session.revision(),
                &plan_view(request.instance, 50),
                &DrawingProviders::default(),
            )
            .unwrap()
        else {
            panic!("expected a current plan")
        };
        let plan_front = vectors
            .iter()
            .filter_map(|vector| match vector.curve {
                VectorCurve::Line { a, b } => Some(a[1].min(b[1])),
                _ => None,
            })
            .min_by(f64::total_cmp)
            .unwrap();
        check(plan_front, front);
        let drum_rings = vectors
            .iter()
            .filter(|vector| matches!(vector.curve, VectorCurve::Ellipse { .. }))
            .count();
        assert_eq!(drum_rings, if kind == Kind::WashingMachine { 2 } else { 0 });
        if kind == Kind::Dishwasher {
            let rack = vectors
                .iter()
                .filter(|vector| {
                    matches!(vector.curve, VectorCurve::Line {a,b}
                if (a[0]-b[0]).abs() < 1e-5 && ((a[1]-b[1]).abs() - h * 0.55).abs() < 1e-5
                    && a[1] < -d / 2. && b[1] < -d / 2.)
                })
                .count();
            assert_eq!(rack, 4);
        }
    }
}
