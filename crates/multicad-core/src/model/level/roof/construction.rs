//! Assemble ordinary editable Roof features in one transaction. Each slope
//! and finish is a real solid with its own Part material, including in section.
use super::*;
use crate::{model::angle, parameters::BoundExpression};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RoofShape {
    #[default]
    Single,
    Gable,
    Hip,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RoofConstruction {
    pub shape: RoofShape,
    pub base_material: Option<EntityId>,
    /// Vertical thickness, project material.
    pub covering: Option<(Dimension, EntityId)>,
}

enum LengthOp {
    Add,
    Subtract,
    Midpoint,
    HalfSpan,
}
use LengthOp::*;

/// Combine lengths without turning a reference into a snapshot of its value.
fn combine(
    a: &Dimension,
    b: &Dimension,
    op: LengthOp,
    params: &EvaluatedParameters,
) -> Result<Dimension, CommandError> {
    let mm = |d: &Dimension| number(d, Unit::Millimeter, params);
    let (operator, divisor) = match op {
        Add => ('+', 1.),
        Subtract => ('-', 1.),
        Midpoint => ('+', 2.),
        HalfSpan => ('-', 2.),
    };
    let factor = if operator == '-' { -1. } else { 1. };
    if a.expression().is_none() && b.expression().is_none() {
        return Ok(length((mm(a)? + factor * mm(b)?) / divisor));
    }
    let term = |d: &Dimension| -> Result<String, CommandError> {
        Ok(match d.expression() {
            Some(e) if e.unit == "mm" => format!("({})", e.text.trim().trim_start_matches('=')),
            Some(_) => return Err(error("Use mm for roof construction formulas")),
            None => format!("({} mm)", mm(d)?),
        })
    };
    let mut bindings = vec![];
    for e in [a, b].into_iter().filter_map(Dimension::expression) {
        for binding in &e.bindings {
            if !bindings.contains(binding) {
                bindings.push(binding.clone());
            }
        }
    }
    let expression = BoundExpression {
        text: format!("=({} {operator} {}) / {divisor}", term(a)?, term(b)?),
        unit: "mm".into(),
        bindings,
    };
    expression.validate().map_err(|e| error(e.to_string()))?;
    Ok(Dimension::Expression { expression })
}

fn slopes(
    roof: &RoofDefinition,
    shape: RoofShape,
    session: &Session,
) -> Result<Vec<(&'static str, RoofDefinition)>, CommandError> {
    let params = session.parameters();
    let resolved = roof.resolve(session.document(), params)?;
    if shape == RoofShape::Single {
        return Ok(vec![("", roof.clone())]);
    }
    if resolved.pitch_rad == 0. {
        return Err(error("Choose a positive pitch for a gable or hip roof"));
    }
    let rectangle = || error("Draw a rectangle parallel to X and Y for a gable or hip roof");
    let points = &resolved.outline;
    if points.len() != 4 {
        return Err(rectangle());
    }
    let mut lo = points[0];
    let mut hi = points[0];
    for p in points {
        for axis in 0..2 {
            lo[axis] = lo[axis].min(p[axis]);
            hi[axis] = hi[axis].max(p[axis]);
        }
    }
    let [x, y] = lo;
    let [u, v] = hi;
    let corner = |point| {
        let i = points
            .iter()
            .position(|&p| p == point)
            .ok_or_else(rectangle)?;
        Ok::<_, CommandError>(roof.outline[i].clone())
    };
    let corners = [
        corner([x, y])?,
        corner([u, y])?,
        corner([u, v])?,
        corner([x, v])?,
    ];
    let long = usize::from(v - y > u - x);
    let short = 1 - long;
    let min = &corners[0];
    let max = &corners[2];
    let center = combine(&min[short], &max[short], Midpoint, params)?;
    let inset = combine(&max[short], &min[short], HalfSpan, params)?;
    let mut start = min.clone();
    let mut end = max.clone();
    start[short] = center.clone();
    end[short] = center;
    let pyramid = shape == RoofShape::Hip && (u - x - (v - y)).abs() < 1e-6;
    if shape == RoofShape::Hip {
        start[long] = combine(&min[long], &inset, Add, params)?;
        end[long] = if pyramid {
            start[long].clone()
        } else {
            combine(&max[long], &inset, Subtract, params)?
        };
    }
    let ridge = if long == 0 {
        [&start, &end, &end, &start]
    } else {
        [&start, &start, &end, &end]
    };
    let mut slopes = Vec::new();
    for (i, (side, direction)) in [
        ("South", 90.),
        ("East", 180.),
        ("North", -90.),
        ("West", 0.),
    ]
    .into_iter()
    .enumerate()
    {
        let j = (i + 1) % 4;
        if shape == RoofShape::Gable && i % 2 != long {
            continue;
        }
        let mut outline = vec![corners[i].clone(), corners[j].clone(), ridge[j].clone()];
        if i % 2 == long && !pyramid {
            outline.push(ridge[i].clone());
        }
        slopes.push((
            side,
            RoofDefinition {
                outline,
                direction: angle(direction),
                ..roof.clone()
            },
        ));
    }
    Ok(slopes)
}

pub fn prepare_roof_construction(
    session: &Session,
    expected_revision: u64,
    actor: Actor,
    existing: Option<EntityId>,
    name: &str,
    roof: &RoofDefinition,
    construction: &RoofConstruction,
) -> Result<ModelPrepared, CommandError> {
    revision(session, expected_revision)?;
    let doc = session.document();
    let base = construction.base_material;
    check_material(doc, base)?;
    if let Some(feature) = existing {
        if construction.shape != RoofShape::Single || construction.covering.is_some() {
            return Err(error("Edit each existing roof part separately"));
        }
        if read_roof(doc, feature)?.output != roof.output {
            return Err(error("A roof edit keeps the original Part"));
        }
        roof.resolve(doc, session.parameters())?;
        let body = roof.output.body;
        return edit(
            session,
            expected_revision,
            actor,
            "Edit roof",
            feature,
            definition(ROOF_TYPE, roof)?,
            roof.inputs()?,
            body,
            material_edits(doc, body, base)?,
        );
    }
    if name.trim().is_empty() {
        return Err(error("Give the roof a name"));
    }
    let mut parts = vec![];
    let mut add = |name: String, mut slope: RoofDefinition, material| -> Result<(), CommandError> {
        if !parts.is_empty() {
            slope.output.body = EntityId::new();
        }
        slope.resolve(doc, session.parameters())?;
        parts.push(ArchitectureRequest {
            feature: EntityId::new(),
            body: slope.output.body,
            name,
            definition: definition(ROOF_TYPE, &slope)?,
            inputs: slope.inputs()?,
            material,
        });
        Ok(())
    };
    for (side, slope) in slopes(roof, construction.shape, session)? {
        let prefix = if side.is_empty() {
            name.to_owned()
        } else {
            format!("{name} · {side}")
        };
        if let Some((thickness, material)) = &construction.covering {
            check_material(doc, Some(*material))?;
            let offset = combine(&slope.offset, &slope.thickness, Add, session.parameters())?;
            add(format!("{prefix} · Base"), slope.clone(), base)?;
            add(
                format!("{prefix} · Covering"),
                RoofDefinition {
                    offset,
                    thickness: thickness.clone(),
                    ..slope
                },
                Some(*material),
            )?;
        } else {
            add(prefix, slope, base)?;
        }
    }
    create_parts(
        session,
        expected_revision,
        actor,
        "Create roof",
        parts,
        vec![],
    )
}
