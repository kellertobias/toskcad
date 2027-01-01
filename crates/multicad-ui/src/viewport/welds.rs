//! Paint and pick annotation paths without adding model geometry or topology.
use super::{Scene, SectionPlane};
use crate::{camera::Camera, egui};
use egui::{Color32, Painter, Pos2, Rect, Stroke, vec2};
use multicad_core::{document::EntityId, model::WeldDisplay};

const SEAM: Color32 = Color32::from_rgb(240, 183, 91);
const SELECTED: Color32 = Color32::from_rgb(255, 225, 148);
const BACKDROP: Color32 = Color32::from_rgb(49, 37, 26);

struct ProjectedSpan {
    screen: [Pos2; 2],
    depth: f32,
}

struct ProjectedWeld<'a> {
    source: &'a WeldDisplay,
    spans: Vec<ProjectedSpan>,
    anchor: Pos2,
    width: f32,
}

pub(crate) struct ViewportWelds<'a> {
    rect: Rect,
    welds: Vec<ProjectedWeld<'a>>,
}

impl<'a> ViewportWelds<'a> {
    pub(crate) fn project(
        scene: &'a Scene,
        camera: Camera,
        rect: Rect,
        section: Option<SectionPlane>,
    ) -> Self {
        let project = |point: [f64; 3]| camera.project(point.map(|v| v as f32), rect);
        let mut welds = Vec::new();
        for source in scene.weld_markers() {
            if !source
                .members
                .iter()
                .all(|&part| scene.displays_instance(part))
            {
                continue;
            }
            let mut spans = Vec::new();
            for path in &source.paths {
                visible_spans(
                    scene,
                    camera,
                    rect,
                    section,
                    path,
                    super::Transform::default(),
                    &mut spans,
                );
            }
            let anchor = if let Some(span) = spans.iter().max_by(|a, b| {
                a.screen[0]
                    .distance_sq(a.screen[1])
                    .total_cmp(&b.screen[0].distance_sq(b.screen[1]))
            }) {
                span.screen[0].lerp(span.screen[1], 0.5)
            } else if source.paths.is_empty() && section.is_none_or(|s| s.contains(source.position))
            {
                // Preserve the record's callout if this joint cannot provide
                // an observable outside path from native geometry.
                let [x, y, depth] = project(source.position);
                let at = Pos2::new(x, y);
                if depth < 0.1 || !rect.contains(at) {
                    continue;
                }
                at
            } else {
                continue;
            };
            let width = (source.size_mm.unwrap_or(3.) as f32 * camera.scale * 0.75).clamp(2.4, 7.);
            welds.push(ProjectedWeld {
                source,
                spans,
                anchor,
                width,
            });
        }
        Self { rect, welds }
    }

    pub(crate) fn pick(&self, pointer: Pos2) -> Option<&'a WeldDisplay> {
        if !self.rect.contains(pointer) {
            return None;
        }
        self.welds
            .iter()
            .filter_map(|weld| {
                let nearest = weld
                    .spans
                    .iter()
                    .map(|span| {
                        let [a, b] = span.screen;
                        let delta = b - a;
                        let t =
                            ((pointer - a).dot(delta) / delta.length_sq().max(1e-8)).clamp(0., 1.);
                        (pointer.distance(a + delta * t), span.depth)
                    })
                    .min_by(depth_key);
                let (pixels, depth) =
                    nearest.unwrap_or_else(|| (pointer.distance(weld.anchor), f32::INFINITY));
                (pixels <= 5. + weld.width / 2.).then_some((weld.source, pixels, depth))
            })
            .min_by(|a, b| depth_key(&(a.1, a.2), &(b.1, b.2)))
            .map(|(source, ..)| source)
    }

    pub(crate) fn paint(&self, painter: &Painter, selected: Option<EntityId>) {
        let mut labels: Vec<Rect> = Vec::new();
        for weld in &self.welds {
            let tint = if selected == Some(weld.source.id) {
                SELECTED
            } else {
                SEAM
            };
            for span in &weld.spans {
                painter.line_segment(span.screen, Stroke::new(weld.width + 2.2, BACKDROP));
            }
            for span in &weld.spans {
                painter.line_segment(span.screen, Stroke::new(weld.width, tint));
            }
            if weld.spans.is_empty() {
                painter.circle(weld.anchor, 3., BACKDROP, Stroke::new(1.3, tint));
            }
            let text = painter.layout_no_wrap(
                weld.source.mark.clone(),
                egui::FontId::proportional(11.),
                tint,
            );
            let size = text.size() + vec2(8., 4.);
            for offset in [
                vec2(8., -size.y - 6.),
                vec2(8., 6.),
                vec2(-size.x - 8., -size.y - 6.),
            ] {
                let label = Rect::from_min_size(weld.anchor + offset, size);
                if self.rect.contains_rect(label)
                    && labels.iter().all(|used| !used.intersects(label))
                {
                    painter.line_segment(
                        [weld.anchor, label.clamp(weld.anchor)],
                        Stroke::new(0.8, tint),
                    );
                    painter.rect_filled(label, 3., BACKDROP);
                    painter.galley(label.min + vec2(4., 2.), text, tint);
                    labels.push(label.expand(1.));
                    break;
                }
            }
        }
    }
}

fn depth_key(a: &(f32, f32), b: &(f32, f32)) -> std::cmp::Ordering {
    a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1))
}

fn visible_spans(
    scene: &Scene,
    camera: Camera,
    rect: Rect,
    section: Option<SectionPlane>,
    path: &[[f64; 3]],
    transform: super::Transform,
    spans: &mut Vec<ProjectedSpan>,
) {
    let project = |point: [f64; 3]| camera.project(point.map(|v| v as f32), rect);
    for points in path.windows(2) {
        let [a, b] = [points[0], points[1]].map(|p| transform.point(p));
        let Some([a, b]) = section.map_or(Some([a, b]), |s| s.clip_segment(a, b)) else {
            continue;
        };
        let Some([a, b]) = camera.clip_segment(a, b, rect) else {
            continue;
        };
        let [x, y, _] = project(a);
        let [u, v, _] = project(b);
        let [start, end] = [Pos2::new(x, y), Pos2::new(u, v)];
        let pixels = start.distance(end);
        if pixels < 0.1 || !Rect::from_two_pos(start, end).intersects(rect) {
            continue;
        }
        // Depth checks at short projected intervals let a span
        // disappear behind an intervening solid or section cut.
        let count = (pixels / 18.).ceil().clamp(1., 32.) as usize;
        let world = |step: f64| std::array::from_fn(|i| a[i] + (b[i] - a[i]) * step / count as f64);
        for step in 0..count {
            let midpoint = world(step as f64 + 0.5);
            let [x, y, depth] = project(midpoint);
            let at = Pos2::new(x, y);
            if depth < 0.1 || !rect.expand(12.).contains(at) {
                continue;
            }
            let Some(ray) = camera.ray(at, rect) else {
                continue;
            };
            let origin = ray.origin();
            let direction = ray.direction();
            let distance = (0..3)
                .map(|i| (midpoint[i] - origin[i]) * direction[i])
                .sum::<f64>();
            if scene.occludes_before(ray, section, distance) {
                continue;
            }
            let screen = [world(step as f64), world(step as f64 + 1.)].map(|point| {
                let [x, y, _] = project(point);
                Pos2::new(x, y)
            });
            spans.push(ProjectedSpan { screen, depth });
        }
    }
}

pub(crate) fn paint_sheet_marks(
    scene: &Scene,
    camera: Camera,
    rect: Rect,
    section: Option<SectionPlane>,
    painter: &Painter,
) {
    let mut spans = Vec::new();
    for (part, mark, path) in scene.sheet_marks() {
        let geometry = scene.source_producer(*part);
        for instance in scene
            .instances()
            .iter()
            .filter(|i| i.id == *part || Some(i.geometry) == geometry)
        {
            spans.clear();
            visible_spans(
                scene,
                camera,
                rect,
                section,
                path,
                instance.transform,
                &mut spans,
            );
            let weld = *mark == crate::sheet_pattern::Mark::Weld;
            let width = if weld {
                (camera.scale * 1.5).clamp(2.5, 5.)
            } else {
                1.6
            };
            for span in &spans {
                painter.line_segment(span.screen, Stroke::new(width + 1.6, BACKDROP));
            }
            for span in &spans {
                painter.line_segment(span.screen, Stroke::new(width, mark.color()));
            }
        }
    }
}
