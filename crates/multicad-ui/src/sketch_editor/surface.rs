//! Coordinate conversions shared by sketch drawing, snapping and profile picks.
use super::*;
use crate::viewport::{Hit, Scene, Transform};
use multicad_core::{
    references::{self, Resolution},
    sketch::cylinder::{self, Cylinder},
};

#[derive(Clone, Copy)]
pub(crate) enum Surface {
    Plane(Frame),
    Cylinder(Cylinder),
}

impl From<Frame> for Surface {
    fn from(frame: Frame) -> Self {
        Self::Plane(frame)
    }
}
impl Surface {
    pub(crate) fn point(self, p: [f64; 2]) -> [f64; 3] {
        match self {
            Self::Plane(f) => f.point(p),
            Self::Cylinder(c) => c.point(p),
        }
    }
    pub(super) fn pick(self, camera: Camera, p: Pos2, rect: Rect) -> Option<[f64; 2]> {
        match self {
            Self::Plane(f) => camera.on_plane(p, rect, f),
            Self::Cylinder(c) => {
                let ray = camera.ray(p, rect)?;
                c.intersect(ray.origin(), ray.direction())
            }
        }
    }
    pub(crate) fn segments(self, [a, b]: [[f64; 2]; 2]) -> impl Iterator<Item = [[f64; 3]; 2]> {
        let steps = match self {
            Self::Plane(_) => 1,
            Self::Cylinder(c) => {
                (((b[0] - a[0]).abs() / c.radius * 32.).ceil() as usize).clamp(1, 202)
            }
        };
        let point = move |i: usize| {
            self.point(std::array::from_fn(|j| {
                a[j] + (b[j] - a[j]) * i as f64 / steps as f64
            }))
        };
        (0..steps).map(move |i| [point(i), point(i + 1)])
    }
}

impl SketchEditor {
    pub(super) fn surface(&self, session: &Session, id: EntityId, frame: Frame) -> Option<Surface> {
        match Cylinder::read(session.parameters(), id).ok()? {
            Some(mut side) => {
                side.frame = self.display_frame(id, side.frame);
                Some(Surface::Cylinder(side))
            }
            None => Some(Surface::Plane(frame)),
        }
    }

    pub(super) fn on_support(
        &self,
        session: &Session,
        id: EntityId,
        scene: &Scene,
        hit: &Hit,
    ) -> bool {
        let Some(link) = cylinder::support(session.document(), id) else {
            return false;
        };
        if hit.geometry != link.target
            || hit.stamp != scene.stamp()
            || hit.stamp.revision != session.revision()
            || hit.stamp.document != session.document().id()
        {
            return false;
        }
        let (Some(intent), Some(snapshot)) =
            (&link.geometry, scene.geometry_snapshot(hit.geometry))
        else {
            return false;
        };
        matches!(references::resolve(intent,&snapshot,session.revision()),Resolution::Resolved{key,..} if key==hit.key)
    }

    pub(super) fn start_cylinder(
        &mut self,
        session: &mut Session,
        hit: &Hit,
        channel: Channel,
    ) -> Result<bool, String> {
        let Some(scene) = self.display_scene.as_ref() else {
            return Ok(false);
        };
        if hit.stamp != scene.stamp()
            || hit.stamp.document != session.document().id()
            || hit.stamp.revision != session.revision()
            || !scene.instances().iter().any(|i| {
                i.id == hit.instance
                    && i.geometry == hit.geometry
                    && i.transform == Transform::default()
            })
            || !matches!(
                model::read_primitive(session.document(), hit.geometry).map(|p| p.parameters),
                Ok(model::PrimitiveParameters::Cylinder { .. })
            )
        {
            return Ok(false);
        }
        let Some(snapshot) = scene.geometry_snapshot(hit.geometry) else {
            return Ok(false);
        };
        if !snapshot
            .elements
            .iter()
            .any(|e| e.key == hit.key && e.frames.is_empty())
        {
            return Ok(false);
        }
        let (preview, id, frame) = cylinder::prepare(
            session,
            Actor::local(channel),
            &snapshot,
            hit.key,
            hit.point_mm,
        )?;
        session.commit(preview).map_err(|e| e.to_string())?;
        self.activate_sketch(id)?;
        self.occurrence = Some(hit.instance);
        self.creation_evaluation = None;
        self.refresh_contexts(session.document(), session.revision());
        self.orient_to(frame);
        self.fresh_sketch = Some((id, session.revision()));
        self.message = crate::localization::localized_format!(
            "Cylinder sketch · Draw lines or a rectangle. X follows the circumference, Y follows the axis.",
            "Zylinderskizze · Linien oder Rechteck zeichnen. X folgt dem Umfang, Y der Achse."
        );
        Ok(true)
    }
}
