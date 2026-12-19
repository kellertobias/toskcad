//! Purchased cabinet hardware follows the owning opening on every evaluation.
//! These are simple hinge barrels and slide envelopes, not panel cuts.
use super::*;
use crate::{
    commands::CommandError,
    document::Mutation,
    model::{CreatedBody, PrimitiveFrame, PrimitiveParameters, length},
    parameters::EvaluatedParameters,
};
use multicad_precision::PortableMath as _;
use std::collections::BTreeMap;

pub const CABINET_FITTING_TYPE: &str = "cabinetry.fitting";
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum CabinetFitting {
    Hinge { bay: u32, right: bool, upper: bool },
    Slide { bay: u32, right: bool, index: u8 },
}
impl CabinetFitting {
    fn bay(self) -> u32 {
        match self {
            Self::Hinge { bay, .. } | Self::Slide { bay, .. } => bay,
        }
    }
    fn label(self) -> String {
        let side = |right| if right { "right" } else { "left" };
        let label = bay_label(self.bay());
        match self {
            Self::Hinge { right, upper, .. } => format!(
                "{label} {} door {} hinge",
                side(right),
                if upper { "upper" } else { "lower" }
            ),
            Self::Slide { right, index, .. } => {
                format!("{label} drawer {} {} slide", index + 1, side(right))
            }
        }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CabinetFittingDefinition {
    pub owner: EntityId,
    pub fitting: CabinetFitting,
    pub output: BodyOutput,
}
impl CabinetFittingDefinition {
    pub fn definition(&self) -> Result<Definition, DocumentError> {
        if self.owner.is_nil() || self.output.body.is_nil() {
            return Err(invalid("Cabinet hardware requires an owner and part"));
        }
        definition(CABINET_FITTING_TYPE, self)
    }
    fn inputs(&self) -> Vec<Link> {
        vec![Link::new(self.owner, "cabinet")]
    }
}
pub fn read_cabinet_fitting(
    document: &Document,
    id: EntityId,
) -> Result<CabinetFittingDefinition, DocumentError> {
    let Some(EntityData::Feature {
        definition, inputs, ..
    }) = document.get(id).map(|e| &e.data)
    else {
        return Err(invalid("Choose cabinet hardware"));
    };
    let part: CabinetFittingDefinition = parse(definition, CABINET_FITTING_TYPE)?;
    part.definition()?;
    if *inputs != part.inputs() {
        return Err(invalid("Cabinet hardware has inconsistent links"));
    }
    Ok(part)
}
pub fn cabinet_fittings(document: &Document) -> impl Iterator<Item = &Entity> {
    document.entities().filter(|e|matches!(&e.data,EntityData::Feature{definition,..} if definition.type_id==CABINET_FITTING_TYPE))
}
pub fn resolve_cabinet_fitting(
    document: &Document,
    p: &EvaluatedParameters,
    id: EntityId,
) -> Result<PrimitiveParameters, DocumentError> {
    let part = read_cabinet_fitting(document, id)?;
    let def = read_carcass(document, part.owner)?;
    let r = resolve_carcass(document, p, &def)?;
    let bay = part.fitting.bay();
    let opening = r
        .openings
        .iter()
        .find(|o| o.key == bay)
        .ok_or_else(|| invalid("Missing hardware opening"))?;
    let t = stock_thickness(&read_panel_stock(document, def.stock)?);
    let w = r.size_mm[0];
    let (sin, cos) = r.rotation_rad.portable_sin_cos();
    let frame = |x: f64, y: f64, z: f64| PrimitiveFrame {
        origin: [
            r.origin[0] + x * cos - y * sin,
            r.origin[1] + x * sin + y * cos,
            r.origin[2] + z,
        ]
        .map(length),
        u: [cos, sin, 0.],
        v: [-sin, cos, 0.],
    };
    Ok(match part.fitting {
        CabinetFitting::Hinge { right, upper, .. } => {
            if !def.roles().contains(&PanelRole::Door { bay, right }) {
                return Err(invalid("Hinge needs its matching door"));
            }
            let x = if right { w - t + 3. } else { t - 3. };
            let z = if upper {
                opening.ceiling - 54.
            } else {
                opening.floor + 14.
            };
            PrimitiveParameters::Cylinder {
                frame: frame(x, -3., z),
                radius: length(3.),
                height: length(40.),
            }
        }
        CabinetFitting::Slide { right, index, .. } => {
            let bottom = r
                .panels
                .iter()
                .find(|p| {
                    p.role
                        == PanelRole::Drawer {
                            bay,
                            index,
                            piece: DrawerPiece::Bottom,
                        }
                })
                .ok_or_else(|| invalid("Slide needs its matching drawer"))?
                .panel;
            let x = if right { w - t - SLIDE } else { t };
            PrimitiveParameters::Box {
                frame: frame(x, t, bottom.origin[2] - r.origin[2]),
                size: [SLIDE, bottom.width_mm, 20.].map(length),
            }
        }
    })
}
pub(super) fn reconcile(
    doc: &Document,
    id: EntityId,
    def: &CarcassDefinition,
    outputs: &mut Vec<CreatedBody>,
) -> Result<Document, CommandError> {
    let mut existing = BTreeMap::new();
    for e in cabinet_fittings(doc) {
        let f = read_cabinet_fitting(doc, e.id)?;
        if f.owner == id {
            existing.insert(f.fitting, (e.id, f.output.body));
        }
    }
    let mut wanted = vec![];
    for role in def.roles() {
        match role {
            PanelRole::Door { bay, right } => wanted
                .extend([false, true].map(|upper| CabinetFitting::Hinge { bay, right, upper })),
            PanelRole::Drawer {
                bay,
                index,
                piece: DrawerPiece::Bottom,
            } => wanted.extend([false, true].map(|right| CabinetFitting::Slide {
                bay,
                right,
                index,
            })),
            _ => {}
        }
    }
    let mut edits = vec![];
    let mut state = doc.hierarchy().clone();
    for fitting in wanted {
        if let Some((feature, body)) = existing.remove(&fitting) {
            outputs.push(CreatedBody { feature, body });
            continue;
        }
        let name = format!("{} {}", doc.get(id).unwrap().name, fitting.label());
        let body = EntityId::new();
        let data = CabinetFittingDefinition {
            owner: id,
            fitting,
            output: BodyOutput { body },
        };
        let feature = Entity::new(
            format!("{name} feature"),
            EntityData::Feature {
                definition: data.definition()?,
                inputs: data.inputs(),
                suppressed: false,
            },
        );
        let mut part = Entity::new(
            name,
            EntityData::Part {
                features: vec![feature.id],
                material: None,
                tags: BTreeSet::from(["purchased".into()]),
            },
        );
        part.id = body;
        if let Some(group) = def.group.or(state.active_component) {
            state
                .members
                .entry(group)
                .or_default()
                .extend([body, feature.id]);
        }
        outputs.push(CreatedBody {
            feature: feature.id,
            body,
        });
        edits.extend([Mutation::Insert(feature), Mutation::Insert(part)]);
    }
    for (feature, body) in existing.into_values() {
        for members in state.members.values_mut() {
            members.retain(|v| *v != feature && *v != body);
        }
        edits.extend(prepare::remove_panel(doc, feature, body)?);
    }
    if &state != doc.hierarchy() {
        edits.push(Mutation::SetHierarchy(state));
    }
    if edits.is_empty() {
        return Ok(doc.clone());
    }
    Ok(doc.edited(&edits)?)
}
