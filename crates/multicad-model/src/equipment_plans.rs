//! Generic equipment symbols retain their physical footprint and an explicit
//! fixed-paper mark. Elevations and sections use physical geometry.
use crate::{
    Model, ModelError,
    compiler::error,
    drawings::DrawingBody,
    plant_plans::{PlantPlan, project_sketch, project_world},
};
use multicad_core::{
    document::{Document, EntityData, EntityId},
    drawings::*,
    equipment,
    model::RigidPose,
    sketch, symbols,
};
use std::collections::{BTreeMap, BTreeSet};

/// The authored cab symbol belongs to the starting level. At other heights
/// draw only the actual wall, door, ladder or machinery sections at the cut.
fn vertical_plan(
    view: &DrawingView,
    instance: EntityId,
    pose: RigidPose,
    z: Option<f64>,
    blocks: &equipment::VerticalBlocks,
) -> Vec<DrawingVector> {
    let mut vectors = vec![];
    let mut seen = BTreeSet::new();
    for (_, [x0, y0, z0], [x1, y1, z1]) in blocks {
        if z.is_some_and(|z| z < *z0 || z >= *z1) {
            continue;
        }
        let corners = [[*x0, *y0], [*x1, *y0], [*x1, *y1], [*x0, *y1]];
        for i in 0..4 {
            let [from, to] = [corners[i], corners[(i + 1) % 4]];
            let mut key = [from.map(f64::to_bits), to.map(f64::to_bits)];
            key.sort_unstable();
            if !seen.insert(key) {
                continue;
            }
            let [a, b] = [from, to]
                .map(|[x, y]| project_world(view, pose.point([x, y, z.unwrap_or_default()])));
            vectors.push(DrawingVector {
                color_rgb: None,
                source: instance,
                material_part: instance,
                role: VectorRole::Visible,
                curve: VectorCurve::Line { a, b },
                preview_mm: vec![a, b],
                line_width_mm: 0.18,
            });
        }
    }
    vectors
}

pub(crate) fn plans(
    document: &Document,
    model: &Model,
    revision: u64,
    view: &DrawingView,
    bodies: &[DrawingBody<'_>],
) -> Result<BTreeMap<EntityId, PlantPlan>, ModelError> {
    if view.kind != ViewKind::Projection
        || view.frame.normal()[2] < 1. - 1e-8
        || !matches!(view.source, ViewSource::Model { .. })
    {
        return Ok(BTreeMap::new());
    }
    let selected: BTreeSet<_> = bodies.iter().map(|b| b.identity).collect();
    let definitions = symbols::definitions(document)
        .map_err(|e| error(None, e))?
        .into_iter()
        .map(|(id, definition)| {
            equipment::template_for(&definition.template, definition.root)
                .map(|template| (id, template))
        })
        .collect::<Result<BTreeMap<_, _>, _>>()
        .map_err(|e| error(None, e))?;
    let mut settings = BTreeMap::new();
    for entity in document.entities() {
        if let EntityData::Extension { definition, .. } = &entity.data
            && definition.type_id == equipment::INSTANCE_TYPE
        {
            let value = equipment::InstanceSettings::from_definition(definition)
                .map_err(|e| error(Some(entity.id), e))?;
            settings.insert(value.symbol_instance, value);
        }
    }
    let parameters = multicad_core::parameters::evaluate(document).map_err(|e| error(None, e))?;
    let vertical =
        equipment::vertical_instances(document, &parameters).map_err(|e| error(None, e))?;
    let mut output = BTreeMap::new();
    for entity in document.entities() {
        let EntityData::Extension { definition, .. } = &entity.data else {
            continue;
        };
        if definition.type_id != symbols::INSTANCE_TYPE {
            continue;
        }
        let symbol =
            symbols::read_instance(document, entity.id).map_err(|e| error(Some(entity.id), e))?;
        if !selected.contains(&symbol.instance) {
            continue;
        }
        let Some(Some(template)) = definitions.get(&symbol.definition) else {
            continue;
        };
        if view
            .equipment_categories
            .as_ref()
            .is_some_and(|categories| !categories.contains(&template.kind.preset().category))
        {
            output.insert(
                symbol.instance,
                PlantPlan {
                    vectors: vec![],
                    labels: vec![],
                },
            );
            continue;
        }
        let pose = model
            .snapshot()
            .occurrences
            .get(&symbol.instance)
            .ok_or_else(|| {
                error(
                    Some(symbol.instance),
                    "Equipment has no current occurrence pose",
                )
            })?
            .pose;
        let footprint = multicad_solver::evaluate_document_sketch_with_parameters(
            document,
            revision,
            symbol.ids[&template.footprint],
            Some(&model.snapshot().references),
            &parameters,
        )
        .map_err(|e| error(Some(symbol.instance), e))?;
        if sketch::dot(pose.vector(footprint.frame.n), view.frame.normal()) < 1. - 1e-8 {
            continue;
        }
        let authored = || project_sketch(view, symbol.instance, pose, &footprint, 1.);
        let plane_height = || {
            pose.inverse()
                .map(|inverse| inverse.point(view.frame.origin_mm)[2])
                .map_err(|e| error(Some(symbol.instance), e))
        };
        let vectors = if template.kind == equipment::Kind::ServiceShaft
            && settings.contains_key(&entity.id)
        {
            let item = equipment::resolve(document, &parameters, entity.id)
                .map_err(|e| error(Some(symbol.instance), e))?
                .ok_or_else(|| error(Some(symbol.instance), "Missing service shaft"))?;
            let z = plane_height()?;
            let plan = item
                .shaft_plan(document, &parameters, z)
                .map_err(|e| error(Some(symbol.instance), e))?;
            vertical_plan(view, symbol.instance, pose, None, &plan)
        } else if let Some(blocks) = vertical.get(&symbol.instance) {
            let height = parameters
                .value(
                    symbol.ids[&template.height_parameter],
                    multicad_core::parameters::Unit::Millimeter,
                )
                .map_err(|e| error(Some(symbol.instance), e))?;
            let z = plane_height()?;
            if (0. ..=height).contains(&z) {
                authored()?
            } else {
                vertical_plan(view, symbol.instance, pose, Some(z), blocks)
            }
        } else {
            authored()?
        };
        let mut plan = PlantPlan {
            vectors,
            labels: vec![],
        };
        if plan.vectors.is_empty()
            && (vertical.contains_key(&symbol.instance)
                || template.kind == equipment::Kind::ServiceShaft)
        {
            output.insert(symbol.instance, plan);
            continue;
        }
        let mut label_origin = pose.point(footprint.frame.point([0., 0.]));
        if let (Some(mark), Some(paper_mm)) = (template.mark, template.mark_paper_mm) {
            let mark = multicad_solver::evaluate_document_sketch_with_parameters(
                document,
                revision,
                symbol.ids[&mark],
                Some(&model.snapshot().references),
                &parameters,
            )
            .map_err(|e| error(Some(symbol.instance), e))?;
            let scale = paper_mm * view.scale.denominator as f64 / view.scale.numerator as f64;
            let mut mark_pose = pose;
            if matches!(
                template.mount,
                equipment::MountClass::WallCenter | equipment::MountClass::WallBottom
            ) {
                let depth = parameters
                    .value(
                        symbol.ids[&template.depth_parameter],
                        multicad_core::parameters::Unit::Millimeter,
                    )
                    .map_err(|e| error(Some(symbol.instance), e))?;
                let model_per_paper = view.scale.denominator as f64 / view.scale.numerator as f64;
                mark_pose.translation_mm =
                    pose.point([0., -depth - (paper_mm / 2. + 0.5) * model_per_paper, 0.]);
                let a = project_world(view, label_origin);
                let b = project_world(view, mark_pose.translation_mm);
                plan.vectors.push(DrawingVector {
                    color_rgb: None,
                    source: symbol.instance,
                    material_part: symbol.instance,
                    role: VectorRole::Visible,
                    curve: VectorCurve::Line { a, b },
                    preview_mm: vec![a, b],
                    line_width_mm: 0.18,
                });
                label_origin = mark_pose.translation_mm;
            }
            plan.vectors.extend(project_sketch(
                view,
                symbol.instance,
                mark_pose,
                &mark,
                scale,
            )?);
        }
        if let Some(text) = settings.get(&entity.id).and_then(|s| s.label.clone()) {
            let world = label_origin;
            let delta = std::array::from_fn(|i| world[i] - view.frame.origin_mm[i]);
            let scale = view.scale.numerator as f64 / view.scale.denominator as f64;
            let right = plan
                .vectors
                .iter()
                .flat_map(|v| &v.preview_mm)
                .map(|p| p[0])
                .fold(sketch::dot(delta, view.frame.u), f64::max);
            plan.labels.push(SourceLabel {
                source: symbol.instance,
                at_mm: [right + 2. / scale, sketch::dot(delta, view.frame.v)],
                text,
            });
        }
        output.insert(symbol.instance, plan);
    }
    Ok(output)
}
