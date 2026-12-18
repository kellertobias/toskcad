//! Model-space sketch. Each segment starts at the preceding endpoint.
//! An arc's third grip is an authored point on the circle, not a control polygon.
use super::{
    SketchPathSource,
    source::invalid,
    transform_math::{bounded, cross, dot},
};
use crate::{
    commands::{Actor, CommandError, Prepared, Request, Session},
    document::{Definition, Document, DocumentError, Entity, EntityData, EntityId, Link, Mutation},
    sketch::{self, CreationPlane, Frame, NewSketch, PlaneOptions},
};
use multicad_precision::PortableMath as _;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const KIND: &str = "model.spatial_sketch";
pub const CAPABILITY: &str = "model.spatial_sketch.1";
const WORKPLANE_ROLE: &str = "sketch.spatial_workplane";
pub type Point = [f64; 3];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sketch {
    pub start: Point,
    pub segments: Vec<Segment>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Segment {
    pub id: EntityId,
    pub through: Option<Point>,
    pub end: Point,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bend {
    pub center: Point,
    pub axis: Point,
    pub radians: f64,
}

fn sub(a: Point, b: Point) -> Point {
    std::array::from_fn(|i| a[i] - b[i])
}
fn norm(a: Point) -> f64 {
    dot(a, a).sqrt()
}

impl Bend {
    pub fn point(&self, start: Point, fraction: f64) -> Point {
        let (sin, cos) = (self.radians * fraction).portable_sin_cos();
        let radial = sub(start, self.center);
        let side = cross(self.axis, radial);
        std::array::from_fn(|i| self.center[i] + radial[i] * cos + side[i] * sin)
    }
}

impl Segment {
    pub fn new(through: Option<Point>, end: Point) -> Self {
        Self {
            id: EntityId::new(),
            through,
            end,
        }
    }
    /// The ordered cross product selects the arc through the middle grip,
    /// including when that arc is longer than a semicircle.
    pub fn bend(&self, start: Point) -> Result<Option<Bend>, DocumentError> {
        if !bounded(start) || !bounded(self.end) || self.through.is_some_and(|p| !bounded(p)) {
            return Err(invalid(
                "3D sketch coordinates must be finite and within ±1 billion mm",
            ));
        }
        let v = sub(self.end, start);
        if norm(v) < 1e-7 {
            return Err(invalid(
                "Choose an endpoint distinct from the previous point",
            ));
        }
        let Some(mid) = self.through else {
            return Ok(None);
        };
        let u = sub(mid, start);
        let n = cross(u, v);
        let len = norm(n);
        if len <= 1e-7 * norm(u).max(norm(v)).max(norm(sub(v, u))) {
            return Err(invalid(
                "An arc needs three distinct points away from a straight line",
            ));
        }
        let axis = n.map(|x| x / len);
        let x = cross(v, axis);
        let y = cross(axis, u);
        let center =
            std::array::from_fn(|i| start[i] + (dot(u, u) * x[i] + dot(v, v) * y[i]) / (2. * len));
        let a = sub(start, center);
        let b = sub(self.end, center);
        let radians = dot(axis, cross(a, b))
            .portable_atan2(dot(a, b))
            .rem_euclid(std::f64::consts::TAU);
        if !bounded(center) || !radians.is_finite() || radians <= 1e-9 {
            return Err(invalid("The 3D sketch arc radius is out of range"));
        }
        Ok(Some(Bend {
            center,
            axis,
            radians,
        }))
    }
}

impl Sketch {
    pub fn end(&self) -> Point {
        self.segments.last().map_or(self.start, |s| s.end)
    }
    pub fn validate(&self) -> Result<(), DocumentError> {
        if !bounded(self.start) || self.segments.len() > SketchPathSource::MAX_SEGMENTS {
            return Err(invalid(
                "Choose a finite start and up to 64 connected 3D sketch segments",
            ));
        }
        let mut ids = BTreeSet::new();
        let mut from = self.start;
        for s in &self.segments {
            if s.id.is_nil() || !ids.insert(s.id) {
                return Err(invalid("3D sketch curve identities must be distinct"));
            }
            s.bend(from)?;
            from = s.end;
        }
        Ok(())
    }
    pub fn path(&self, sketch: EntityId) -> SketchPathSource {
        SketchPathSource {
            sketch,
            curves: self.segments.iter().map(|s| s.id).collect(),
        }
    }
    pub fn selected(&self, ids: &[EntityId]) -> Result<Self, DocumentError> {
        let index = self
            .segments
            .iter()
            .position(|s| Some(&s.id) == ids.first())
            .ok_or_else(|| invalid("The first 3D path curve is missing"))?;
        let curves = self
            .segments
            .get(index..index + ids.len())
            .filter(|c| c.iter().map(|s| s.id).eq(ids.iter().copied()))
            .ok_or_else(|| invalid("Select connected 3D curves in drawing order"))?;
        Ok(Self {
            start: if index == 0 {
                self.start
            } else {
                self.segments[index - 1].end
            },
            segments: curves.to_vec(),
        })
    }
}

pub fn is_sketch(data: &EntityData) -> bool {
    matches!(data, EntityData::Extension{definition,..} if definition.type_id==KIND)
}
pub fn read(document: &Document, id: EntityId) -> Result<Sketch, DocumentError> {
    let Some(EntityData::Extension { definition, inputs }) = document.get(id).map(|e| &e.data)
    else {
        return Err(invalid("Select a 3D sketch"));
    };
    if definition.type_id != KIND || definition.schema_version != 1 || !inputs.is_empty() {
        return Err(invalid("Invalid 3D sketch source"));
    }
    let sketch: Sketch =
        serde_json::from_value(definition.data.clone()).map_err(|e| invalid(e.to_string()))?;
    sketch.validate()?;
    Ok(sketch)
}

fn path_edit(
    document: &Document,
    id: EntityId,
    name: String,
    sketch: &Sketch,
) -> Result<Mutation, DocumentError> {
    sketch.validate()?;
    let data = EntityData::Extension {
        definition: Definition {
            type_id: KIND.into(),
            schema_version: 1,
            data: serde_json::to_value(sketch).map_err(|e| invalid(e.to_string()))?,
        },
        inputs: vec![],
    };
    if let Some(existing) = document.get(id) {
        read(document, id)?;
        Ok(Mutation::Replace(Entity {
            id,
            name,
            description: existing.description.clone(),
            data,
        }))
    } else {
        let mut entity = Entity::new(name, data);
        entity.id = id;
        Ok(Mutation::Insert(entity))
    }
}

/// Replacing an existing sketch retains the entity, order and curve identities.
pub fn prepare(
    session: &Session,
    expected_revision: u64,
    actor: Actor,
    id: EntityId,
    name: String,
    sketch: &Sketch,
) -> Result<Prepared, CommandError> {
    let edit = path_edit(session.document(), id, name, sketch)?;
    let label = if matches!(edit, Mutation::Replace(_)) {
        "Edit 3D sketch"
    } else {
        "Create 3D sketch"
    };
    session.prepare_scoped(Request {
        expected_revision,
        actor,
        label: label.into(),
        edits: vec![edit],
    })
}

/// The owning 3D path of a planar sketch, independent of display names and grouping.
pub fn workplane_owner(data: &EntityData) -> Option<EntityId> {
    let EntityData::Sketch { inputs, .. } = data else {
        return None;
    };
    inputs
        .iter()
        .find(|link| link.role == WORKPLANE_ROLE && link.geometry.is_none())
        .map(|link| link.target)
}

/// Prepare a path and an editable planar profile together. The workplane stays
/// fixed in model coordinates when the path's grips are edited later.
pub fn prepare_workplane(
    session: &Session,
    expected_revision: u64,
    actor: Actor,
    id: EntityId,
    name: String,
    path: &Sketch,
    frame: Frame,
) -> Result<NewSketch, CommandError> {
    let document = session.document();
    let names: BTreeSet<_> = document
        .entities()
        .filter(|entity| workplane_owner(&entity.data) == Some(id))
        .map(|entity| entity.name.as_str())
        .collect();
    let profile = (1..)
        .map(|number| format!("{name} · Workplane {number}"))
        .find(|candidate| !names.contains(candidate.as_str()))
        .expect("an unused workplane name");
    sketch::prepare_new_with_inputs(
        session,
        Request {
            expected_revision,
            actor,
            label: "Add 3D sketch workplane".into(),
            edits: vec![path_edit(document, id, name, path)?],
        },
        &profile,
        CreationPlane::Fixed(frame),
        PlaneOptions::default(),
        vec![Link::new(id, WORKPLANE_ROLE)],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        commands::Channel, constraint_sketch::source::Source, hierarchy, project_file,
        sketch::Datum,
    };

    #[test]
    fn workplane_and_path_share_one_undo_and_reject_invalid_frames() {
        let before = Document::new("Workplanes").unwrap();
        let mut session = Session::new(before.clone()).unwrap();
        let actor = Actor::local(Channel::Ui);
        let id = EntityId::new();
        let path = Sketch {
            start: [7., 8., 9.],
            segments: vec![Segment::new(None, [20., 25., 30.])],
        };
        let frame = Frame {
            origin: path.end(),
            ..Datum::Xz.frame()
        };
        let create =
            |frame| prepare_workplane(&session, 0, actor.clone(), id, "Path".into(), &path, frame);
        assert!(
            create(Frame {
                n: [0.; 3],
                ..frame
            })
            .is_err()
        );
        assert_eq!(session.document(), &before);
        let profile = create(frame).unwrap();
        session.commit(profile.prepared).unwrap();
        assert_eq!(read(session.document(), id).unwrap(), path);
        assert_eq!(
            Source::read(session.document(), profile.sketch).unwrap().1,
            frame
        );
        session.undo(1, actor.clone()).unwrap();
        assert_eq!(session.document(), &before);
        session.redo(2, actor).unwrap();
        assert_eq!(
            workplane_owner(&session.document().get(profile.sketch).unwrap().data),
            Some(id)
        );
    }

    #[test]
    fn workplane_owner_survives_profile_edits_path_updates_and_save_reopen() {
        let mut session = Session::new(Document::new("Path and profiles").unwrap()).unwrap();
        let actor = Actor::local(Channel::Ui);
        let id = EntityId::new();
        let mut path = Sketch {
            start: [0.; 3],
            segments: vec![Segment::new(None, [1., 2., 3.])],
        };
        let first = prepare_workplane(
            &session,
            0,
            actor.clone(),
            id,
            "Path".into(),
            &path,
            Datum::Xy.frame(),
        )
        .unwrap();
        session.commit(first.prepared).unwrap();
        let mut source = Source::read(session.document(), first.sketch).unwrap().0;
        source.add_rectangle([1., 2.], [6., 8.]).unwrap();
        session
            .apply(Request {
                expected_revision: 1,
                actor: actor.clone(),
                label: "Draw rectangle".into(),
                edits: source.replace(session.document(), first.sketch).unwrap(),
            })
            .unwrap();
        path.segments[0].end = [5., 6., 7.];
        let second = prepare_workplane(
            &session,
            2,
            actor,
            id,
            "Renamed".into(),
            &path,
            Datum::Yz.frame(),
        )
        .unwrap();
        session.commit(second.prepared).unwrap();

        let file = project_file::ProjectFile::new(session.document().clone()).unwrap();
        let mut bytes = vec![];
        project_file::write(&file, &mut bytes, Default::default()).unwrap();
        let doc = project_file::read(
            &mut bytes.as_slice(),
            Default::default(),
            &project_file::supported_capabilities(),
        )
        .unwrap()
        .project
        .document;
        assert_eq!(read(&doc, id).unwrap(), path);
        assert_eq!(Source::read(&doc, first.sketch).unwrap().0, source);
        for profile in [first.sketch, second.sketch] {
            assert_eq!(workplane_owner(&doc.get(profile).unwrap().data), Some(id));
        }
        let reopened = Session::new(doc).unwrap();
        let plan = hierarchy::deletion_plan(&reopened, id).unwrap();
        assert_eq!(
            plan.removed,
            BTreeSet::from([id, first.sketch, second.sketch])
        );
        assert!(
            !hierarchy::deletion_plan(&reopened, first.sketch)
                .unwrap()
                .removed
                .contains(&id)
        );
    }

    #[test]
    fn arc_orientation_and_identity_survive_a_change_of_plane() {
        let arc = Segment::new(Some([0., 0., 1.]), [0., -1., 0.]);
        let start = [0., 0., -1.];
        let bend = arc.bend(start).unwrap().unwrap();
        assert!(bend.radians > std::f64::consts::PI);
        assert!(norm(sub(bend.point(start, 2. / 3.), arc.through.unwrap())) < 1e-8);
        let line = Segment::new(None, [3., -1., 0.]);
        let sketch = Sketch {
            start,
            segments: vec![arc.clone(), line.clone()],
        };
        assert_eq!(sketch.selected(&[line.id]).unwrap().start, arc.end);
        assert!(sketch.selected(&[line.id, arc.id]).is_err());
        assert!(
            Segment::new(Some([0.; 3]), [0., 0., 1.])
                .bend(start)
                .is_err()
        );
    }
}
