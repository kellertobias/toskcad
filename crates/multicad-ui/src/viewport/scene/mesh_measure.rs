//! Temporary point sampling only. Mesh vertices have no manufacturing identity.
use super::{Bounds, Children, Geometry, Point, Ray, Scene, dot, sub};
use crate::{
    camera::{Camera, PERSPECTIVE_NEAR_MM},
    egui::{Pos2, Rect},
    viewport::SectionPlane,
};

impl Geometry {
    // Visit only indexed vertices near the probe ray. Unreferenced points in a
    // file must never become snap targets, even if they lie over the model.
    fn probe_vertices(&self, ray: Ray, radius: f64, mut visit: impl FnMut(Point)) {
        if !self.near_ray(ray, radius) {
            return;
        }
        let index = self.picking_index();
        let mut stack = vec![0];
        while let Some(i) = stack.pop() {
            let node = &index.nodes[i];
            let bounds = Bounds {
                min: node.bounds.min.map(|v| v - radius),
                max: node.bounds.max.map(|v| v + radius),
            };
            if bounds.hit(ray, f64::INFINITY).is_none() {
                continue;
            }
            match &node.children {
                Children::Branch(a, b) => stack.extend([*a, *b]),
                Children::Leaf(range) => {
                    for &triangle in &index.order[range.clone()] {
                        if self.triangle_faces[triangle] < super::cut::CAP {
                            self.triangle(triangle).into_iter().for_each(&mut visit);
                        }
                    }
                }
            }
        }
    }
}

impl Scene {
    /// Return a world point and whether it snapped to a visible vertex.
    pub(crate) fn pick_mesh_measurement(
        &self,
        camera: Camera,
        rect: Rect,
        pointer: Pos2,
        section: Option<SectionPlane>,
    ) -> Option<(Point, bool)> {
        let ray = self.screen_ray(camera, rect, pointer)?;
        let radius = 7.;
        let mut closest = None;
        let mut score = (radius, f32::INFINITY);
        let world_radius = self.pick_radius_mm(camera, rect, radius);
        for instance in self.instances() {
            let geometry = self.display_geometry(instance);
            geometry.probe_vertices(
                instance.transform.inverse_ray(ray),
                world_radius,
                |vertex| {
                    let point = instance.transform.point(vertex);
                    let [x, y, depth] = camera.project(point.map(|v| v as f32), rect);
                    let screen = Pos2::new(x, y);
                    let rank = (pointer.distance(screen), depth);
                    if rank >= score
                        || !rect.contains(screen)
                        || (camera.perspective && depth < PERSPECTIVE_NEAR_MM)
                        || section.is_some_and(|s| !s.contains(point))
                    {
                        return;
                    }
                    let Some(probe) = self.screen_ray(camera, rect, screen) else {
                        return;
                    };
                    let distance = dot(sub(point, probe.origin()), probe.direction());
                    if !self.occludes_before(probe, section, distance) {
                        closest = Some(point);
                        score = rank;
                    }
                },
            );
        }
        if let Some(point) = closest {
            return Some((point, true));
        }
        self.closest_face(ray, section, None)
            .map(|(_, distance, _)| (ray.point(distance), false))
    }
}
