//! Static body forces on physical occurrences. A fixed support can balance
//! the free parts as a group. No contacts or individual reactions are inferred.
use super::{ForceInput, GRAVITY_M_S2};
use crate::{
    document::{Document, EntityData, EntityId},
    materials::Resolver,
    model::{AssemblyEvaluationInfo, AssemblyLeafReceipt, OccurrencePath},
    project_file::ContentHash,
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq)]
pub struct BodyStudy {
    /// World acceleration acting on each mass, including its sign.
    pub acceleration_m_s2: [f64; 3],
    pub fixed: BTreeSet<OccurrencePath>,
}

impl Default for BodyStudy {
    fn default() -> Self {
        Self {
            acceleration_m_s2: [0., 0., -GRAVITY_M_S2],
            fixed: BTreeSet::new(),
        }
    }
}

#[derive(Debug)]
pub struct MassLoad {
    pub volume_mm3: f64,
    pub density_kg_m3: f64,
    pub mass_kg: f64,
    pub force_n: [f64; 3],
}

#[derive(Debug)]
pub struct BodyLoad {
    pub path: OccurrencePath,
    pub part: EntityId,
    pub material: Option<EntityId>,
    pub load: Result<MassLoad, String>,
}

#[derive(Debug)]
pub struct BodyResult {
    pub loads: Vec<BodyLoad>,
    /// Includes the self-weight of the fixed parts. Never a partial sum.
    pub total_mass_kg: Option<f64>,
    pub total_force_n: Option<[f64; 3]>,
    /// Combined force the fixed parts would need to exert on supported free parts
    /// for translational equilibrium. Absent without supports or complete data.
    pub support_force_n: Option<[f64; 3]>,
}

impl BodyStudy {
    /// Use the final producer's native solid volume for every placed leaf.
    /// Rigid placement preserves volume. Assembly aggregates, consumed tools,
    /// earlier features and display-only geometry must not be added again.
    pub fn solve(
        &self,
        document: &Document,
        assembly: &AssemblyEvaluationInfo,
        volume_mm3: impl Fn(EntityId) -> Option<f64>,
    ) -> Result<BodyResult, String> {
        validate_source(document, assembly)?;
        self.calculate(
            document,
            assembly.leaves.iter(),
            volume_mm3,
            &BTreeMap::new(),
            &BTreeSet::new(),
        )
    }

    pub(super) fn calculate<'a>(
        &self,
        document: &Document,
        leaves: impl Iterator<Item = &'a AssemblyLeafReceipt>,
        volume_mm3: impl Fn(EntityId) -> Option<f64>,
        inputs: &BTreeMap<OccurrencePath, ForceInput>,
        unsupported: &BTreeSet<OccurrencePath>,
    ) -> Result<BodyResult, String> {
        if self.acceleration_m_s2.iter().any(|a| !a.is_finite()) {
            return Err("Enter a finite acceleration for each axis.".into());
        }
        let materials = Resolver::new(document).map_err(|e| e.to_string())?;
        let mut parameters = None;
        let mut fixed_count = 0;
        let mut total_mass = 0.;
        let mut free_force = [0.; 3];
        let mut total_force = [0.; 3];
        let mut complete = true;
        let mut loads = Vec::with_capacity(leaves.size_hint().0);
        for leaf in leaves {
            let input = inputs.get(&leaf.path).copied().unwrap_or_default();
            let fixed = self.fixed.contains(&leaf.path);
            fixed_count += usize::from(fixed);
            let mut material = None;
            let load = (|| -> Result<MassLoad, String> {
                let properties = materials
                    .resolve(leaf.component)
                    .map_err(|e| e.to_string())?;
                material = properties
                    .material
                    .or_else(|| properties.stock.map(|(_, stock)| stock.material));
                let volume_mm3 = volume_mm3(leaf.producer)
                    .filter(|v| v.is_finite() && *v > 0.)
                    .ok_or("No valid native solid volume for this part.")?;
                let volume_m3 = volume_mm3 * 1e-9;
                let mass_override = input.mass_kg.or_else(|| {
                    if input.density_kg_m3.is_some() || material.is_some() {
                        return None;
                    }
                    super::catalog::library_mass_kg(document, leaf, &mut parameters)
                });
                let density_kg_m3 = if let Some(mass) = mass_override {
                    mass / volume_m3
                } else if let Some(density) = input.density_kg_m3 {
                    density
                } else {
                    let Some(EntityData::Material { density_kg_m3, .. }) =
                        material.and_then(|id| document.get(id)).map(|e| &e.data)
                    else {
                        return Err("Assign a material to this part.".into());
                    };
                    density_kg_m3
                        .filter(|d| d.is_finite() && *d > 0.)
                        .ok_or("Set a positive density in Project materials.")?
                };
                let mass_kg = mass_override.unwrap_or(volume_m3 * density_kg_m3);
                let force_n: [f64; 3] =
                    std::array::from_fn(|i| self.acceleration_m_s2[i] * mass_kg + input.force_n[i]);
                if !density_kg_m3.is_finite()
                    || density_kg_m3 <= 0.
                    || !mass_kg.is_finite()
                    || mass_kg <= 0.
                    || force_n.iter().any(|n| !n.is_finite())
                {
                    return Err("Mass or force is outside the calculation range.".into());
                }
                Ok(MassLoad {
                    volume_mm3,
                    density_kg_m3,
                    mass_kg,
                    force_n,
                })
            })();
            if let Ok(value) = &load {
                total_mass += value.mass_kg;
                let supported = !fixed && !unsupported.contains(&leaf.path);
                for (i, force) in value.force_n.iter().enumerate() {
                    total_force[i] += force;
                    if supported {
                        free_force[i] += force;
                    }
                }
            } else {
                complete = false;
            }
            loads.push(BodyLoad {
                path: leaf.path.clone(),
                part: leaf.component,
                material,
                load,
            });
        }
        if fixed_count != self.fixed.len() {
            return Err("A fixed part is no longer present. Review the fixed parts.".into());
        }
        if !total_mass.is_finite()
            || total_force
                .iter()
                .chain(&free_force)
                .any(|n| !n.is_finite())
        {
            return Err("Mass or force is outside the calculation range.".into());
        }
        Ok(BodyResult {
            loads,
            total_mass_kg: complete.then_some(total_mass),
            total_force_n: complete.then_some(total_force),
            support_force_n: (complete && fixed_count > 0).then(|| free_force.map(|f| -f)),
        })
    }
}

pub(super) fn validate_source(
    document: &Document,
    assembly: &AssemblyEvaluationInfo,
) -> Result<(), String> {
    if ContentHash::document(document)? != assembly.source_hash {
        return Err("Rebuild the model before calculating loads.".into());
    }
    assembly.validate().map_err(|e| e.to_string())?;
    if assembly.leaves.is_empty() {
        return Err("Add a solid part to calculate loads.".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Entity;

    fn pair(density: Option<f64>) -> (Document, AssemblyEvaluationInfo) {
        let mut document = Document::new("Repeated leg").unwrap();
        let material = Entity::new(
            "Wood",
            EntityData::Material {
                density_kg_m3: density,
                color_rgba: [160, 130, 120, 255],
                section_hatch: None,
            },
        );
        let part = Entity::new(
            "Leg",
            EntityData::Part {
                features: vec![],
                tags: Default::default(),
                material: Some(material.id),
            },
        );
        let component = part.id;
        document.insert(material).unwrap();
        document.insert(part).unwrap();
        let member = EntityId::new();
        let producer = EntityId::new();
        let leaves = (0..2)
            .map(|_| AssemblyLeafReceipt {
                path: OccurrencePath {
                    root: EntityId::new(),
                    members: vec![member],
                },
                component,
                producer,
                pose: Default::default(),
            })
            .collect();
        let source_hash = ContentHash::document(&document).unwrap();
        (
            document,
            AssemblyEvaluationInfo {
                source_hash,
                leaves,
            },
        )
    }

    #[test]
    fn repeated_instances_keep_separate_supports_and_self_weight() {
        let (doc, assembly) = pair(Some(500.));
        let volume = |id| (id == assembly.leaves[0].producer).then_some(4_000_000.);
        let mut study = BodyStudy::default();
        let gravity = study.solve(&doc, &assembly, volume).unwrap();
        assert_eq!(gravity.loads.len(), 2);
        assert_eq!(gravity.total_mass_kg, Some(4.));
        assert_eq!(gravity.total_force_n, Some([0., 0., -4. * GRAVITY_M_S2]));
        assert_eq!(gravity.support_force_n, None);
        study.fixed.insert(assembly.leaves[0].path.clone());
        study.acceleration_m_s2 = [-1., 2., 3.];
        let result = study.solve(&doc, &assembly, volume).unwrap();
        assert_eq!(result.total_force_n, Some([-4., 8., 12.]));
        assert_eq!(result.support_force_n, Some([2., -4., -6.]));
        for row in result.loads {
            assert_eq!(row.load.unwrap().force_n, [-2., 4., 6.]);
        }
    }

    #[test]
    fn incomplete_native_inputs_never_publish_partial_totals_or_reactions() {
        let (doc, mut assembly) = pair(Some(650.));
        let valid = EntityId::new();
        assembly.leaves[0].producer = valid;
        let mut study = BodyStudy::default();
        study.fixed.insert(assembly.leaves[1].path.clone());
        let result = study
            .solve(&doc, &assembly, |p| (p == valid).then_some(1000.))
            .unwrap();
        assert!(result.loads[0].load.is_ok());
        assert!(
            result.loads[1]
                .load
                .as_ref()
                .unwrap_err()
                .contains("volume")
        );
        assert_eq!(result.total_mass_kg, None);
        assert_eq!(result.total_force_n, None);
        assert_eq!(result.support_force_n, None);

        let (other, missing) = pair(None);
        assert!(study.solve(&other, &missing, |_| Some(1.)).is_err());
        assert!(study.solve(&doc, &missing, |_| Some(1.)).is_err());
        study.fixed.clear();
        let missing = study.solve(&other, &missing, |_| Some(1.)).unwrap();
        assert!(
            missing.loads[0]
                .load
                .as_ref()
                .unwrap_err()
                .contains("density")
        );
        study.acceleration_m_s2[1] = f64::NAN;
        assert!(study.solve(&doc, &assembly, |_| Some(1.)).is_err());
    }
}
