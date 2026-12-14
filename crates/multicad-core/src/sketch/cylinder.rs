//! A cylindrical sketch uses signed arc length and axial distance, both in mm.
//! Its datum stores the radial direction at the middle of the picked side.
//! The support link, not a display mesh, determines its live dimensions.
use super::*;
use crate::{
    constraint_sketch::source::Source,
    model::{ResolvedPrimitive, read_primitive},
    parameters::EvaluatedParameters,
};
use std::f64::consts::PI;

pub const ROLE: &str = "sketch.cylinder";
pub const CAPABILITY: &str = "sketch.cylinder.1";

pub fn support(doc: &Document, id: EntityId) -> Option<&Link> {
    let EntityData::Sketch { inputs, .. } = &doc.get(id)?.data else {
        return None;
    };
    inputs.iter().find(|l| l.role == ROLE)
}

#[derive(Clone, Copy, Debug)]
pub struct Cylinder {
    pub frame: Frame,
    pub radius: f64,
    pub height: f64,
}

fn primitive(
    parameters: &EvaluatedParameters,
    feature: EntityId,
) -> Result<(Frame, f64, f64), DocumentError> {
    let doc = &parameters.document;
    if !matches!(
        doc.get(feature).map(|e| &e.data),
        Some(EntityData::Feature {
            suppressed: false,
            ..
        })
    ) {
        return Err(invalid("The sketch cylinder is missing or suppressed"));
    }
    let ResolvedPrimitive::Cylinder {
        frame,
        radius_mm,
        height_mm,
    } = read_primitive(doc, feature)?
        .parameters
        .resolve(parameters)?
    else {
        return Err(invalid("Select the side of a cylinder primitive"));
    };
    Ok((frame, radius_mm, height_mm))
}

impl Cylinder {
    fn new(
        (base, radius, height): (Frame, f64, f64),
        normal: [f64; 3],
    ) -> Result<Self, DocumentError> {
        let axial = dot(base.n, normal);
        let radial = std::array::from_fn(|i| normal[i] - base.n[i] * axial);
        let length = dot(radial, radial).sqrt();
        if !length.is_finite() || length < 1e-10 {
            return Err(invalid("Choose a point on the curved cylinder side"));
        }
        let n = radial.map(|x| x / length);
        let frame = Frame {
            origin: std::array::from_fn(|i| {
                base.origin[i] + n[i] * radius + base.n[i] * height / 2.
            }),
            u: cross(base.n, n),
            v: base.n,
            n,
        };
        validate_frame(frame)?;
        Ok(Self {
            frame,
            radius,
            height,
        })
    }
    pub fn read(
        parameters: &EvaluatedParameters,
        id: EntityId,
    ) -> Result<Option<Self>, DocumentError> {
        let doc = &parameters.document;
        let Some(link) = support(doc, id) else {
            return Ok(None);
        };
        let EntityData::Sketch { plane, inputs, .. } = &doc.get(id).unwrap().data else {
            unreachable!()
        };
        if inputs.iter().filter(|l| l.role == ROLE).count() != 1
            || link.geometry.as_ref().is_none_or(|g| {
                g.kind != TopologyKind::Face
                    || g.attachment.is_some()
                    || !g.origins.iter().any(|o| o.source == link.target)
            })
        {
            return Err(invalid("Invalid cylinder support reference"));
        }
        let Some(EntityData::Plane {
            normal,
            anchor: None,
            ..
        }) = doc.get(*plane).map(|e| &e.data)
        else {
            return Err(invalid("Missing cylinder sketch datum"));
        };
        Self::new(primitive(parameters, link.target)?, *normal).map(Some)
    }
    pub fn point(self, [u, v]: [f64; 2]) -> [f64; 3] {
        let (s, c) = (u / self.radius).portable_sin_cos();
        let tangent = self.frame.point([self.radius * s, v]);
        std::array::from_fn(|i| tangent[i] + self.radius * (c - 1.) * self.frame.n[i])
    }
    pub fn contains(self, [u, v]: [f64; 2]) -> bool {
        u.abs() < PI * self.radius && v.abs() <= self.height / 2. + 1e-8
    }
    /// First intersection with the visible side, never a point through the back.
    pub fn intersect(self, origin: [f64; 3], direction: [f64; 3]) -> Option<[f64; 2]> {
        let f = self.frame;
        let d = std::array::from_fn(|i| origin[i] - f.origin[i]);
        let (x, y) = (dot(d, f.u), dot(d, f.n) + self.radius);
        let (a, b) = (dot(direction, f.u), dot(direction, f.n));
        let aa = a * a + b * b;
        if aa < 1e-16 {
            return None;
        }
        let det = aa * self.radius * self.radius - (x * b - y * a).powi(2);
        if det < 0. {
            return None;
        }
        let t = (-(x * a + y * b) - det.sqrt()) / aa;
        if t < 0. {
            return None;
        }
        let uv = [
            self.radius * (x + t * a).portable_atan2(y + t * b),
            dot(d, f.v) + t * dot(direction, f.v),
        ];
        self.contains(uv).then_some(uv)
    }
}

pub fn prepare(
    session: &Session,
    actor: Actor,
    snapshot: &TopologySnapshot,
    key: TopologyKey,
    point: [f64; 3],
) -> Result<(Prepared, EntityId, Frame), String> {
    let feature = snapshot.owner;
    if snapshot.revision != session.revision()
        || key.kind != TopologyKind::Face
        || !snapshot
            .elements
            .iter()
            .any(|e| e.key == key && e.frames.is_empty())
    {
        return Err("Select a current curved cylinder face".into());
    }
    let geometry = GeometryIntent::capture(snapshot, key)?;
    let params = primitive(session.parameters(), feature).map_err(|e| e.to_string())?;
    let radial = std::array::from_fn(|i| point[i] - params.0.origin[i]);
    let frame = Cylinder::new(params, radial)
        .map_err(|e| e.to_string())?
        .frame;
    let plane = Entity::new(
        "Cylinder datum",
        EntityData::Plane {
            origin_mm: frame.origin,
            normal: frame.n,
            anchor: None,
        },
    );
    let source = Source {
        u: frame.u,
        sketch: Default::default(),
    };
    let sketch = Entity::new(
        "Cylinder sketch",
        EntityData::Sketch {
            plane: plane.id,
            definition: source.definition().map_err(|e| e.to_string())?,
            inputs: vec![Link {
                target: feature,
                role: ROLE.into(),
                geometry: Some(geometry),
            }],
        },
    );
    let id = sketch.id;
    let prepared = session
        .prepare_scoped(Request {
            actor,
            expected_revision: session.revision(),
            label: "Sketch on cylinder".into(),
            edits: vec![Mutation::Insert(plane), Mutation::Insert(sketch)],
        })
        .map_err(|e| e.to_string())?;
    Cylinder::read(prepared.parameters(), id).map_err(|e| e.to_string())?;
    Ok((prepared, id, frame))
}
