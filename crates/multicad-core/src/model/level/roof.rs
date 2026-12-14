//! One planar roof with vertical edges and a level-relative low point.
use super::*;

pub const ROOF_TYPE: &str = "architecture.roof";
pub const ROOF_CAPABILITY: &str = "architecture.roof.1";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoofDefinition {
    pub output: BodyOutput,
    pub level: EntityId,
    pub outline: Vec<[Dimension; 2]>,
    pub offset: Dimension,
    pub thickness: Dimension,
    pub pitch: Dimension,
    /// Counterclockwise uphill bearing from +X in the plan.
    pub direction: Dimension,
}

#[derive(Clone, Debug)]
pub struct ResolvedRoof {
    pub outline: Vec<[f64; 2]>,
    pub low_mm: f64,
    pub thickness_mm: f64,
    pub pitch_rad: f64,
    pub direction_rad: f64,
}

impl RoofDefinition {
    fn inputs(&self) -> Result<Vec<Link>, DocumentError> {
        if self.output.body.is_nil()
            || self.level.is_nil()
            || !(3..=MAX_SLAB_POINTS).contains(&self.outline.len())
        {
            return Err(invalid(format!(
                "A roof needs a level, a Part and 3–{MAX_SLAB_POINTS} corners"
            )));
        }
        let mut dims = vec![&self.offset, &self.thickness];
        dims.extend(self.outline.iter().flatten());
        for d in &dims {
            check_dimension(d, Unit::Millimeter)?;
        }
        for d in [&self.pitch, &self.direction] {
            check_dimension(d, Unit::Radian)?;
            dims.push(d);
        }
        let mut links = vec![Link::new(self.level, "level")];
        links.extend(parameter_links(dims));
        Ok(links)
    }

    pub fn resolve(
        &self,
        document: &Document,
        params: &EvaluatedParameters,
    ) -> Result<ResolvedRoof, DocumentError> {
        self.inputs()?;
        let mm = |d| number(d, Unit::Millimeter, params);
        let low_mm = resolve_level(document, params, self.level)?.elevation_mm + mm(&self.offset)?;
        let thickness_mm = mm(&self.thickness)?;
        let pitch_rad = number(&self.pitch, Unit::Radian, params)?;
        let direction_rad = number(&self.direction, Unit::Radian, params)?;
        if thickness_mm <= 1e-3 || !(0.0..std::f64::consts::FRAC_PI_2).contains(&pitch_rad) {
            return Err(invalid(
                "Roof thickness must be positive and pitch must be at least 0° and less than 90°",
            ));
        }
        let outline = self
            .outline
            .iter()
            .map(|[x, y]| Ok([mm(x)?, mm(y)?]))
            .collect::<Result<Vec<_>, DocumentError>>()?;
        validate_slab_outline(&outline).map_err(|_| {
            invalid("The roof needs a closed outline without crossings and with a positive area")
        })?;
        let n = outline.len();
        for (i, &p) in outline.iter().enumerate() {
            if (0..n).any(|j| {
                i != j
                    && i != (j + 1) % n
                    && distance_to_segment(p, outline[j], outline[(j + 1) % n]) <= 1e-3
            }) {
                return Err(invalid(
                    "Roof corners must be distinct and clear of other edges",
                ));
            }
        }
        Ok(ResolvedRoof {
            outline,
            low_mm,
            thickness_mm,
            pitch_rad,
            direction_rad,
        })
    }
}

pub fn read_roof(doc: &Document, id: EntityId) -> Result<RoofDefinition, DocumentError> {
    let (roof, links): (RoofDefinition, _) = feature(doc, id, ROOF_TYPE)?;
    check_links(&links, &roof.inputs()?)?;
    check_output(doc, id, roof.output.body)?;
    read_level(doc, roof.level)?;
    Ok(roof)
}

pub fn prepare_roof(
    session: &Session,
    expected_revision: u64,
    actor: Actor,
    existing: Option<EntityId>,
    name: &str,
    roof: &RoofDefinition,
) -> Result<ModelPrepared, CommandError> {
    roof.resolve(session.document(), session.parameters())?;
    let inputs = roof.inputs()?;
    let body = roof.output.body;
    let definition = definition(ROOF_TYPE, roof)?;
    if let Some(feature) = existing {
        if read_roof(session.document(), feature)?.output != roof.output {
            return Err(error("A roof edit keeps the original Part"));
        }
        edit(
            session,
            expected_revision,
            actor,
            "Edit roof",
            feature,
            definition,
            inputs,
            body,
            vec![],
        )
    } else {
        create(
            session,
            expected_revision,
            actor,
            "Create roof",
            ArchitectureRequest {
                feature: EntityId::new(),
                body,
                name: name.into(),
                definition,
                inputs,
                material: None,
            },
            vec![],
        )
    }
}
