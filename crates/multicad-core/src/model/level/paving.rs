//! A paved strip follows a centreline. Elevations refer to its finished surface.
use super::*;
use crate::model::{self, GroundDefinition};

pub const PAVING_TYPE: &str = "architecture.paving";
pub const PAVING_CAPABILITY: &str = "architecture.paving.1";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PavingKind {
    Walkway,
    Driveway,
    Ramp,
}
impl PavingKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Walkway => "Walkway",
            Self::Driveway => "Driveway",
            Self::Ramp => "Ramp",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum PathGrade {
    Ground { site: EntityId },
    Graded { start: Dimension, end: Dimension },
    Ramp { ends: Box<[RampDatum; 2]> },
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum RampDatum {
    Elevation { value: Dimension },
    Level { id: EntityId },
    Landing { id: EntityId },
    Ground { id: EntityId },
    Paving { id: EntityId, end: bool },
}
impl RampDatum {
    fn resolve(
        &self,
        doc: &Document,
        params: &EvaluatedParameters,
        point: &mut [f64; 2],
    ) -> Result<f64, DocumentError> {
        match self {
            Self::Elevation { value } => number(value, Unit::Millimeter, params),
            Self::Level { id } => Ok(resolve_level(doc, params, *id)?.elevation_mm),
            Self::Ground { id } => Ok(model::ground(doc)?
                .filter(|(site, _)| site == id)
                .ok_or_else(|| invalid("Select a valid site ground"))?
                .1
                .height_at(*point)),
            Self::Landing { id } => {
                let landing = read_slab(doc, *id)?;
                if landing.kind == SlabKind::Pedestal {
                    resolve_pedestal_top(doc, params, &landing)
                } else {
                    Ok(resolve_slab(doc, params, &landing)?.top_mm)
                }
            }
            Self::Paving { id, end } => {
                let path = read_paving(doc, *id)?;
                if path.kind == PavingKind::Ramp {
                    return Err(invalid("Connect to a driveway or walkway endpoint"));
                }
                let surface = path.resolve(doc, params)?;
                let i = if *end { surface.route.len() - 1 } else { 0 };
                *point = surface.route[i];
                Ok(surface.elevations[i])
            }
        }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PavingDefinition {
    pub output: BodyOutput,
    pub kind: PavingKind,
    pub route: Vec<[Dimension; 2]>,
    pub width: Dimension,
    pub grade: PathGrade,
}
#[derive(Clone, Debug)]
pub struct ResolvedPaving {
    pub route: Vec<[f64; 2]>,
    pub outline: Vec<[f64; 2]>,
    pub elevations: Vec<f64>,
    pub run_mm: f64,
    pub ground: Option<GroundDefinition>,
}

impl ResolvedPaving {
    pub fn grade_percent(&self) -> f64 {
        100. * (self.elevations[self.elevations.len() - 1] - self.elevations[0]) / self.run_mm
    }
}
impl PavingDefinition {
    fn inputs(&self) -> Result<Vec<Link>, DocumentError> {
        if !(2..=model::MAX_WALL_POINTS).contains(&self.route.len()) {
            return Err(invalid("Draw an open route with at least two points"));
        }
        if (self.kind == PavingKind::Ramp) != matches!(self.grade, PathGrade::Ramp { .. })
            || (self.kind == PavingKind::Ramp && self.route.len() != 2)
        {
            return Err(invalid("A ramp needs a start and an end point"));
        }
        let mut dims = vec![&self.width];
        dims.extend(self.route.iter().flatten());
        let mut links = vec![];
        match &self.grade {
            PathGrade::Ground { site } => links.push(Link::new(*site, "site")),
            PathGrade::Graded { start, end } => dims.extend([start, end]),
            PathGrade::Ramp { ends } => {
                for (i, datum) in ends.iter().enumerate() {
                    match datum {
                        RampDatum::Elevation { value } => dims.push(value),
                        RampDatum::Level { id }
                        | RampDatum::Landing { id }
                        | RampDatum::Ground { id }
                        | RampDatum::Paving { id, .. } => {
                            links.push(Link::new(*id, format!("ramp_end/{i}")))
                        }
                    }
                }
            }
        }
        check_all(&dims)?;
        links.extend(parameter_links(dims));
        Ok(links)
    }
    pub fn resolve(
        &self,
        doc: &Document,
        params: &EvaluatedParameters,
    ) -> Result<ResolvedPaving, DocumentError> {
        self.inputs()?;
        let mm = |d| number(d, Unit::Millimeter, params);
        let width = mm(&self.width)?;
        if width <= 1e-3 {
            return Err(invalid("Path width must be positive"));
        }
        let mut route = self
            .route
            .iter()
            .map(|[x, y]| Ok([mm(x)?, mm(y)?]))
            .collect::<Result<Vec<_>, DocumentError>>()?;
        let mut ramp = vec![];
        if let PathGrade::Ramp { ends } = &self.grade {
            for (point, datum) in route.iter_mut().zip(ends.iter()) {
                ramp.push(datum.resolve(doc, params, point)?);
            }
            if (ramp[0] - ramp[1]).abs() < 1e-6 {
                return Err(invalid(
                    "Set different start and end elevations for the ramp",
                ));
            }
        }
        // Reuse the wall planner's exact, shared miter stations and loop checks.
        let path = model::ResolvedWall {
            points: route,
            thickness_mm: width,
            height_mm: 1.,
            tilt_deg: 0.,
            base_z_mm: 0.,
            closed: false,
            justification: model::Justification::Center,
            junctions: vec![],
            openings: vec![],
            cutouts: vec![],
            layers: None,
        };
        let plan = path.plan().map_err(|_| {
            invalid(
                "The route doubles back or crosses itself. Reduce the width or move the corners.",
            )
        })?;
        let run_mm = plan.segments.iter().map(|s| s.length_mm).sum::<f64>();
        let (ground, elevations) = match &self.grade {
            PathGrade::Ground { site } => {
                let (_, g) = model::ground(doc)?
                    .filter(|(id, _)| id == site)
                    .ok_or_else(|| invalid("Define Ground before following the site grade"))?;
                let z = path.points.iter().map(|&p| g.height_at(p)).collect();
                (Some(g), z)
            }
            PathGrade::Ramp { .. } => (None, ramp),
            PathGrade::Graded { start, end } => {
                let (a, b) = (mm(start)?, mm(end)?);
                let mut distance = 0.;
                let mut z = vec![a];
                for s in &plan.segments {
                    distance += s.length_mm;
                    z.push(a + (b - a) * distance / run_mm);
                }
                (None, z)
            }
        };
        Ok(ResolvedPaving {
            route: path.points,
            outline: plan.outer.points,
            elevations,
            ground,
            run_mm,
        })
    }
}

pub fn paved_paths(doc: &Document) -> impl Iterator<Item = &Entity> {
    features_of(doc, PAVING_TYPE)
}
pub fn read_paving(doc: &Document, id: EntityId) -> Result<PavingDefinition, DocumentError> {
    let (p, links): (PavingDefinition, _) = feature(doc, id, PAVING_TYPE)?;
    check_links(&links, &p.inputs()?)?;
    check_output(doc, id, p.output.body)?;
    Ok(p)
}

pub fn prepare_paving(
    session: &Session,
    expected_revision: u64,
    actor: Actor,
    existing: Option<EntityId>,
    name: &str,
    path: &PavingDefinition,
    material: Option<EntityId>,
) -> Result<ModelPrepared, CommandError> {
    let doc = session.document();
    path.resolve(doc, session.parameters())?;
    let body = path.output.body;
    let inputs = path.inputs()?;
    let definition = definition(PAVING_TYPE, path)?;
    let ramp = path.kind == PavingKind::Ramp;
    if let Some(feature) = existing {
        let old = read_paving(doc, feature)?;
        if old.output != path.output || (old.kind == PavingKind::Ramp) != ramp {
            return Err(error("A path edit keeps its original Part"));
        }
        edit(
            session,
            expected_revision,
            actor,
            if ramp { "Edit ramp" } else { "Edit paving" },
            feature,
            definition,
            inputs,
            body,
            material_edits(doc, body, material)?,
        )
    } else {
        check_material(doc, material)?;
        create(
            session,
            expected_revision,
            actor,
            if ramp { "Create ramp" } else { "Create paving" },
            ArchitectureRequest {
                feature: EntityId::new(),
                body,
                name: name.into(),
                definition,
                inputs,
                material,
            },
            vec![],
        )
    }
}
