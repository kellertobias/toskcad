//! Project-wide ground elevations in world millimetres. An absent ground
//! differs from an explicitly authored, flat ground at the origin.
use super::{
    common::{error, revision},
    source::invalid,
};
use crate::{
    commands::{Actor, CommandError, Prepared, Request, Session},
    document::{Definition, Document, DocumentError, Entity, EntityData, EntityId, Mutation},
};
use serde::{Deserialize, Serialize};

pub const GROUND_KIND: &str = "architecture.ground";
pub const GROUND_CAPABILITY: &str = "architecture.ground.1";
pub const MAX_GRADE_PATCHES: usize = 256;
const MAX_COORDINATE_MM: f64 = 1e7;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GradePatch {
    pub center_mm: [f64; 2],
    /// Half the full footprint dimensions, including the surrounding ramps.
    pub half_size_mm: [f64; 2],
    /// Vertical offset of the flat centre from the project ground elevation.
    pub rise_mm: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroundDefinition {
    pub elevation_mm: f64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub patches: Vec<GradePatch>,
}

impl GroundDefinition {
    pub fn validate(&self) -> Result<(), DocumentError> {
        if !self.elevation_mm.is_finite() || self.elevation_mm.abs() > MAX_COORDINATE_MM {
            return Err(invalid("Ground elevation must be within ±10,000,000 mm"));
        }
        if self.patches.len() > MAX_GRADE_PATCHES {
            return Err(invalid(format!(
                "Ground supports up to {MAX_GRADE_PATCHES} grade patches"
            )));
        }
        for (index, patch) in self.patches.iter().enumerate() {
            if patch.rise_mm == 0.
                || !patch.rise_mm.is_finite()
                || (self.elevation_mm + patch.rise_mm).abs() > MAX_COORDINATE_MM
            {
                return Err(invalid(
                    "Raise or lower the patch to an elevation within ±10,000,000 mm",
                ));
            }
            for (center, half) in patch.center_mm.into_iter().zip(patch.half_size_mm) {
                if !center.is_finite()
                    || !half.is_finite()
                    || half <= 0.
                    || center.abs() + half > MAX_COORDINATE_MM
                {
                    return Err(invalid(
                        "Grade patches need positive dimensions and must fit within ±10,000,000 mm",
                    ));
                }
            }
            // Touching outer edges are unambiguous: both have zero rise.
            if self.patches[..index].iter().any(|other| {
                (0..2).all(|axis| {
                    (patch.center_mm[axis] - other.center_mm[axis]).abs()
                        < patch.half_size_mm[axis] + other.half_size_mm[axis]
                })
            }) {
                return Err(invalid(
                    "Grade patches must not overlap, including their ramps",
                ));
            }
        }
        Ok(())
    }

    /// The inner half of each axis is level. The outer half interpolates
    /// linearly to the base elevation, with four planar ramp faces.
    pub fn height_at(&self, xy: [f64; 2]) -> f64 {
        for patch in &self.patches {
            let distance = |i: usize| (xy[i] - patch.center_mm[i]).abs() / patch.half_size_mm[i];
            let radius = distance(0).max(distance(1));
            if radius < 1. {
                return self.elevation_mm + patch.rise_mm * (2. * (1. - radius)).min(1.);
            }
        }
        self.elevation_mm
    }

    fn data(&self) -> Result<EntityData, DocumentError> {
        self.validate()?;
        Ok(EntityData::Extension {
            definition: Definition {
                type_id: GROUND_KIND.into(),
                schema_version: 1,
                data: serde_json::to_value(self).map_err(|e| invalid(e.to_string()))?,
            },
            inputs: vec![],
        })
    }
}

pub fn ground(document: &Document) -> Result<Option<(EntityId, GroundDefinition)>, DocumentError> {
    let mut records = document.entities().filter_map(|entity| match &entity.data {
        EntityData::Extension { definition, inputs } if definition.type_id == GROUND_KIND => {
            Some((entity.id, definition, inputs))
        }
        _ => None,
    });
    let Some((id, definition, inputs)) = records.next() else {
        return Ok(None);
    };
    if records.next().is_some() {
        return Err(invalid("A project can have only one ground"));
    }
    if definition.schema_version != 1 || !inputs.is_empty() {
        return Err(invalid(
            "Expected architecture.ground schema 1 with no input links",
        ));
    }
    let source: GroundDefinition = serde_json::from_value(definition.data.clone())
        .map_err(|e| invalid(format!("Invalid ground definition: {e}")))?;
    source.validate()?;
    Ok(Some((id, source)))
}

pub(super) fn validate_document(document: &Document) -> Result<(), DocumentError> {
    ground(document).map(drop)
}

/// Create or edit one project ground, or remove it by passing None. Ground
/// belongs to the project even while a modelling group is active.
pub fn prepare_ground(
    session: &Session,
    expected_revision: u64,
    actor: Actor,
    source: Option<&GroundDefinition>,
) -> Result<Prepared, CommandError> {
    revision(session, expected_revision)?;
    let document = session.document();
    let (label, edit) = match (ground(document)?, source) {
        (None, None) => return Err(error("This project has no ground to remove")),
        (Some((id, _)), None) => ("Remove ground", Mutation::Remove(id)),
        (None, Some(source)) => (
            "Create ground",
            Mutation::Insert(Entity::new("Ground", source.data()?)),
        ),
        (Some((id, _)), Some(source)) => {
            let mut entity = document
                .get(id)
                .cloned()
                .ok_or(DocumentError::Missing(id))?;
            entity.data = source.data()?;
            ("Edit ground", Mutation::Replace(entity))
        }
    };
    session.prepare(Request {
        expected_revision,
        actor,
        label: label.into(),
        edits: vec![edit],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        commands::{Channel, ErrorCode},
        document::Link,
        project_file::{self, ProjectFile},
    };

    fn sample() -> GroundDefinition {
        let raised = GradePatch {
            center_mm: [100., -50.],
            half_size_mm: [40., 20.],
            rise_mm: 80.,
        };
        GroundDefinition {
            elevation_mm: -10.,
            patches: vec![
                raised,
                GradePatch {
                    center_mm: [180., -50.],
                    rise_mm: -60.,
                    ..raised
                },
            ],
        }
    }

    #[test]
    fn level_centres_and_signed_ramps_return_to_the_same_boundary() {
        let ground = sample();
        ground.validate().unwrap();
        assert_eq!(ground.height_at([100., -50.]), 70.);
        assert_eq!(ground.height_at([80., -40.]), 70.);
        assert_eq!(ground.height_at([130., -65.]), 30.);
        assert_eq!(ground.height_at([140., -50.]), -10.);
        assert_eq!(ground.height_at([180., -35.]), -40.);
        assert_eq!(ground.height_at([180., -50.]), -70.);
        assert_eq!(ground.height_at([180., 0.]), -10.);
    }

    #[test]
    fn one_ground_round_trips_edits_in_place_and_can_be_removed_and_restored() {
        let mut session = Session::new(Document::new("Site").unwrap()).unwrap();
        let actor = || Actor::local(Channel::Ui);
        assert!(ground(session.document()).unwrap().is_none());
        assert!(prepare_ground(&session, 0, actor(), None).is_err());
        let flat = GroundDefinition::default();
        let create = prepare_ground(&session, 0, actor(), Some(&flat)).unwrap();
        let (id, value) = ground(create.document()).unwrap().unwrap();
        assert_eq!(value, flat);
        assert!(ground(session.document()).unwrap().is_none());
        session.commit(create).unwrap();
        assert!(
            matches!(prepare_ground(&session, 0, actor(), Some(&sample())),
            Err(e) if e.code == ErrorCode::StaleRevision)
        );
        let edit = prepare_ground(&session, session.revision(), actor(), Some(&sample())).unwrap();
        session.commit(edit).unwrap();
        let project = ProjectFile::new(session.document().clone()).unwrap();
        assert!(project.capabilities().contains(GROUND_CAPABILITY));
        let supported = project_file::supported_capabilities();
        let mut legacy = supported.clone();
        legacy.remove(GROUND_CAPABILITY);
        let mut bytes = vec![];
        project_file::write(&project, &mut bytes, Default::default()).unwrap();
        assert!(project_file::read(&mut bytes.as_slice(), Default::default(), &legacy).is_err());
        let reopened =
            project_file::read(&mut bytes.as_slice(), Default::default(), &supported).unwrap();
        assert_eq!(
            ground(&reopened.project.document).unwrap(),
            Some((id, sample()))
        );
        let remove = prepare_ground(&session, session.revision(), actor(), None).unwrap();
        session.commit(remove).unwrap();
        let empty = ProjectFile::new(session.document().clone()).unwrap();
        assert!(!empty.capabilities().contains(GROUND_CAPABILITY));
        session.undo(session.revision(), actor()).unwrap();
        assert_eq!(ground(session.document()).unwrap(), Some((id, sample())));
        session.redo(session.revision(), actor()).unwrap();
        assert!(ground(session.document()).unwrap().is_none());
    }

    #[test]
    fn invalid_patches_never_enter_a_transaction() {
        let session = Session::new(Document::new("Site").unwrap()).unwrap();
        let mut source = sample();
        source.patches[1].center_mm[0] -= 1.;
        assert!(prepare_ground(&session, 0, Actor::local(Channel::Ui), Some(&source)).is_err());
        assert_eq!(session.revision(), 0);
        for bad in [0., -1., f64::INFINITY, f64::NAN] {
            let mut source = sample();
            source.patches[0].half_size_mm[1] = bad;
            assert!(source.validate().is_err());
        }
        let mut source = sample();
        source.patches[0].rise_mm = f64::NAN;
        assert!(source.validate().is_err());
        source = sample();
        source.elevation_mm = MAX_COORDINATE_MM;
        assert!(source.validate().is_err());
    }

    #[test]
    fn document_validation_rejects_duplicate_and_malformed_ground_records() {
        let mut document = Document::new("Site").unwrap();
        let entity = Entity::new("Ground", sample().data().unwrap());
        document.insert(entity.clone()).unwrap();
        assert!(
            document
                .insert(Entity::new("Duplicate", sample().data().unwrap()))
                .is_err()
        );
        let malformed = |edit: fn(&mut Definition, &mut Vec<Link>)| {
            let mut record = entity.clone();
            let EntityData::Extension { definition, inputs } = &mut record.data else {
                unreachable!()
            };
            edit(definition, inputs);
            assert!(document.edited(&[Mutation::Replace(record)]).is_err());
        };
        malformed(|definition, _| definition.schema_version += 1);
        malformed(|_, inputs| inputs.push(Link::new(EntityId::new(), "unexpected")));
        malformed(|definition, _| definition.data["elevation_mm"] = serde_json::Value::Null);
        malformed(|definition, _| definition.data["unknown"] = true.into());
    }
}
