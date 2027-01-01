//! Purchased cabinet hardware follows the owning opening on every evaluation.
//! Cabinet fittings are independent purchased parts. They describe clearance
//! geometry and leave drilling and recesses to explicit machining operations.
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
    SwingCup { bay: u32, right: bool, upper: bool },
    SwingArm { bay: u32, right: bool, upper: bool },
    PianoHinge { bay: u32, right: bool },
    PianoLeaf { bay: u32, right: bool, door: bool },
    MeetingLip { bay: u32, right: bool },
    ClothesRail { bay: u32 },
    Slide { bay: u32, right: bool, index: u8 },
}
impl CabinetFitting {
    fn bay(self) -> u32 {
        match self {
            Self::Hinge { bay, .. }
            | Self::SwingCup { bay, .. }
            | Self::SwingArm { bay, .. }
            | Self::PianoHinge { bay, .. }
            | Self::PianoLeaf { bay, .. }
            | Self::MeetingLip { bay, .. }
            | Self::ClothesRail { bay }
            | Self::Slide { bay, .. } => bay,
        }
    }
    fn label(self) -> String {
        let side = |right| if right { "right" } else { "left" };
        let level = |upper| if upper { "upper" } else { "lower" };
        let label = bay_label(self.bay());
        match self {
            Self::Hinge { right, upper, .. } => {
                format!("{label} {} door {} hinge", side(right), level(upper))
            }
            Self::SwingCup { right, upper, .. } => {
                format!("{label} {} door {} hinge cup", side(right), level(upper))
            }
            Self::SwingArm { right, upper, .. } => {
                format!("{label} {} door {} hinge arm", side(right), level(upper))
            }
            Self::PianoHinge { right, .. } => format!("{label} {} door piano hinge", side(right)),
            Self::PianoLeaf { right, door, .. } => format!(
                "{label} {} piano hinge {} leaf",
                side(right),
                if door { "door" } else { "frame" }
            ),
            Self::MeetingLip { right, .. } => format!("{label} {} door meeting lip", side(right)),
            Self::ClothesRail { .. } => format!("{label} clothes rail"),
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
/// Keep the same keys for the two original pivots. A change to Swing adds
/// the face plates and arms without invalidating existing pivot references.
fn hardware(row: &CabinetCompartment) -> Vec<CabinetFitting> {
    use CabinetFitting::*;
    let mut parts = vec![];
    let bay = row.key();
    for role in row.roles() {
        match role {
            PanelRole::Door { right, .. } => match row.hinge {
                CabinetHinge::Barrel | CabinetHinge::Swing => {
                    for upper in [false, true] {
                        parts.push(Hinge { bay, right, upper });
                        if row.hinge == CabinetHinge::Swing {
                            parts.push(SwingArm { bay, right, upper });
                            parts.push(SwingCup { bay, right, upper });
                        }
                    }
                }
                CabinetHinge::Piano => {
                    parts.push(PianoHinge { bay, right });
                    parts.extend([false, true].map(|door| PianoLeaf { bay, right, door }));
                }
            },
            PanelRole::Drawer {
                index,
                piece: DrawerPiece::Bottom,
                ..
            } => {
                parts.extend([false, true].map(|right| Slide { bay, right, index }));
            }
            _ => {}
        }
    }
    if row.lip != CabinetLip::None {
        parts.push(MeetingLip {
            bay,
            right: row.lip == CabinetLip::Right,
        });
    }
    if row.rail_drop_mm > 0 {
        parts.push(ClothesRail { bay });
    }
    parts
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
    let row = def
        .cabinet
        .as_ref()
        .and_then(|c| c.compartments.iter().find(|row| row.key() == bay))
        .filter(|row| hardware(row).contains(&part.fitting))
        .ok_or_else(|| invalid("This cabinet fitting no longer matches its opening"))?;
    let jamb = |right| if right { opening.right } else { opening.left };
    let inward = |right| if right { -1. } else { 1. };
    // Two neighbouring doors may hinge on opposite faces of the same thin
    // divider. Keep the 6 mm barrels on their own half of it. Outer pivots
    // retain the original offset, even in old cabinets made from thin stock.
    let pivot_x = |right| {
        let x = jamb(right);
        let side = if right { r.size_mm[0] - t } else { t };
        let offset = if (x - side).abs() < 1e-6 {
            3.
        } else {
            (t / 2. - 3.25).min(3.)
        };
        x - inward(right) * offset
    };
    let pivot_z = |upper| {
        if upper {
            opening.ceiling - 34.
        } else {
            opening.floor + 34.
        }
    };
    let door_height = opening.ceiling - opening.floor - 4.;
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
        CabinetFitting::Hinge { right, upper, .. } => PrimitiveParameters::Cylinder {
            frame: frame(pivot_x(right), -3., pivot_z(upper) - 20.),
            radius: length(3.),
            height: length(40.),
        },
        // The visible face of the cup is flush against the door. Its normal
        // is cabinet +Y. The arm connects the plate to the tangent of the
        // pivot without extending behind the front plane into a drawer.
        CabinetFitting::SwingCup { right, upper, .. }
        | CabinetFitting::SwingArm { right, upper, .. } => {
            let x = pivot_x(right) + inward(right) * 3.;
            let z = pivot_z(upper);
            let cup_x = x + inward(right) * 19.;
            if matches!(part.fitting, CabinetFitting::SwingCup { .. }) {
                let mut disk = frame(cup_x, -6., z);
                disk.v = disk.u;
                disk.u = [0., 0., 1.];
                PrimitiveParameters::Cylinder {
                    frame: disk,
                    radius: length(17.5),
                    height: length(2.),
                }
            } else {
                PrimitiveParameters::Box {
                    frame: frame(x.min(cup_x), -4., z - 6.),
                    size: [19., 3., 12.].map(length),
                }
            }
        }
        CabinetFitting::PianoHinge { right, .. } => PrimitiveParameters::Cylinder {
            frame: frame(jamb(right), -3., opening.floor + 2.),
            radius: length(3.),
            height: length(door_height),
        },
        CabinetFitting::PianoLeaf { right, door, .. } => {
            // The cabinet leaf stays on its own half of a shared divider.
            // The door leaf returns into the opening on the opposite face.
            let direction = if door { inward(right) } else { -inward(right) };
            let width = if door { 14. } else { t / 2. - 3.25 };
            let start = jamb(right) + direction * 3.;
            let x = start.min(start + direction * width);
            PrimitiveParameters::Box {
                frame: frame(x, if door { -6. } else { -3. }, opening.floor + 2.),
                size: [width, 3., door_height].map(length),
            }
        }
        CabinetFitting::MeetingLip { right, .. } => {
            // Sixteen millimeters on the attached side, eight behind the
            // opposite leaf, plus the gap between the actual finished doors.
            let [_, left_edge] = opening.door_bounds(*row, false, t);
            let [right_edge, _] = opening.door_bounds(*row, true, t);
            let x = left_edge - if right { 8. } else { 16. };
            PrimitiveParameters::Box {
                frame: frame(x, -6., opening.floor + 4.),
                size: [right_edge - left_edge + 24., 4., door_height - 4.].map(length),
            }
        }
        CabinetFitting::ClothesRail { .. } => {
            // Local Y crossed with Z runs along the cabinet width, even
            // when the entire cabinet has been rotated in the floor plan.
            let mut rail = frame(
                opening.left,
                opening.rear / 2.,
                opening.ceiling - f64::from(row.rail_drop_mm),
            );
            rail.u = rail.v;
            rail.v = [0., 0., 1.];
            PrimitiveParameters::Cylinder {
                frame: rail,
                radius: length(12.5),
                height: length(opening.right - opening.left),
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
            let x = if right {
                opening.right - SLIDE
            } else {
                opening.left
            };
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
        if f.owner == id && existing.insert(f.fitting, (e.id, f.output.body)).is_some() {
            return Err(super::super::common::error(format!(
                "Duplicate cabinet fitting: {}",
                f.fitting.label()
            )));
        }
    }
    let wanted = def
        .cabinet
        .iter()
        .flat_map(|c| c.compartments.iter())
        .flat_map(hardware);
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
