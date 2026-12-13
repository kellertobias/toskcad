//! Model-space sketch. Each segment starts at the preceding endpoint.
//! An arc's third grip is an authored point on the circle, not a control polygon.
use super::{
    SketchPathSource,
    source::invalid,
    transform_math::{bounded, cross, dot},
};
use crate::{
    commands::{Actor, CommandError, Prepared, Request, Session},
    document::{Definition, Document, DocumentError, Entity, EntityData, EntityId, Mutation},
};
use multicad_precision::PortableMath as _;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const KIND: &str = "model.spatial_sketch";
pub const CAPABILITY: &str = "model.spatial_sketch.1";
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

/// Replacing an existing sketch retains the entity, order and curve identities.
pub fn prepare(
    session: &Session,
    expected_revision: u64,
    actor: Actor,
    id: EntityId,
    name: String,
    sketch: &Sketch,
) -> Result<Prepared, CommandError> {
    sketch.validate()?;
    let data = EntityData::Extension {
        definition: Definition {
            type_id: KIND.into(),
            schema_version: 1,
            data: serde_json::to_value(sketch).map_err(|e| invalid(e.to_string()))?,
        },
        inputs: vec![],
    };
    let mut entity = Entity::new(name, data);
    entity.id = id;
    let (label, edit) = if session.document().get(id).is_some() {
        read(session.document(), id)?;
        ("Edit 3D sketch", Mutation::Replace(entity))
    } else {
        ("Create 3D sketch", Mutation::Insert(entity))
    };
    session.prepare_scoped(Request {
        expected_revision,
        actor,
        label: label.into(),
        edits: vec![edit],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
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
