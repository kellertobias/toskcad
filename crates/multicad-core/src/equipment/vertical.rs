//! A vertical run follows named storeys. Intermediate levels are served by
//! default, including floors added to the building after placement.
use super::{Category, INSTANCE_TYPE, InstanceSettings, Kind, invalid, preset, resolve};
use crate::{
    document::{Document, DocumentError, EntityData, EntityId},
    model,
    parameters::{self, EvaluatedParameters},
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShaftAccess {
    WallDoors,
    FloorHatches,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VerticalRun {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access: Option<ShaftAccess>,
    pub end_level: EntityId,
    #[serde(default)]
    pub skipped_levels: Vec<EntityId>,
    pub pit_depth_mm: Option<f64>,
    pub machine_room_height_mm: Option<f64>,
}

fn levels(
    document: &Document,
    parameters: &EvaluatedParameters,
) -> Result<Vec<(EntityId, String, f64)>, DocumentError> {
    let mut list = model::levels(document)
        .map(|level| {
            let datum = model::resolve_level(document, parameters, level.id)?;
            Ok((level.id, level.name.clone(), datum.elevation_mm))
        })
        .collect::<Result<Vec<_>, DocumentError>>()?;
    list.sort_by(|a, b| a.2.total_cmp(&b.2).then(a.0.cmp(&b.0)));
    Ok(list)
}

pub fn vertical_levels(document: &Document) -> Vec<(EntityId, String, f64)> {
    parameters::evaluate(document)
        .ok()
        .and_then(|params| levels(document, &params).ok())
        .unwrap_or_default()
}

impl InstanceSettings {
    pub(super) fn for_host(&self, kind: Kind, start: EntityId) -> Self {
        let mut settings = self.clone();
        if kind == Kind::ServiceShaft {
            let run = settings.vertical.get_or_insert(VerticalRun {
                access: None,
                end_level: start,
                skipped_levels: vec![],
                pit_depth_mm: None,
                machine_room_height_mm: None,
            });
            run.access.get_or_insert(ShaftAccess::WallDoors);
        }
        settings
    }
}

impl VerticalRun {
    pub(super) fn validate(&self) -> Result<(), DocumentError> {
        if self.end_level.is_nil()
            || self.skipped_levels.len() > 128
            || self
                .skipped_levels
                .iter()
                .any(|id| id.is_nil() || (self.access.is_none() && *id == self.end_level))
            || self.skipped_levels.iter().collect::<BTreeSet<_>>().len()
                != self.skipped_levels.len()
        {
            return Err(invalid("Choose an end level and distinct floors to skip"));
        }
        if [self.pit_depth_mm, self.machine_room_height_mm]
            .into_iter()
            .flatten()
            .any(|v| !(1. ..=100_000.).contains(&v))
        {
            return Err(invalid(
                "Pit depth and machine room height must be between 1 and 100000 mm",
            ));
        }
        Ok(())
    }
    pub(super) fn check_kind(&self, kind: Kind) -> Result<(), DocumentError> {
        if kind.preset().category != Category::Lifts {
            return Err(invalid("Only lifts and service shafts can span levels"));
        }
        if self.access.is_some() && kind != Kind::ServiceShaft {
            return Err(invalid("Shaft access is only available on a service shaft"));
        }
        if kind == Kind::ServiceShaft
            && (self.pit_depth_mm.is_some() || self.machine_room_height_mm.is_some())
        {
            return Err(invalid("Pit and machine room options are for lifts only"));
        }
        Ok(())
    }
    /// Returns every landing elevation relative to the host, including bypassed levels.
    pub fn stops(
        &self,
        document: &Document,
        parameters: &EvaluatedParameters,
        start: EntityId,
        height_mm: f64,
    ) -> Result<Vec<(f64, bool)>, DocumentError> {
        self.validate()?;
        let floors = levels(document, parameters)?;
        let position = |id| {
            floors
                .iter()
                .position(|(key, _, _)| *key == id)
                .ok_or_else(|| invalid("Choose existing start and end levels"))
        };
        let first = position(start)?;
        let last = position(self.end_level)?;
        if first > last || (first != last && floors[first].2 >= floors[last].2) {
            return Err(invalid("End level must be above the start level"));
        }
        if last - first >= 128 || floors[last].2 - floors[first].2 > 512_000. {
            return Err(invalid(
                "A run supports up to 128 levels and 512 m of travel",
            ));
        }
        for skipped in &self.skipped_levels {
            let at = position(*skipped)?;
            if at < first || at > last {
                return Err(invalid("Skipped levels must be within the selected range"));
            }
            if self.access.is_none() && (at == first || at == last) {
                return Err(invalid("Only intermediate levels may be skipped"));
            }
        }
        let span = &floors[first..=last];
        for pair in span.windows(2) {
            if pair[1].2 - pair[0].2 + 1e-6 < height_mm {
                return Err(invalid(format!(
                    "Reduce the landing height to fit between {} and {}",
                    pair[0].1, pair[1].1
                )));
            }
        }
        Ok(span
            .iter()
            .map(|(id, _, z)| (*z - span[0].2, !self.skipped_levels.contains(id)))
            .collect())
    }
}

pub type VerticalBlocks = Vec<(String, [f64; 3], [f64; 3])>;

/// Local boxes for the private member geometry of each configured occurrence.
/// Single-level library objects without options retain the original solid.
pub fn vertical_instances(
    document: &Document,
    parameters: &EvaluatedParameters,
) -> Result<BTreeMap<EntityId, VerticalBlocks>, DocumentError> {
    let mut result = BTreeMap::new();
    for entity in document.entities() {
        let EntityData::Extension { definition, .. } = &entity.data else {
            continue;
        };
        if definition.type_id != INSTANCE_TYPE || definition.data.get("vertical").is_none() {
            continue;
        }
        let settings = InstanceSettings::from_definition(definition)?;
        let Some(run) = settings.vertical else {
            continue;
        };
        let item = resolve(document, parameters, settings.symbol_instance)?
            .ok_or_else(|| invalid("Missing vertical equipment instance"))?;
        run.check_kind(item.template.kind)?;
        let (_, attachment) = item
            .attachment
            .ok_or_else(|| invalid("Attach the run to its start level"))?;
        let stops = run.stops(document, parameters, attachment.floor, item.size_mm[2])?;
        if run.access == Some(ShaftAccess::FloorHatches) {
            let origin = attachment
                .resolve(document, parameters)?
                .pose
                .translation_mm[2];
            let start = model::resolve_level(document, parameters, attachment.floor)?.elevation_mm;
            if (origin - start).abs() > 1e-6 {
                return Err(invalid(
                    "Set the floor offset to zero for horizontal floor hatches",
                ));
            }
        }
        let blocks = if item.template.kind == Kind::ServiceShaft {
            preset::shaft_blocks(
                item.size_mm,
                &stops,
                run.access == Some(ShaftAccess::FloorHatches),
            )
        } else {
            preset::vertical_blocks(
                item.template.kind,
                item.size_mm,
                &stops,
                run.pit_depth_mm,
                run.machine_room_height_mm,
            )
        };
        if !blocks.is_empty() {
            result.insert(item.instance, blocks);
        }
    }
    Ok(result)
}

/// A hatch cuts only its selected host floor. The opening follows the shaft's
/// XY placement and rotation, including the space occupied by the ladder.
pub type HatchOpening = (EntityId, [[f64; 2]; 4]);

pub fn floor_hatch_openings(
    document: &Document,
    parameters: &EvaluatedParameters,
    level: EntityId,
) -> Result<Vec<HatchOpening>, DocumentError> {
    let mut openings = Vec::new();
    for settings in floor_hatches(document) {
        let (_, settings) = settings?;
        let Some(run) = settings.vertical else {
            continue;
        };
        if run.skipped_levels.contains(&level) {
            continue;
        }
        let item = resolve(document, parameters, settings.symbol_instance)?
            .ok_or_else(|| invalid("Missing service shaft"))?;
        let (_, attachment) = item
            .attachment
            .ok_or_else(|| invalid("Attach the ladder to its start level"))?;
        let base = model::resolve_level(document, parameters, attachment.floor)?.elevation_mm;
        let end = model::resolve_level(document, parameters, run.end_level)?.elevation_mm;
        let z = model::resolve_level(document, parameters, level)?.elevation_mm;
        if !(base..=end).contains(&z) {
            continue;
        }
        let pose = attachment.resolve(document, parameters)?.pose;
        let [[x, y], [u, v]] = preset::shaft_aperture(item.size_mm);
        let rect = [[x, y], [u, y], [u, v], [x, v]].map(|[a, b]| {
            let [x, y, _] = pose.point([a, b, 0.]);
            [x, y]
        });
        openings.push((item.instance, rect));
    }
    Ok(openings)
}

fn floor_hatches(
    document: &Document,
) -> impl Iterator<Item = Result<(EntityId, InstanceSettings), DocumentError>> + '_ {
    document.entities().filter_map(|entity| {
        let EntityData::Extension { definition, .. } = &entity.data else {
            return None;
        };
        if definition.type_id != INSTANCE_TYPE
            || definition.data.get("vertical")?.get("access")?.as_str()? != "floor_hatches"
        {
            return None;
        }
        Some(InstanceSettings::from_definition(definition).map(|settings| (entity.id, settings)))
    })
}

/// The affected floors may change as elevations change. Treat every building
/// slab as a potential receiver, without requiring the evaluated slab solid
/// for the ladder or introducing a reverse dependency in the source.
pub(crate) fn hatch_drivers(document: &Document) -> Result<BTreeSet<EntityId>, DocumentError> {
    let mut ids = BTreeSet::new();
    for settings in floor_hatches(document) {
        let (id, settings) = settings?;
        ids.insert(id);
        ids.insert(crate::symbols::read_instance(document, settings.symbol_instance)?.instance);
    }
    if !ids.is_empty() {
        ids.extend(model::levels(document).map(|e| e.id));
    }
    Ok(ids)
}

impl super::ResolvedEquipment {
    pub fn shaft_plan(
        &self,
        document: &Document,
        parameters: &EvaluatedParameters,
        z: f64,
    ) -> Result<VerticalBlocks, DocumentError> {
        let Some(run) = &self.settings.vertical else {
            return Ok(preset::shaft_plan_blocks(self.size_mm, true, false));
        };
        let (_, attachment) = self
            .attachment
            .as_ref()
            .ok_or_else(|| invalid("Attach the ladder to its start level"))?;
        let stops = run.stops(document, parameters, attachment.floor, self.size_mm[2])?;
        let Some(&(base, served)) = stops.iter().rev().find(|(elevation, _)| *elevation <= z)
        else {
            return Ok(vec![]);
        };
        if z > base + self.size_mm[2] && stops.last().is_some_and(|(last, _)| base == *last) {
            return Ok(vec![]);
        }
        Ok(preset::shaft_plan_blocks(
            self.size_mm,
            served,
            run.access == Some(ShaftAccess::FloorHatches),
        ))
    }
}
