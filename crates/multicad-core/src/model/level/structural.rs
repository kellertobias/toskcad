//! Level-relative building members. Each owns a Part and its own section
//! independently of intersecting walls and their material layers.
use super::*;
use crate::{
    materials::{HatchStyle, LibraryDefinition},
    model::{PrimitiveFrame, PrimitiveParameters},
};

pub const STRUCTURAL_TYPE: &str = "architecture.structural_member";
pub const STRUCTURAL_CAPABILITY: &str = "architecture.structural_member.1";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub enum ColumnTop {
    Height(Dimension),
    Level(EntityId),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub enum StructuralKind {
    Beam { end: [Dimension; 2] },
    Column { top: ColumnTop, hatch: HatchStyle },
}
impl StructuralKind {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Beam { .. } => "Beam",
            Self::Column { .. } => "Column",
        }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StructuralMember {
    pub output: BodyOutput,
    /// Unhosted members are relative to the project origin.
    pub level: Option<EntityId>,
    pub offset: Dimension,
    /// Beam start on the bottom centerline, or center of the column foot.
    pub start: [Dimension; 2],
    pub width: Dimension,
    pub depth: Dimension,
    pub kind: StructuralKind,
}
impl StructuralMember {
    fn inputs(&self) -> Result<Vec<Link>, DocumentError> {
        let mut dims = vec![
            &self.offset,
            &self.width,
            &self.depth,
            &self.start[0],
            &self.start[1],
        ];
        let mut links = vec![];
        if let Some(id) = self.level {
            links.push(Link::new(id, "level"))
        }
        match &self.kind {
            StructuralKind::Beam { end } => dims.extend(end),
            StructuralKind::Column { top, hatch } => {
                LibraryDefinition::Hatch(hatch.clone()).validate()?;
                match top {
                    ColumnTop::Height(h) => dims.push(h),
                    ColumnTop::Level(id) => links.push(Link::new(*id, "column.top")),
                }
            }
        }
        if self.output.body.is_nil() || links.iter().any(|l| l.target.is_nil()) {
            return Err(invalid("Missing member Part or level"));
        }
        for d in &dims {
            check_dimension(d, Unit::Millimeter)?
        }
        links.extend(parameter_links(dims));
        Ok(links)
    }

    pub fn resolve(
        &self,
        doc: &Document,
        params: &EvaluatedParameters,
    ) -> Result<PrimitiveParameters, DocumentError> {
        self.inputs()?;
        let mm = |d: &Dimension| number(d, Unit::Millimeter, params);
        let elevation = |id| resolve_level(doc, params, id).map(|l| l.elevation_mm);
        let base = self.level.map(elevation).transpose()?.unwrap_or(0.) + mm(&self.offset)?;
        let [x, y] = [mm(&self.start[0])?, mm(&self.start[1])?];
        let (w, d) = (mm(&self.width)?, mm(&self.depth)?);
        if w <= 0.001 || d <= 0.001 {
            return Err(invalid("Width and depth must be positive"));
        }
        let (origin, size, u) = match &self.kind {
            StructuralKind::Beam { end } => {
                let (dx, dy) = (mm(&end[0])? - x, mm(&end[1])? - y);
                let span = dx.portable_hypot(dy);
                if span <= 0.001 {
                    return Err(invalid("Pick two distinct beam endpoints"));
                }
                let u = [dx / span, dy / span, 0.];
                (
                    [x + u[1] * w / 2., y - u[0] * w / 2., base],
                    [span, w, d],
                    u,
                )
            }
            StructuralKind::Column { top, .. } => {
                let h = match top {
                    ColumnTop::Height(h) => mm(h)?,
                    ColumnTop::Level(id) => elevation(*id)? - base,
                };
                if h <= 0.001 {
                    return Err(invalid("The column top must be above its base"));
                }
                ([x - w / 2., y - d / 2., base], [w, d, h], [1., 0., 0.])
            }
        };
        let geometry = PrimitiveParameters::Box {
            size: size.map(length),
            frame: PrimitiveFrame {
                origin: origin.map(length),
                u,
                v: [-u[1], u[0], 0.],
            },
        };
        geometry.validate()?;
        Ok(geometry)
    }
}
pub fn read_structural(
    document: &Document,
    id: EntityId,
) -> Result<StructuralMember, DocumentError> {
    let (member, links): (StructuralMember, _) = feature(document, id, STRUCTURAL_TYPE)?;
    check_links(&links, &member.inputs()?)?;
    check_output(document, id, member.output.body)?;
    for link in links
        .iter()
        .filter(|l| matches!(l.role.as_str(), "level" | "column.top"))
    {
        read_level(document, link.target)?;
    }
    Ok(member)
}
pub fn prepare_structural(
    session: &Session,
    expected_revision: u64,
    actor: Actor,
    existing: Option<EntityId>,
    name: &str,
    member: &StructuralMember,
    material: Option<EntityId>,
) -> Result<ModelPrepared, CommandError> {
    let document = session.document();
    if material.is_some_and(|id| {
        !matches!(
            document.get(id).map(|e| &e.data),
            Some(EntityData::Material { .. })
        )
    }) {
        return Err(error("Choose a project material"));
    }
    member.resolve(document, session.parameters())?;
    let body = member.output.body;
    let inputs = member.inputs()?;
    let definition = definition(STRUCTURAL_TYPE, member)?;
    if let Some(feature) = existing {
        let current = read_structural(document, feature)?;
        if current.output != member.output || current.kind.label() != member.kind.label() {
            return Err(error("An edit keeps the member type and output Part"));
        }
        let mut part = document
            .get(body)
            .ok_or_else(|| error("Missing member Part"))?
            .clone();
        let EntityData::Part {
            material: assigned, ..
        } = &mut part.data
        else {
            return Err(error("Expected a member Part"));
        };
        let mut edits = vec![];
        if *assigned != material {
            *assigned = material;
            edits.push(Mutation::Replace(part))
        }
        edit(
            session,
            expected_revision,
            actor,
            "Edit building member",
            feature,
            definition,
            inputs,
            body,
            edits,
        )
    } else {
        create(
            session,
            expected_revision,
            actor,
            "Create building member",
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
