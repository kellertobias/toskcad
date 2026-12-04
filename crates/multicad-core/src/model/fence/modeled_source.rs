//! A modeled fence retains one exact reusable project component and its route.
use super::{MAX_FENCE_MEMBERS, ModeledFenceSection, layout_modeled_fence_route, records};
use crate::{
    commands::{Actor, CommandError, Request, Session},
    document::{Document, DocumentError, Entity, EntityData, EntityId, Link, Mutation, Placement},
    model::{
        ModelPrepared, RigidPose, WallRoute, common::revision, horizontal_route_curves,
        resolve_wall_route, source::invalid, wall_route::selected_route_curves,
    },
    sketch::{Frame, Geometry},
};
use multicad_precision::PortableMath as _;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const MODELED_FENCE_KIND: &str = "architecture.modeled_fence";
pub const MODELED_FENCE_CAPABILITY: &str = "architecture.modeled_fence.1";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModeledFenceDefinition {
    pub assembly: EntityId,
    pub component: EntityId,
    pub route: WallRoute,
    pub section: ModeledFenceSection,
}

impl ModeledFenceDefinition {
    fn inputs(&self) -> Vec<Link> {
        let mut inputs = vec![
            Link::new(self.component, "section_component"),
            Link::new(self.assembly, "fence_assembly"),
        ];
        if let WallRoute::Sketch { sketch, .. } = &self.route {
            inputs.push(Link::new(*sketch, "route_sketch"));
        }
        inputs
    }

    fn validate(&self, document: &Document) -> Result<(), DocumentError> {
        if self.assembly.is_nil()
            || self.component == self.assembly
            || !matches!(
                document.get(self.component).map(|entity| &entity.data),
                Some(EntityData::Part { .. } | EntityData::Assembly { .. })
            )
        {
            return Err(invalid(
                "Choose an existing Part or Assembly for the fence section",
            ));
        }
        self.route.validate()?;
        self.route.check_source(document)?;
        let ModeledFenceSection {
            bounds_min_mm,
            bounds_max_mm,
            base_z_mm,
        } = self.section;
        if bounds_min_mm
            .into_iter()
            .chain(bounds_max_mm)
            .chain([base_z_mm])
            .any(|value| !value.is_finite() || value.abs() > 1e9)
            || (0..3).any(|axis| bounds_max_mm[axis] <= bounds_min_mm[axis])
        {
            return Err(invalid(
                "The modeled fence section needs valid measured bounds",
            ));
        }
        Ok(())
    }

    pub fn placements(&self, document: &Document) -> Result<Vec<RigidPose>, DocumentError> {
        let Some(EntityData::Assembly { instances }) =
            document.get(self.assembly).map(|entity| &entity.data)
        else {
            return Err(invalid("The modeled fence assembly is missing"));
        };
        if !(1..=MAX_FENCE_MEMBERS).contains(&instances.len()) {
            return Err(invalid("The modeled fence needs at least one full section"));
        }
        instances
            .iter()
            .map(
                |instance| match document.get(*instance).map(|entity| &entity.data) {
                    Some(EntityData::Instance {
                        component,
                        placement,
                        placement_source: None,
                    }) if *component == self.component => RigidPose::from_placement(*placement),
                    _ => Err(invalid(
                        "The fence assembly must place its selected section directly",
                    )),
                },
            )
            .collect()
    }
}

/// Native review for one exact project revision. Last applied placements remain
/// visible if upstream geometry changes enough to require re-preview.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModeledFenceEvaluation {
    pub stale: Option<String>,
    pub fit_issues: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ModeledFenceRequest {
    pub id: EntityId,
    pub assembly: EntityId,
    pub name: String,
    pub component: EntityId,
    pub route: WallRoute,
    pub section: ModeledFenceSection,
    /// The current solved world-space curves. Drawn routes carry their own geometry.
    pub route_curves: Vec<Geometry>,
}

impl ModeledFenceRequest {
    pub fn new(
        name: impl Into<String>,
        component: EntityId,
        route: WallRoute,
        section: ModeledFenceSection,
        route_curves: Vec<Geometry>,
    ) -> Self {
        Self {
            id: EntityId::new(),
            assembly: EntityId::new(),
            name: name.into(),
            component,
            route,
            section,
            route_curves,
        }
    }
}

pub fn resolve_modeled_fence_sketch_curves(
    frame: &Frame,
    local_geometry: &[Geometry],
    selected: &[EntityId],
) -> Result<Vec<Geometry>, DocumentError> {
    horizontal_route_curves(selected_route_curves(local_geometry, selected)?, *frame)
}

pub fn modeled_fences(document: &Document) -> impl Iterator<Item = EntityId> + '_ {
    document.entities().filter_map(|entity| {
        matches!(&entity.data, EntityData::Extension { definition, .. }
            if definition.type_id == MODELED_FENCE_KIND)
        .then_some(entity.id)
    })
}

pub fn modeled_fence_for_assembly(document: &Document, assembly: EntityId) -> Option<EntityId> {
    modeled_fences(document).find(|id| {
        read_modeled_fence(document, *id).is_ok_and(|source| source.assembly == assembly)
    })
}

pub fn read_modeled_fence(
    document: &Document,
    id: EntityId,
) -> Result<ModeledFenceDefinition, DocumentError> {
    let Some(EntityData::Extension { definition, inputs }) = document.get(id).map(|e| &e.data)
    else {
        return Err(invalid("Select an existing modeled fence run"));
    };
    if definition.type_id != MODELED_FENCE_KIND
        || definition.schema_version != records::FENCE_SCHEMA
    {
        return Err(invalid("The modeled fence source version is unsupported"));
    }
    let source: ModeledFenceDefinition = serde_json::from_value(definition.data.clone())
        .map_err(|error| invalid(format!("Invalid modeled fence source: {error}")))?;
    source.validate(document)?;
    if *inputs != source.inputs() {
        return Err(invalid(
            "Modeled fence inputs must match its component, assembly and route",
        ));
    }
    Ok(source)
}

pub(super) fn validate_document(document: &Document) -> Result<(), DocumentError> {
    let mut assemblies = BTreeSet::new();
    for id in modeled_fences(document) {
        let source = read_modeled_fence(document, id)?;
        if !assemblies.insert(source.assembly) {
            return Err(invalid("Each modeled fence run needs its own assembly"));
        }
        source.placements(document)?;
    }
    Ok(())
}

pub fn prepare_modeled_fence(
    session: &Session,
    expected_revision: u64,
    actor: Actor,
    request: &ModeledFenceRequest,
) -> Result<ModelPrepared, CommandError> {
    revision(session, expected_revision)?;
    let document = session.document();
    if request.id.is_nil() || request.id == request.assembly {
        return Err(
            invalid("A modeled fence needs distinct source and assembly identities").into(),
        );
    }
    let source = ModeledFenceDefinition {
        assembly: request.assembly,
        component: request.component,
        route: request.route.clone(),
        section: request.section,
    };
    source.validate(document)?;
    let solved_curves = source.route.selected_curves(&request.route_curves)?;
    let route = resolve_wall_route(&solved_curves)?;
    let layout = layout_modeled_fence_route(&route, source.section)?;
    if layout.placements.is_empty() {
        let explanation = layout.fit_issues.first().map_or_else(
            || "Extend the route or choose a shorter modeled section".to_owned(),
            Clone::clone,
        );
        return Err(invalid(format!("No full modeled fence section fits. {explanation}")).into());
    }

    let existing = document.get(request.id);
    if existing.is_none() && document.get(source.assembly).is_some() {
        return Err(invalid("The modeled fence assembly identity is already in use").into());
    }
    let mut hierarchy = document.hierarchy().clone();
    let mut edits = Vec::new();
    let mut assembly = if existing.is_some() {
        let old_source = read_modeled_fence(document, request.id)?;
        if old_source.assembly != source.assembly {
            return Err(invalid("Editing a modeled fence must keep its assembly identity").into());
        }
        document
            .get(source.assembly)
            .cloned()
            .ok_or_else(|| invalid("The modeled fence assembly is missing"))?
    } else {
        hierarchy
            .members
            .entry(document.id())
            .or_default()
            .push(source.assembly);
        Entity {
            id: source.assembly,
            name: request.name.clone(),
            description: String::new(),
            data: EntityData::Assembly { instances: vec![] },
        }
    };
    let EntityData::Assembly { instances: old } = &assembly.data else {
        return Err(invalid("The modeled fence assembly is missing").into());
    };
    let mut instances = Vec::with_capacity(layout.placements.len());
    for (index, pose) in layout.placements.into_iter().enumerate() {
        let existing = old.get(index).and_then(|id| document.get(*id));
        let name = format!("Section {}", index + 1);
        let mut member = Entity::new(
            name,
            EntityData::Instance {
                component: source.component,
                placement: section_placement(pose),
                placement_source: None,
            },
        );
        if let Some(existing) = existing {
            member.id = existing.id;
            member.name.clone_from(&existing.name);
            member.description.clone_from(&existing.description);
        }
        instances.push(member.id);
        edits.push(upsert(existing, member));
    }
    for id in old.iter().skip(instances.len()) {
        hierarchy.hidden.remove(id);
        edits.push(Mutation::Remove(*id));
    }
    hierarchy.members.insert(assembly.id, instances.clone());
    assembly.name.clone_from(&request.name);
    assembly.data = EntityData::Assembly { instances };
    edits.push(upsert(document.get(assembly.id), assembly));
    let record = Entity {
        id: request.id,
        name: request.name.clone(),
        description: existing.map_or_else(String::new, |entity| entity.description.clone()),
        data: EntityData::Extension {
            definition: records::definition(MODELED_FENCE_KIND, &source)?,
            inputs: source.inputs(),
        },
    };
    edits.push(upsert(existing, record));
    edits.push(Mutation::SetHierarchy(hierarchy));
    Ok(ModelPrepared {
        prepared: session.prepare(Request {
            expected_revision,
            actor,
            label: if existing.is_some() {
                "Edit modeled fence"
            } else {
                "Create modeled fence"
            }
            .into(),
            edits,
        })?,
        outputs: vec![],
    })
}

fn upsert(existing: Option<&Entity>, entity: Entity) -> Mutation {
    if existing.is_some() {
        Mutation::Replace(entity)
    } else {
        Mutation::Insert(entity)
    }
}

fn section_placement(pose: RigidPose) -> Placement {
    let half_yaw = pose.rotation[1][0].portable_atan2(pose.rotation[0][0]) / 2.;
    let (sin, cos) = half_yaw.portable_sin_cos();
    Placement {
        translation_mm: pose.translation_mm,
        rotation_xyzw: [0., 0., sin, cos],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{commands::Channel, project_file};

    #[test]
    fn modeled_fence_source_round_trips_and_reuses_occurrences_when_shortened() {
        let part = Entity::new(
            "Original fence module",
            EntityData::Part {
                features: vec![],
                material: None,
                tags: BTreeSet::new(),
            },
        );
        let document = Document::new("Modeled fence source")
            .unwrap()
            .edited(&[Mutation::Insert(part.clone())])
            .unwrap();
        let mut session = Session::new(document).unwrap();
        let mut request = ModeledFenceRequest::new(
            "Fence run",
            part.id,
            WallRoute::Drawn {
                curves: vec![Geometry::Line {
                    id: EntityId::new(),
                    a: [5., 8.],
                    b: [35., 8.],
                }],
            },
            ModeledFenceSection {
                bounds_min_mm: [-2., 1., 3.],
                bounds_max_mm: [8., 4., 13.],
                base_z_mm: 6.,
            },
            vec![],
        );
        let preview = prepare_modeled_fence(
            &session,
            session.revision(),
            Actor::local(Channel::Ui),
            &request,
        )
        .unwrap();
        assert_eq!(preview.prepared.document().get(part.id), Some(&part));
        session.commit(preview.prepared).unwrap();
        let project = project_file::ProjectFile::new(session.document().clone()).unwrap();
        assert!(project.capabilities().contains(MODELED_FENCE_CAPABILITY));
        let mut bytes = vec![];
        project_file::write(&project, &mut bytes, Default::default()).unwrap();
        let mut old_reader = project_file::supported_capabilities();
        old_reader.remove(MODELED_FENCE_CAPABILITY);
        assert!(
            project_file::read(&mut bytes.as_slice(), Default::default(), &old_reader).is_err()
        );
        let opened = project_file::read(
            &mut bytes.as_slice(),
            Default::default(),
            &project_file::supported_capabilities(),
        )
        .unwrap();
        let document = &opened.project.document;
        assert_eq!(
            modeled_fence_for_assembly(document, request.assembly),
            Some(request.id)
        );
        let source = read_modeled_fence(document, request.id).unwrap();
        assert_eq!(source.component, part.id);
        assert_eq!(source.route, request.route);
        let sections = source.placements(document).unwrap();
        assert_eq!(sections.len(), 3);
        assert_eq!(sections[0].translation_mm, [7., 5.5, 3.]);
        assert_eq!(sections[2].translation_mm, [27., 5.5, 3.]);
        let Some(EntityData::Assembly {
            instances: original,
        }) = document.get(source.assembly).map(|assembly| &assembly.data)
        else {
            panic!("Missing modeled fence assembly");
        };

        let mut hierarchy = session.document().hierarchy().clone();
        hierarchy.hidden.insert(original[2]);
        session
            .apply(Request {
                expected_revision: session.revision(),
                actor: Actor::local(Channel::Ui),
                label: "Hide one fence section".into(),
                edits: vec![Mutation::SetHierarchy(hierarchy)],
            })
            .unwrap();

        let WallRoute::Drawn { curves } = &mut request.route else {
            unreachable!();
        };
        let Geometry::Line { b, .. } = &mut curves[0] else {
            unreachable!();
        };
        *b = [15., 8.];
        let edited = prepare_modeled_fence(
            &session,
            session.revision(),
            Actor::local(Channel::Ui),
            &request,
        )
        .unwrap();
        let candidate = edited.prepared.document();
        let Some(EntityData::Assembly { instances }) = candidate
            .get(source.assembly)
            .map(|assembly| &assembly.data)
        else {
            panic!("Missing edited modeled fence assembly");
        };
        assert_eq!(instances, &original[..1]);
        assert!(original[1..].iter().all(|id| candidate.get(*id).is_none()));
        assert_eq!(candidate.get(part.id), Some(&part));
        assert!(!candidate.hierarchy().hidden.contains(&original[2]));
    }
}
