use super::{Hit, Ray, Scene, SectionPlane};
use crate::camera::{Camera, PERSPECTIVE_NEAR_MM, VIEW_DEPTH_MARGIN_MM};
use eframe::egui::{Pos2, Rect};
use multicad_core::{
    document::EntityId,
    references::{TopologyKey, TopologyKind},
};
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PickFilter {
    #[default]
    Auto,
    Parts,
    Faces,
    Edges,
    Vertices,
}
impl PickFilter {
    pub const ALL: [Self; 5] = [
        Self::Auto,
        Self::Vertices,
        Self::Edges,
        Self::Faces,
        Self::Parts,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Parts => "Parts",
            Self::Faces => "Faces",
            Self::Edges => "Edges",
            Self::Vertices => "Vertices",
        }
    }
    pub(crate) fn selection_label(self) -> &'static str {
        crate::localization::text(match self {
            Self::Auto => "Auto",
            Self::Vertices => "Vertices (points)",
            Self::Edges => "Edges",
            Self::Faces => "Faces (surfaces)",
            Self::Parts => "Parts (whole bodies)",
        })
    }
}
struct Candidate {
    instance: EntityId,
    key: TopologyKey,
    point: [f64; 3],
    screen: Pos2,
    pixels: f32,
    depth: f32,
    error_mm: f64,
}
#[derive(Clone, Copy, Debug, Default)]
pub struct PickOptions {
    pub filter: PickFilter,
    pub include_hidden: bool,
    pub section: Option<SectionPlane>,
}
impl Scene {
    /// Begin on the perspective near plane, or in front of the complete
    /// visible depth range for orthographic projections.
    pub(crate) fn screen_ray(&self, camera: Camera, rect: Rect, pointer: Pos2) -> Option<Ray> {
        let ray = camera.ray(pointer, rect)?;
        let offset = if camera.perspective {
            let toward_eye = camera.basis()[2].map(f64::from);
            let projection = -multicad_core::sketch::dot(ray.direction(), toward_eye);
            f64::from(PERSPECTIVE_NEAR_MM) / projection
        } else {
            self.world_bounds().map_or(0., |bounds| {
                let depth = camera.bounds_depths(bounds, rect.height())[0];
                (depth - VIEW_DEPTH_MARGIN_MM).min(0.)
            })
        };
        Ray::new(ray.point(offset), ray.direction()).ok()
    }

    pub(super) fn pick_radius_mm(&self, camera: Camera, rect: Rect, radius: f32) -> f64 {
        let distance = camera.eye_distance(rect.height());
        let max_depth = self.world_bounds().map_or(distance, |bounds| {
            distance.max(camera.bounds_depths(bounds, rect.height())[1] as f32)
        });
        (radius / camera.scale
            * if camera.perspective {
                max_depth / distance
            } else {
                1.
            }) as f64
    }

    /// Screen-space tolerance is independent of manufacturing precision. Auto
    /// prefers vertices, then B-rep edges, then the nearest face.
    pub fn pick_screen(
        &self,
        camera: Camera,
        rect: Rect,
        pointer: Pos2,
        filter: PickFilter,
        include_hidden: bool,
    ) -> Option<Hit> {
        self.pick_screen_with(
            camera,
            rect,
            pointer,
            PickOptions {
                filter,
                include_hidden,
                section: None,
            },
        )
    }
    pub fn pick_screen_with(
        &self,
        camera: Camera,
        rect: Rect,
        pointer: Pos2,
        options: PickOptions,
    ) -> Option<Hit> {
        self.pick_screen_matching(camera, rect, pointer, options, |_, _| true)
    }
    /// Filter eligible topology before ranking screen candidates. A seam or
    /// unsupported edge at the same pixel must not mask a valid tool reference.
    pub fn pick_screen_matching(
        &self,
        camera: Camera,
        rect: Rect,
        pointer: Pos2,
        options: PickOptions,
        accept: impl Fn(EntityId, TopologyKey) -> bool,
    ) -> Option<Hit> {
        if self.scope() == &super::SceneScope::Presentation {
            return None;
        }
        let PickOptions {
            filter,
            include_hidden,
            section,
        } = options;
        let ray = self.screen_ray(camera, rect, pointer)?;
        if matches!(filter, PickFilter::Faces | PickFilter::Parts) {
            return self
                .pick_face_section(ray, section)
                .filter(|hit| accept(hit.instance, hit.key));
        }
        let radius = 7.;
        let world_radius = self.pick_radius_mm(camera, rect, radius);
        let mut candidates = vec![];
        let project = |p: [f64; 3]| camera.project(p.map(|v| v as f32), rect);
        for instance in self.instances() {
            let geometry = self.display_geometry(instance);
            if !geometry.near_ray(instance.transform.inverse_ray(ray), world_radius) {
                continue;
            }
            let mut add = |kind, ordinal, point, screen: Pos2| {
                let key = TopologyKey { kind, ordinal };
                if !accept(instance.id, key) {
                    return;
                }
                let projected = project(point);
                let pixels = screen.distance(pointer);
                if (!camera.perspective || projected[2] >= PERSPECTIVE_NEAR_MM)
                    && pixels <= radius
                    && section.is_none_or(|s| s.contains(point))
                {
                    candidates.push(Candidate {
                        instance: instance.id,
                        key,
                        point,
                        screen,
                        pixels,
                        depth: projected[2],
                        error_mm: geometry.display_error_mm(),
                    });
                }
            };
            if matches!(filter, PickFilter::Auto | PickFilter::Vertices) {
                for vertex in geometry.points() {
                    let p = instance.transform.point(vertex.position_mm);
                    let screen = project(p);
                    add(
                        TopologyKind::Vertex,
                        vertex.index,
                        p,
                        Pos2::new(screen[0], screen[1]),
                    );
                }
            }
            if matches!(filter, PickFilter::Auto | PickFilter::Edges) {
                for edge in geometry.edges() {
                    if filter == PickFilter::Auto
                        && !include_hidden
                        && !geometry.is_feature_edge(edge.index)
                    {
                        continue;
                    }
                    for segment in edge.points_mm.windows(2) {
                        let a = instance.transform.point(segment[0]);
                        let b = instance.transform.point(segment[1]);
                        let Some([a, b]) = section.map_or(Some([a, b]), |s| s.clip_segment(a, b))
                        else {
                            continue;
                        };
                        let Some([a, b]) = camera.clip_segment(a, b, rect) else {
                            continue;
                        };
                        let pa = project(a);
                        let pb = project(b);
                        let sa = Pos2::new(pa[0], pa[1]);
                        let sb = Pos2::new(pb[0], pb[1]);
                        let delta = sb - sa;
                        if delta.length_sq() < 1e-8 {
                            continue;
                        }
                        let t = ((pointer - sa).dot(delta) / delta.length_sq()).clamp(0., 1.);
                        let world_t = if camera.perspective {
                            (t / pb[2]) / ((1. - t) / pa[2] + t / pb[2])
                        } else {
                            t
                        } as f64;
                        let p = std::array::from_fn(|i| a[i] + (b[i] - a[i]) * world_t);
                        add(TopologyKind::Edge, edge.index, p, sa + delta * t);
                    }
                }
            }
        }
        candidates.sort_by(|a, b| {
            let priority = |c: &Candidate| {
                if filter == PickFilter::Auto && c.key.kind == TopologyKind::Vertex {
                    0
                } else {
                    1
                }
            };
            priority(a)
                .cmp(&priority(b))
                .then(a.pixels.total_cmp(&b.pixels))
                .then(a.depth.total_cmp(&b.depth))
        });
        for candidate in candidates {
            let hit_ray = self.screen_ray(camera, rect, candidate.screen)?;
            let direction = hit_ray.direction();
            let origin = hit_ray.origin();
            let distance = (0..3)
                .map(|i| (candidate.point[i] - origin[i]) * direction[i])
                .sum::<f64>();
            // Nonselectable cut caps still hide edges and vertices behind them.
            if !include_hidden
                && self.occludes_before(hit_ray, section, distance - candidate.error_mm - 1e-5)
            {
                continue;
            }
            return self.make_hit(candidate.instance, candidate.key, candidate.point, distance);
        }
        if filter == PickFilter::Auto {
            self.pick_face_section(ray, section)
                .filter(|hit| accept(hit.instance, hit.key))
        } else {
            None
        }
    }
}
