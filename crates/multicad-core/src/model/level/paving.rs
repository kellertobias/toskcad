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
}
impl PavingKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Walkway => "Walkway",
            Self::Driveway => "Driveway",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum PathGrade {
    Ground { site: EntityId },
    Graded { start: Dimension, end: Dimension },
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

impl PavingDefinition {
    fn inputs(&self) -> Result<Vec<Link>, DocumentError> {
        if !(2..=model::MAX_WALL_POINTS).contains(&self.route.len()) {
            return Err(invalid("Draw an open route with at least two points"));
        }
        let mut dims = vec![&self.width];
        dims.extend(self.route.iter().flatten());
        let mut links = vec![];
        match &self.grade {
            PathGrade::Ground { site } => links.push(Link::new(*site, "site")),
            PathGrade::Graded { start, end } => dims.extend([start, end]),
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
        let route = self
            .route
            .iter()
            .map(|[x, y]| Ok([mm(x)?, mm(y)?]))
            .collect::<Result<Vec<_>, DocumentError>>()?;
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
    if let Some(feature) = existing {
        if read_paving(doc, feature)?.output != path.output {
            return Err(error("A path edit keeps its original Part"));
        }
        edit(
            session,
            expected_revision,
            actor,
            "Edit paving",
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
            "Create paving",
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
