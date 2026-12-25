//! Reuse native drawing cuts/symbols on the owning model thread. No drawing
//! book, second building document, or geometry-kernel handle reaches the UI.
use multicad_core::{
    document::{Document, EntityData, EntityId},
    drawings::{DrawingView, Scale, ViewEvaluation, ViewKind, ViewSource},
    equipment, model,
    references::ReferenceFrame,
};
use multicad_model::{DrawingProviders, Model};
use multicad_ui::viewport::ArchitecturePlan;
use std::sync::Arc;

type PlanResult = Arc<Result<ArchitecturePlan, String>>;

#[derive(Default)]
pub(super) struct Cache(Option<(multicad_model::EvaluationScope, PlanResult)>);

impl Cache {
    pub(super) fn plan(&mut self, document: &Document, model: &Model) -> PlanResult {
        let source = model.snapshot().stamp.source_hash;
        // The plan is derived from the canonical source, independent of
        // publication generation and per-request modeling probes.
        if let Some((scope, cached)) = &self.0
            && *scope == model.snapshot().scope
            && matches!(cached.as_ref(), Ok(plan) if plan.source_hash == source)
        {
            return Arc::clone(cached);
        }
        let plan = Arc::new(build(document, model));
        self.0 = plan
            .is_ok()
            .then(|| (model.snapshot().scope.clone(), Arc::clone(&plan)));
        plan
    }
}

fn build(document: &Document, model: &Model) -> Result<ArchitecturePlan, String> {
    let snapshot = model.snapshot();
    let sources = snapshot
        .bodies
        .keys()
        .filter(|id| match document.get(**id).map(|entity| &entity.data) {
            Some(EntityData::Part { features, .. }) => features.iter().any(|feature| {
                model::read_wall(document, *feature).is_ok()
                    || model::read_stair(document, *feature).is_ok()
                    || model::read_structural(document, *feature).is_ok()
                    || model::read_curtain_wall(document, *feature).is_ok()
            }),
            _ => false,
        })
        .copied()
        .chain(
            // Placed library parts with an authored fixed plan draw that
            // symbol in 2D; their detailed 3D stays the picking geometry.
            multicad_core::symbols::authored_plan_instances(document)
                .map_err(|e| e.to_string())?
                .into_iter()
                .map(|plan| plan.instance)
                .filter(|instance| snapshot.occurrences.contains_key(instance)),
        )
        .chain(snapshot.plant_occurrences.iter().copied())
        .chain(snapshot.occurrences.keys().copied().filter(|instance| {
            matches!(document.get(*instance).map(|entity| &entity.data),
                Some(EntityData::Instance { placement_source: Some(attachment), .. })
                    if equipment::read_attachment(document, *attachment).is_ok())
        }))
        .collect::<std::collections::BTreeSet<_>>();
    if sources.is_empty() {
        return Ok(ArchitecturePlan {
            source_hash: snapshot.stamp.source_hash,
            sources,
            vectors: vec![],
        });
    }
    let view = DrawingView {
        id: EntityId::new(),
        name: "Model Architecture plan".into(),
        source: ViewSource::Model {
            entities: sources.iter().copied().collect(),
        },
        frame: ReferenceFrame {
            origin_mm: [0.; 3],
            u: [1., 0., 0.],
            v: [0., 1., 0.],
        },
        kind: ViewKind::Projection,
        position_mm: [0.; 2],
        scale: Scale {
            numerator: 1,
            denominator: 50,
        },
        hidden_lines: false,
        tangent_edges: false,
        paper_chord_tolerance_mm: 0.01,
        guide: None,
        equipment_categories: None,
    };
    let evaluation = model
        .drawing_view(
            document,
            snapshot.stamp.revision,
            &view,
            &DrawingProviders::default(),
        )
        .map_err(|e| e.to_string())?;
    match evaluation {
        ViewEvaluation::Ready { vectors, .. } => Ok(ArchitecturePlan {
            source_hash: snapshot.stamp.source_hash,
            sources,
            vectors,
        }),
        _ => Err("The native Architecture plan did not produce current geometry".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use multicad_core::{
        commands::{Actor, Channel, Session},
        drawings::VectorCurve,
        equipment::{EquipmentPlaceRequest, HostPlacement, Kind},
    };

    #[test]
    fn architecture_plan_publishes_resize_aware_hosted_appliance_symbols() {
        let mut session =
            Session::new(Document::new("Architecture equipment plan").unwrap()).unwrap();
        let actor = || Actor::local(Channel::Ui);
        let (floor, prepared) = model::prepare_level(
            &session,
            0,
            actor(),
            "Ground",
            &model::LevelDefinition {
                elevation: model::length(0.),
                height: model::length(3000.),
                slab_thickness: model::length(200.),
            },
        )
        .unwrap();
        session.commit(prepared).unwrap();
        let placements = [
            (Kind::WashingMachine, [0., 0.]),
            (Kind::Dishwasher, [1000., 0.]),
        ]
        .map(|(kind, xy)| {
            let request = EquipmentPlaceRequest::new(
                &session,
                equipment::generic_definition(kind).unwrap(),
                kind.preset().name.into(),
                [410., 720., 930.],
                floor,
                HostPlacement::Floor {
                    xy: xy.map(model::length),
                    height: model::length(80.),
                    rotation: model::angle(0.),
                },
            )
            .unwrap();
            let prepared =
                equipment::prepare_place(&session, session.revision(), actor(), &request).unwrap();
            session.commit(prepared).unwrap();
            request.placement.instance
        });
        let model = multicad_model::Compiler::default()
            .compile(session.document(), session.revision())
            .unwrap();
        let plan = build(session.document(), &model).unwrap();
        for (index, id) in placements.into_iter().enumerate() {
            assert!(plan.sources.contains(&id));
            let vectors: Vec<_> = plan
                .vectors
                .iter()
                .filter(|vector| vector.source == id)
                .collect();
            let rings = vectors
                .iter()
                .filter(|vector| matches!(vector.curve, VectorCurve::Ellipse { .. }))
                .count();
            assert_eq!(rings, if index == 0 { 2 } else { 0 });
            assert!(vectors.iter().any(|vector| matches!(vector.curve,
                VectorCurve::Line { a, b } if a[1] < -450. && b[1] < -450.)));
        }
    }
}
