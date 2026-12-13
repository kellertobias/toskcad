//! Body loads, rectangular panel bending and floor stability.
mod balance;
mod body;
pub mod catalog;
mod connections;
pub mod deformation;
mod forces;
use crate::{
    commands::{Actor, Channel, Request, Session},
    document::{Definition, Entity, EntityData, EntityId, Link, Mutation},
    model::{PanelBox, PanelShape, panel_feature, read_panel, resolve_panel},
};
pub use balance::{Balance, Footprint, SupportEdge};
pub use body::{BodyLoad, BodyResult, BodyStudy, MassLoad};
pub use connections::{ConnectionCheck, ConnectionDemand, ConnectionKind, ScrewDemand, ScrewRow};
pub use forces::{
    DisplacementPalette, DisplacementScale, ForceInput, ForceResult, ForceScope, ForceStudy,
    force_scopes, force_study, save_force_study,
};
use serde::{Deserialize, Serialize};

pub const FORCE_STUDY_TYPE: &str = "simulation.panel_force_study";
const MATERIAL_TYPE: &str = "simulation.material_strengths";
pub const GRAVITY_M_S2: f64 = 9.80665;
pub const SAMPLE_COUNT: usize = 96;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    #[default]
    Down,
    Side,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MaterialProperties {
    pub density_kg_m3: f64,
    pub elastic_modulus_mpa: f64,
    pub bending_strength_mpa: f64,
    pub shear_strength_mpa: f64,
}
impl MaterialProperties {
    pub fn is_complete(self) -> bool {
        [
            self.density_kg_m3,
            self.elastic_modulus_mpa,
            self.bending_strength_mpa,
            self.shear_strength_mpa,
        ]
        .into_iter()
        .all(positive)
    }
}

#[derive(Clone, Copy, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct MaterialStrengths {
    elastic_modulus_mpa: f64,
    bending_strength_mpa: f64,
    shear_strength_mpa: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FastenerCapacity {
    pub count: u32,
    pub capacity_each_n: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelStudy {
    pub part: EntityId,
    /// Positions from the first end of the panel, in the range [0, 1].
    pub supports: [f64; 2],
    pub load_position: f64,
    pub load_n: f64,
    pub direction: Direction,
    pub material: MaterialProperties,
    pub connections: [Option<FastenerCapacity>; 2],
}

impl PanelStudy {
    pub fn new(part: EntityId, density_kg_m3: Option<f64>) -> Self {
        Self {
            part,
            supports: [0., 1.],
            load_position: 0.5,
            load_n: 100.,
            direction: Direction::Down,
            material: MaterialProperties {
                density_kg_m3: density_kg_m3.unwrap_or_default(),
                ..Default::default()
            },
            connections: [None, None],
        }
    }

    fn validate(&self) -> Result<(), String> {
        let [first, second] = self.supports;
        if self.part.is_nil()
            || !(0. ..=1.).contains(&first)
            || !(0. ..=1.).contains(&second)
            || second - first < 0.001
        {
            return Err("Place two separate supports in order along the panel.".into());
        }
        if !(first..=second).contains(&self.load_position) || !positive(self.load_n) {
            return Err("Place a positive point load between the supports.".into());
        }
        if !self.material.is_complete() {
            return Err(
                "Enter material density, stiffness, bending strength and shear strength.".into(),
            );
        }
        if self.connections.iter().flatten().any(|capacity| {
            capacity.count == 0
                || !positive(capacity.capacity_each_n)
                || !positive(capacity.count as f64 * capacity.capacity_each_n)
        }) {
            return Err(
                "Enter a positive fastener count and capacity at each configured support.".into(),
            );
        }
        Ok(())
    }

    pub fn solve(&self, panel: PanelBox) -> Result<PanelResult, String> {
        self.validate()?;
        let PanelBox {
            length_mm,
            width_mm,
            thickness_mm,
            ..
        } = panel;
        let length = length_mm / 1000.;
        let width = width_mm / 1000.;
        let thickness = thickness_mm / 1000.;
        if [length, width, thickness]
            .into_iter()
            .any(|value| !positive(value))
        {
            return Err("The panel must have positive rectangular dimensions.".into());
        }
        let [section_width, section_depth] = match self.direction {
            Direction::Down => [width, thickness],
            Direction::Side => [thickness, width],
        };
        let inertia = section_width * section_depth.powi(3) / 12.;
        let rigidity = inertia * self.material.elastic_modulus_mpa * 1e6;
        let [left, right] = self.supports.map(|position| position * length);
        let load = self.load_position * length;
        let mass_kg = length * width * thickness * self.material.density_kg_m3;
        let weight = match self.direction {
            Direction::Down => mass_kg * GRAVITY_M_S2,
            Direction::Side => 0.,
        };
        let uniform = weight / length;
        let right_reaction =
            (self.load_n * (load - left) + weight * (length / 2. - left)) / (right - left);
        let left_reaction = self.load_n + weight - right_reaction;
        let reactions_n = [left_reaction, right_reaction];
        let jumps = [
            (left, left_reaction),
            (right, right_reaction),
            (load, -self.load_n),
        ];
        let integral = |x: f64| {
            uniform * x.powi(4) / 24.
                - jumps
                    .iter()
                    .map(|(at, force)| force * (x - at).max(0.).powi(3) / 6.)
                    .sum::<f64>()
        };
        let left_value = integral(left);
        let slope = (left_value - integral(right)) / (right - left);
        let at = |x: f64| {
            let moment = jumps
                .iter()
                .map(|(at, force)| force * (x - at).max(0.))
                .sum::<f64>()
                - uniform * x.powi(2) / 2.;
            let shear_at = |include: bool| {
                jumps
                    .iter()
                    .filter(|(at, _)| *at < x || (include && *at == x))
                    .map(|(_, force)| force)
                    .sum::<f64>()
                    - uniform * x
            };
            let shear = shear_at(false).abs().max(shear_at(true).abs());
            PanelSample {
                position: x / length,
                deflection_mm: (integral(x) - left_value + slope * (x - left)) / rigidity * 1000.,
                bending_mpa: moment.abs() * section_depth / (2. * inertia * 1e6),
                shear_mpa: 1.5 * shear / (section_width * section_depth * 1e6),
            }
        };
        let mut positions = (0..=SAMPLE_COUNT)
            .map(|index| index as f64 * length / SAMPLE_COUNT as f64)
            .chain([left, right, load])
            .collect::<Vec<_>>();
        positions.sort_by(f64::total_cmp);
        positions.dedup();
        let samples: Vec<_> = positions.into_iter().map(at).collect();
        let max_deflection_mm = samples
            .iter()
            .map(|sample| sample.deflection_mm.abs())
            .fold(0., f64::max);
        let max_bending_mpa = samples
            .iter()
            .map(|sample| sample.bending_mpa)
            .fold(0., f64::max);
        let max_shear_mpa = samples
            .iter()
            .map(|sample| sample.shear_mpa)
            .fold(0., f64::max);
        let connections = std::array::from_fn(|i| {
            self.connections[i].map(|capacity| {
                reactions_n[i].abs() / (capacity.count as f64 * capacity.capacity_each_n)
            })
        });
        if ![
            mass_kg,
            max_deflection_mm,
            max_bending_mpa,
            max_shear_mpa,
            left_reaction,
            right_reaction,
        ]
        .into_iter()
        .all(f64::is_finite)
            || samples.iter().any(|s| {
                !s.deflection_mm.is_finite()
                    || !s.bending_mpa.is_finite()
                    || !s.shear_mpa.is_finite()
            })
            || connections.iter().flatten().any(|ratio| !ratio.is_finite())
        {
            return Err("The inputs are outside the numeric range of this prototype.".into());
        }
        Ok(PanelResult {
            mass_kg,
            max_deflection_mm,
            max_bending_mpa,
            max_shear_mpa,
            reactions_n,
            connections,
            samples,
        })
    }
}

#[derive(Clone, Copy, Debug)]
pub struct PanelSample {
    pub position: f64,
    pub deflection_mm: f64,
    pub bending_mpa: f64,
    pub shear_mpa: f64,
}

pub struct PanelResult {
    pub mass_kg: f64,
    pub max_deflection_mm: f64,
    pub max_bending_mpa: f64,
    pub max_shear_mpa: f64,
    pub reactions_n: [f64; 2],
    /// Demand divided by capacity for each configured support.
    pub connections: [Option<f64>; 2],
    pub samples: Vec<PanelSample>,
}

pub fn resolve_study_panel(
    session: &Session,
    part: EntityId,
) -> Result<(PanelBox, Option<f64>), String> {
    let (panel, material) = panel_and_material(session, part)?;
    let density = match session.document().get(material).map(|entity| &entity.data) {
        Some(EntityData::Material { density_kg_m3, .. }) => *density_kg_m3,
        _ => None,
    };
    Ok((panel, density))
}

fn panel_and_material(session: &Session, part: EntityId) -> Result<(PanelBox, EntityId), String> {
    let document = session.document();
    let feature = panel_feature(document, part).ok_or("Choose a rectangular panel.")?;
    let panel = read_panel(document, feature).map_err(|error| error.to_string())?;
    let resolved =
        resolve_panel(document, session.parameters(), &panel).map_err(|error| error.to_string())?;
    let PanelShape::Box(panel) = resolved.shape else {
        return Err("This prototype accepts rectangular panels.".into());
    };
    if panel.normal()[2].abs() < 0.999 {
        return Err("Choose a horizontal panel for a shelf force study.".into());
    }
    let material = match document.get(part).map(|entity| &entity.data) {
        Some(EntityData::Part { material, .. }) => material.unwrap_or(resolved.stock_spec.material),
        _ => return Err("Choose a panel Part.".into()),
    };
    Ok((panel, material))
}

fn material_strengths(
    session: &Session,
    material: EntityId,
) -> Option<(&Entity, MaterialStrengths)> {
    session.document().entities().find_map(|entity| {
        let EntityData::Extension { definition, inputs } = &entity.data else {
            return None;
        };
        if definition.type_id != MATERIAL_TYPE
            || definition.schema_version != 1
            || inputs.as_slice() != [Link::new(material, "material")]
        {
            return None;
        }
        serde_json::from_value(definition.data.clone())
            .ok()
            .map(|value| (entity, value))
    })
}

/// A stored strength applies to all occurrences carrying this project material.
pub fn elastic_modulus_mpa(session: &Session, material: EntityId) -> Option<f64> {
    let (_, values) = material_strengths(session, material)?;
    positive(values.elastic_modulus_mpa).then_some(values.elastic_modulus_mpa)
}

pub fn project_material(
    session: &Session,
    part: EntityId,
) -> Option<(&Entity, MaterialProperties)> {
    let (_, id) = panel_and_material(session, part).ok()?;
    let material = session.document().get(id)?;
    let EntityData::Material { density_kg_m3, .. } = &material.data else {
        return None;
    };
    let (_, strengths) =
        material_strengths(session, id).unwrap_or((material, MaterialStrengths::default()));
    Some((
        material,
        MaterialProperties {
            density_kg_m3: density_kg_m3.unwrap_or_default(),
            elastic_modulus_mpa: strengths.elastic_modulus_mpa,
            bending_strength_mpa: strengths.bending_strength_mpa,
            shear_strength_mpa: strengths.shear_strength_mpa,
        },
    ))
}

pub fn save_project_material(
    session: &mut Session,
    part: EntityId,
    properties: MaterialProperties,
) -> Result<(), String> {
    if !properties.is_complete() {
        return Err(
            "Enter material density, stiffness, bending strength and shear strength.".into(),
        );
    }
    let mut material = project_material(session, part)
        .map(|(material, _)| material.clone())
        .ok_or("Assign a project material to the panel first.")?;
    let EntityData::Material { density_kg_m3, .. } = &mut material.data else {
        return Err("Choose a project material.".into());
    };
    *density_kg_m3 = Some(properties.density_kg_m3);
    let strengths = MaterialStrengths {
        elastic_modulus_mpa: properties.elastic_modulus_mpa,
        bending_strength_mpa: properties.bending_strength_mpa,
        shear_strength_mpa: properties.shear_strength_mpa,
    };
    let data = EntityData::Extension {
        definition: Definition {
            type_id: MATERIAL_TYPE.into(),
            schema_version: 1,
            data: serde_json::to_value(strengths).map_err(|error| error.to_string())?,
        },
        inputs: vec![Link::new(material.id, "material")],
    };
    let entry = if let Some((existing, _)) = material_strengths(session, material.id) {
        let mut existing = existing.clone();
        existing.data = data;
        Mutation::Replace(existing)
    } else {
        Mutation::Insert(Entity::new(
            format!("Strength properties · {}", material.name),
            data,
        ))
    };
    let prepared = session
        .prepare(Request {
            expected_revision: session.revision(),
            actor: Actor::local(Channel::Ui),
            label: "Save material strength properties".into(),
            edits: vec![Mutation::Replace(material), entry],
        })
        .map_err(|error| error.to_string())?;
    session
        .commit(prepared)
        .map_err(|error| error.to_string())?;
    Ok(())
}

pub fn panel_study(entity: &Entity) -> Option<PanelStudy> {
    let EntityData::Extension { definition, inputs } = &entity.data else {
        return None;
    };
    if definition.type_id != FORCE_STUDY_TYPE || definition.schema_version != 1 {
        return None;
    }
    let study: PanelStudy = serde_json::from_value(definition.data.clone()).ok()?;
    (inputs.as_slice() == [Link::new(study.part, "panel")] && study.validate().is_ok())
        .then_some(study)
}

pub fn save_panel_study(
    session: &mut Session,
    study: &PanelStudy,
    id: Option<EntityId>,
) -> Result<EntityId, String> {
    study.solve(resolve_study_panel(session, study.part)?.0)?;
    let existing = match id {
        Some(id) => {
            let entity = session
                .document()
                .get(id)
                .ok_or("The saved force study was removed.")?;
            panel_study(entity).ok_or("Choose a supported saved force study.")?;
            Some(entity.clone())
        }
        None => None,
    };
    let data = EntityData::Extension {
        definition: Definition {
            type_id: FORCE_STUDY_TYPE.into(),
            schema_version: 1,
            data: serde_json::to_value(study).map_err(|error| error.to_string())?,
        },
        inputs: vec![Link::new(study.part, "panel")],
    };
    let mutation = match existing {
        Some(mut entity) => {
            entity.data = data;
            Mutation::Replace(entity)
        }
        None => Mutation::Insert(Entity::new(
            format!(
                "Force study · {}",
                session
                    .document()
                    .get(study.part)
                    .ok_or("Panel removed.")?
                    .name
            ),
            data,
        )),
    };
    let id = match &mutation {
        Mutation::Insert(entity) | Mutation::Replace(entity) => entity.id,
        _ => unreachable!("a force study is inserted or replaced"),
    };
    let prepared = session
        .prepare(Request {
            expected_revision: session.revision(),
            actor: Actor::local(Channel::Ui),
            label: "Save force study".into(),
            edits: vec![mutation],
        })
        .map_err(|error| error.to_string())?;
    session
        .commit(prepared)
        .map_err(|error| error.to_string())?;
    Ok(id)
}

#[derive(Clone, Copy, Debug)]
pub struct FloorForce {
    /// Position relative to the center of the footprint at floor height.
    pub position_mm: [f64; 3],
    /// Down is negative Z.
    pub force_n: [f64; 3],
}

impl FloorForce {
    /// Moment about a horizontal axis through the reference point. Positive
    /// rolls toward the positive side of the given horizontal coordinate.
    fn moment_n_mm(&self, axis: usize) -> f64 {
        -self.force_n[2] * self.position_mm[axis] + self.force_n[axis] * self.position_mm[2]
    }
}

pub struct FloorResult {
    pub resultant_mm: [f64; 2],
    /// Positive when the resultant is inside the support rectangle.
    pub edge_margin_mm: f64,
}

/// Floor pressure resultant from horizontal-axis moment balance. Friction
/// and anchor capacity are independent of this tipping estimate.
pub fn floor_result(footprint_mm: [f64; 2], forces: &[FloorForce]) -> Result<FloorResult, String> {
    if footprint_mm.into_iter().any(|value| !positive(value))
        || forces.iter().any(|force| {
            !force
                .position_mm
                .into_iter()
                .chain(force.force_n)
                .all(f64::is_finite)
        })
    {
        return Err("Enter a finite load and positive floor footprint.".into());
    }
    let normal = forces.iter().map(|force| -force.force_n[2]).sum::<f64>();
    if !positive(normal) {
        return Err("The forces produce no downward reaction on the floor.".into());
    }
    let resultant_mm = [0, 1].map(|axis| {
        forces
            .iter()
            .map(|force| force.moment_n_mm(axis))
            .sum::<f64>()
            / normal
    });
    if !resultant_mm.into_iter().all(f64::is_finite) {
        return Err("The tipping values are outside the numeric range of this prototype.".into());
    }
    let edge_margin_mm = (footprint_mm[0] / 2. - resultant_mm[0].abs())
        .min(footprint_mm[1] / 2. - resultant_mm[1].abs());
    Ok(FloorResult {
        resultant_mm,
        edge_margin_mm,
    })
}

fn positive(value: f64) -> bool {
    value.is_finite() && value > 0.
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn center_force_and_panel_weight_match_the_closed_form_solution() {
        let panel = PanelBox {
            origin: [0.; 3],
            u: [1., 0., 0.],
            v: [0., 1., 0.],
            length_mm: 1000.,
            width_mm: 200.,
            thickness_mm: 20.,
        };
        let mut study = PanelStudy::new(EntityId::new(), Some(650.));
        study.material.elastic_modulus_mpa = 10_000.;
        study.material.bending_strength_mpa = 30.;
        study.material.shear_strength_mpa = 2.;
        study.connections[0] = Some(FastenerCapacity {
            count: 2,
            capacity_each_n: 25.,
        });
        let result = study.solve(panel).unwrap();
        let rigidity = 1e10 * 0.2 * 0.02_f64.powi(3) / 12.;
        let weight = 650. * 0.2 * 0.02 * GRAVITY_M_S2;
        let expected = 100. / (48. * rigidity) + 5. * weight / (384. * rigidity);
        assert!((result.max_deflection_mm - expected * 1000.).abs() < 1e-10);
        assert!((result.reactions_n[0] - (100. + weight) / 2.).abs() < 1e-10);
        assert!(result.connections[0].unwrap() > 1.);
        assert_eq!(result.connections[1], None);
        study.direction = Direction::Side;
        assert!(study.solve(panel).unwrap().max_deflection_mm < result.max_deflection_mm / 50.);
        study.supports = [0.7, 0.3];
        assert!(study.solve(panel).is_err());
    }

    #[test]
    fn floor_result_uses_vertical_weight_and_horizontal_load_moments() {
        let mut values = [
            FloorForce {
                position_mm: [0., 0., 0.],
                force_n: [0., 0., -400.],
            },
            FloorForce {
                position_mm: [0., 500., 0.],
                force_n: [0., 0., -600.],
            },
            FloorForce {
                position_mm: [0., 0., 1000.],
                force_n: [100., 0., 0.],
            },
        ];
        let loaded = floor_result([800., 500.], &values).unwrap();
        assert_eq!(loaded.resultant_mm, [100., 300.]);
        assert_eq!(loaded.edge_margin_mm, -50.);
        values[1].position_mm[1] = 100.;
        assert_eq!(
            floor_result([800., 500.], &values).unwrap().edge_margin_mm,
            190.
        );
        assert!(floor_result([800., 500.], &values[2..]).is_err());
    }
}
