//! Saved, occurrence-level force studies. Rigid links transmit load, while
//! an assembly marked as one part additionally suppresses internal bending.
use super::{
    BodyResult, BodyStudy, ConnectionCheck, GRAVITY_M_S2, body::validate_source, positive,
};
use crate::{
    commands::{Actor, Channel, Request, Session},
    document::{Definition, Document, Entity, EntityData, EntityId, Link, Mutation},
    hierarchy::{self, HierarchyError},
    model::{AssemblyEvaluationInfo, MAX_ASSEMBLY_LEAVES, OccurrencePath},
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

const TYPE: &str = "simulation.body_force_study";

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ForceInput {
    pub mass_kg: Option<f64>,
    pub density_kg_m3: Option<f64>,
    /// Additional force applied in world axes, independent of acceleration.
    pub force_n: [f64; 3],
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DisplacementScale {
    pub palette: DisplacementPalette,
    /// None uses zero through the maximum calculated displacement.
    pub range_mm: Option<[f64; 2]>,
}

impl DisplacementScale {
    pub fn valid_range([low, high]: [f64; 2]) -> bool {
        low.is_finite() && high.is_finite() && low >= 0. && high > low
    }

    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DisplacementPalette {
    #[default]
    Spectrum,
    Viridis,
    Inferno,
    Grayscale,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ForceStudy {
    #[serde(default, skip_serializing_if = "DisplacementScale::is_default")]
    pub displacement_scale: DisplacementScale,
    /// None denotes the implicit project assembly, including loose parts.
    pub scope: Option<EntityId>,
    pub acceleration_m_s2: [f64; 3],
    pub fallback_modulus_mpa: f64,
    /// None selects the edge with the largest outward moment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub support_edge: Option<super::SupportEdge>,
    pub fixed: BTreeSet<OccurrencePath>,
    pub rigid_links: Vec<[OccurrencePath; 2]>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub connections: Vec<ConnectionCheck>,
    /// Use the document identity for the implicit project assembly.
    pub one_part: BTreeSet<EntityId>,
    #[serde(with = "input_rows")]
    pub inputs: BTreeMap<OccurrencePath, ForceInput>,
}

impl Default for ForceStudy {
    fn default() -> Self {
        Self {
            scope: None,
            acceleration_m_s2: [0., 0., -GRAVITY_M_S2],
            displacement_scale: DisplacementScale::default(),
            fallback_modulus_mpa: 10_000.,
            support_edge: None,
            fixed: BTreeSet::new(),
            rigid_links: vec![],
            connections: vec![],
            one_part: BTreeSet::new(),
            inputs: BTreeMap::new(),
        }
    }
}

// JSON object keys cannot represent structured occurrence paths.
mod input_rows {
    use super::*;
    pub fn serialize<S: serde::Serializer>(
        inputs: &BTreeMap<OccurrencePath, ForceInput>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(inputs)
    }
    pub fn deserialize<'de, D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> Result<BTreeMap<OccurrencePath, ForceInput>, D::Error> {
        let rows = Vec::<(OccurrencePath, ForceInput)>::deserialize(deserializer)?;
        let mut inputs = BTreeMap::new();
        for (path, input) in rows {
            if inputs.insert(path, input).is_some() {
                return Err(serde::de::Error::custom("Duplicate force input"));
            }
        }
        Ok(inputs)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForceScope {
    pub id: Option<EntityId>,
    pub name: String,
    pub paths: Vec<OccurrencePath>,
}

#[derive(Debug)]
pub struct ForceResult {
    // Connection checks may be edited without changing the solved loads.
    pub(super) source: Box<ForceStudy>,
    pub body: BodyResult,
    /// Only merged sets. Explicit links do not make a single body.
    pub groups: Vec<Vec<OccurrencePath>>,
    pub fixed: BTreeSet<OccurrencePath>,
    pub unsupported: BTreeSet<OccurrencePath>,
}

fn assembly_of(doc: &Document, id: EntityId) -> Option<EntityId> {
    let component = match doc.get(id)?.data {
        EntityData::Instance { component, .. } => component,
        _ => id,
    };
    matches!(doc.get(component)?.data, EntityData::Assembly { .. }).then_some(component)
}

/// Map each scope to indices in the current physical leaf receipt. Walk
/// placement identities, so a group containing a copy cannot pull in its
/// siblings through their shared Part definition. Hidden members still weigh.
fn members(
    doc: &Document,
    info: &AssemblyEvaluationInfo,
) -> Result<BTreeMap<EntityId, Vec<usize>>, String> {
    validate_source(doc, info)?;
    let index = hierarchy::Index::new(doc).map_err(|e| e.to_string())?;
    let mut scopes = BTreeMap::<EntityId, Vec<usize>>::new();
    for (i, leaf) in info.leaves.iter().enumerate() {
        let path = &leaf.path;
        let mut pending: Vec<_> = std::iter::once(path.root)
            .chain(path.members.iter().copied())
            .collect();
        let mut seen = BTreeSet::new();
        while let Some(id) = pending.pop() {
            if !seen.insert(id) {
                continue;
            }
            if let Some(assembly) = assembly_of(doc, id) {
                scopes.entry(id).or_default().push(i);
                pending.push(assembly);
            } else if matches!(doc.get(id).map(|e| &e.data), Some(EntityData::Group {})) {
                scopes.entry(id).or_default().push(i);
            }
            match index.parent(id) {
                Ok(parent) => pending.extend(parent),
                Err(HierarchyError::AmbiguousOwner { parents, .. }) => pending.extend(parents),
                Err(error) => return Err(error.to_string()),
            }
        }
    }
    scopes.insert(doc.id(), (0..info.leaves.len()).collect());
    Ok(scopes)
}

pub fn force_scopes(
    doc: &Document,
    info: &AssemblyEvaluationInfo,
) -> Result<Vec<ForceScope>, String> {
    let mut scopes = vec![];
    for (id, indices) in members(doc, info)? {
        let name = doc.get(id).map_or("Project assembly", |e| e.name.as_str());
        scopes.push(ForceScope {
            id: (id != doc.id()).then_some(id),
            name: name.into(),
            paths: indices
                .into_iter()
                .map(|i| info.leaves[i].path.clone())
                .collect(),
        });
    }
    scopes.sort_by(|a, b| (a.id.is_some(), &a.name).cmp(&(b.id.is_some(), &b.name)));
    // A definition and its sole placement can start with the same name and
    // membership. They remain distinct if another copy is added or deleted.
    for repeated in scopes[1..]
        .chunk_by_mut(|a, b| a.name == b.name)
        .filter(|s| s.len() > 1)
    {
        let mut counts = BTreeMap::new();
        for scope in repeated {
            let kind = match scope.id.and_then(|id| doc.get(id)).map(|e| &e.data) {
                Some(EntityData::Assembly { .. }) => "definition",
                Some(EntityData::Instance { .. }) => "placement",
                _ => "group",
            };
            let n = counts.entry(kind).or_insert(0);
            *n += 1;
            scope.name.push_str(&format!(" ({kind})"));
            if *n > 1 {
                scope.name.push_str(&format!(" · {n}"));
            }
        }
    }
    Ok(scopes)
}

struct Layout {
    indices: Vec<usize>,
    groups: Vec<Vec<OccurrencePath>>,
    fixed: BTreeSet<OccurrencePath>,
    unsupported: BTreeSet<OccurrencePath>,
}

pub(super) fn connected(edges: &[Vec<usize>], indices: &[usize]) -> Vec<Vec<usize>> {
    let mut seen = vec![false; edges.len()];
    let mut sets = vec![];
    for &start in indices {
        if seen[start] {
            continue;
        }
        let mut set = vec![];
        let mut queue = vec![start];
        while let Some(i) = queue.pop() {
            if !seen[i] {
                seen[i] = true;
                set.push(i);
                queue.extend(&edges[i]);
            }
        }
        sets.push(set);
    }
    sets
}

impl ForceStudy {
    fn marked(&self) -> impl Iterator<Item = &OccurrencePath> {
        self.fixed
            .iter()
            .chain(self.inputs.keys())
            .chain(self.rigid_links.iter().flatten())
            .chain(self.connections.iter().flat_map(|check| &check.markers))
    }

    fn validate(&self) -> Result<(), String> {
        if self
            .displacement_scale
            .range_mm
            .is_some_and(|r| !DisplacementScale::valid_range(r))
        {
            return Err("Use a nonnegative minimum and a larger maximum.".into());
        }
        if !positive(self.fallback_modulus_mpa)
            || !self.acceleration_m_s2.iter().all(|v| v.is_finite())
        {
            return Err("Enter a positive elastic modulus and finite acceleration.".into());
        }
        if self.fixed.len() > MAX_ASSEMBLY_LEAVES
            || self.inputs.len() > MAX_ASSEMBLY_LEAVES
            || self.rigid_links.len() > MAX_ASSEMBLY_LEAVES
            || self.connections.len() > MAX_ASSEMBLY_LEAVES
            || self
                .connections
                .iter()
                .map(|check| check.markers.len())
                .sum::<usize>()
                > MAX_ASSEMBLY_LEAVES
            || self.one_part.len() > MAX_ASSEMBLY_LEAVES
            || self.marked().any(|p| {
                p.root.is_nil() || p.members.len() > 32 || p.members.iter().any(EntityId::is_nil)
            })
            || self
                .scope
                .iter()
                .chain(&self.one_part)
                .any(EntityId::is_nil)
        {
            return Err("Invalid or oversized force study.".into());
        }
        for input in self.inputs.values() {
            if input.mass_kg.is_some() && input.density_kg_m3.is_some()
                || input
                    .mass_kg
                    .or(input.density_kg_m3)
                    .is_some_and(|v| !positive(v))
                || !input.force_n.iter().all(|v| v.is_finite())
            {
                return Err(
                    "Use either a positive mass or a positive density and enter finite forces."
                        .into(),
                );
            }
        }
        let mut seen = BTreeSet::new();
        for [a, b] in &self.rigid_links {
            if a == b || !seen.insert((a.min(b), a.max(b))) {
                return Err("Each rigid link needs a distinct pair of parts.".into());
            }
        }
        let mut checked = BTreeSet::new();
        let mut markers = BTreeSet::new();
        for connection in &self.connections {
            connection.validate()?;
            if connection.markers.iter().any(|path| !markers.insert(path)) {
                return Err("Assign each part to only one connection for coloring.".into());
            }
            let [a, b] = &connection.link;
            let key = (a.min(b), a.max(b));
            if !seen.contains(&key) {
                return Err("Choose a rigid link for the connection check.".into());
            }
            if !checked.insert(key) {
                return Err("Use one connection check per rigid link.".into());
            }
        }
        Ok(())
    }

    fn layout(&self, doc: &Document, info: &AssemblyEvaluationInfo) -> Result<Layout, String> {
        self.validate()?;
        let scopes = members(doc, info)?;
        let indices = scopes
            .get(&self.scope.unwrap_or(doc.id()))
            .ok_or("Choose a current assembly or group.")?;
        let path = |i: usize| &info.leaves[i].path;
        let selected: BTreeMap<_, _> = indices.iter().map(|&i| (path(i), i)).collect();
        if self.marked().any(|p| !selected.contains_key(p)) {
            return Err(
                "A force input, support, link or marker is outside the study scope.".into(),
            );
        }

        let mut parameters = None;
        for check in &self.connections {
            if let super::ConnectionKind::Library { install } = check.kind {
                if parameters.is_none() {
                    parameters = Some(crate::parameters::evaluate(doc).map_err(|e| e.to_string())?);
                }
                install.verify(doc, parameters.as_ref().unwrap(), info, check)?;
            }
        }

        let mut edges = vec![Vec::new(); info.leaves.len()];
        for &id in &self.one_part {
            let entries = scopes
                .get(&id)
                .ok_or("A one-part assembly is no longer available.")?;
            let mut first = BTreeMap::new();
            for &i in entries {
                let p = path(i);
                if !selected.contains_key(p) {
                    return Err("Choose one-part assemblies within the study scope.".into());
                }
                // A reused definition behaves as one part per placement.
                // Keep separate placement prefixes even for nested copies.
                let key = std::iter::once(p.root)
                    .chain(p.members.iter().copied())
                    .position(|node| node == id || assembly_of(doc, node) == Some(id))
                    .map(|depth| (p.root, &p.members[..depth]));
                let other = *first.entry(key).or_insert(i);
                if other != i {
                    edges[i].push(other);
                    edges[other].push(i);
                }
            }
        }

        let mut fixed = self.fixed.clone();
        let mut groups = vec![];
        for set in connected(&edges, indices)
            .into_iter()
            .filter(|s| s.len() > 1)
        {
            let group: Vec<_> = set.iter().map(|&i| path(i).clone()).collect();
            if group.iter().any(|p| fixed.contains(p)) {
                fixed.extend(group.iter().cloned());
            }
            groups.push(group);
        }
        for [a, b] in &self.rigid_links {
            let (i, j) = (selected[a], selected[b]);
            edges[i].push(j);
            edges[j].push(i);
        }
        let mut unsupported = BTreeSet::new();
        for set in connected(&edges, indices) {
            if !set.iter().any(|&i| fixed.contains(path(i))) {
                unsupported.extend(set.into_iter().map(|i| path(i).clone()));
            }
        }
        Ok(Layout {
            indices: indices.clone(),
            groups,
            fixed,
            unsupported,
        })
    }

    pub fn solve(
        &self,
        doc: &Document,
        info: &AssemblyEvaluationInfo,
        volume_mm3: impl Fn(EntityId) -> Option<f64>,
    ) -> Result<ForceResult, String> {
        let Layout {
            indices,
            groups,
            fixed,
            unsupported,
        } = self.layout(doc, info)?;
        let study = BodyStudy {
            acceleration_m_s2: self.acceleration_m_s2,
            fixed: fixed.clone(),
        };
        let body = study.calculate(
            doc,
            indices.into_iter().map(|i| &info.leaves[i]),
            volume_mm3,
            &self.inputs,
            &unsupported,
        )?;
        Ok(ForceResult {
            source: Box::new(self.clone()),
            body,
            groups,
            fixed,
            unsupported,
        })
    }
}

// Keep the implicit project assembly out of entity links. Scope membership
// is live, while marked occurrences are pinned by every element of their path.
fn links(study: &ForceStudy, project: EntityId) -> Vec<Link> {
    let ids = study
        .scope
        .iter()
        .chain(&study.one_part)
        .chain(
            study
                .marked()
                .flat_map(|p| std::iter::once(&p.root).chain(&p.members)),
        )
        .copied()
        .filter(|id| *id != project)
        .collect::<BTreeSet<_>>();
    ids.into_iter()
        .map(|id| Link::new(id, "study/member"))
        .collect()
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    project: EntityId,
    study: ForceStudy,
}

pub fn force_study(entity: &Entity) -> Option<ForceStudy> {
    let EntityData::Extension { definition, inputs } = &entity.data else {
        return None;
    };
    if definition.type_id != TYPE || definition.schema_version != 1 {
        return None;
    }
    let saved: Saved = serde_json::from_value(definition.data.clone()).ok()?;
    saved.study.validate().ok()?;
    (links(&saved.study, saved.project) == *inputs).then_some(saved.study)
}

pub fn save_force_study(
    session: &mut Session,
    info: &AssemblyEvaluationInfo,
    study: &ForceStudy,
    name: &str,
    id: Option<EntityId>,
) -> Result<EntityId, String> {
    let document = session.document();
    study.layout(document, info)?;
    let saved = Saved {
        project: document.id(),
        study: study.clone(),
    };
    let data = EntityData::Extension {
        definition: Definition {
            type_id: TYPE.into(),
            schema_version: 1,
            data: serde_json::to_value(&saved).map_err(|e| e.to_string())?,
        },
        inputs: links(study, saved.project),
    };
    let (id, edit) = match id {
        Some(id) => {
            let mut entity = document
                .get(id)
                .filter(|e| force_study(e).is_some())
                .ok_or("Choose a supported saved force study.")?
                .clone();
            entity.name = name.trim().into();
            entity.data = data;
            (id, Mutation::Replace(entity))
        }
        None => {
            let entity = Entity::new(name.trim(), data);
            (entity.id, Mutation::Insert(entity))
        }
    };
    session
        .apply(Request {
            expected_revision: session.revision(),
            actor: Actor::local(Channel::Ui),
            label: "Save force study".into(),
            edits: vec![edit],
        })
        .map_err(|e| e.to_string())?;
    Ok(id)
}

#[cfg(test)]
mod tests;
