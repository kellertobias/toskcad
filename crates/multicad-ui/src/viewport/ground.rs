//! Ground is a backdrop, never a scene instance. It cannot consume a pick,
//! enlarge Fit bounds, or depth-test away a basement wall.
use crate::{
    camera::{Camera, clip_screen_segment},
    egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, pos2},
};
use multicad_core::model::{GradePatch, GroundDefinition};

type Point = [f64; 3];

// Clip the viewport to the visible side of the horizon and clip projected
// patch faces to the pane. Preserve the actual intersections for the horizon.
fn clip(points: &mut Vec<Pos2>, side: impl Fn(Pos2) -> f64) -> Vec<Pos2> {
    let mut crossings = Vec::new();
    let Some(mut a) = points.last().copied() else {
        return crossings;
    };
    let mut da = side(a);
    let mut kept = Vec::with_capacity(points.len() + 1);
    for &b in points.iter() {
        let db = side(b);
        if (da < 0.) != (db < 0.) {
            let t = da / (da - db);
            let lerp = |x: f32, y: f32| (f64::from(x) + (f64::from(y) - f64::from(x)) * t) as f32;
            let p = pos2(lerp(a.x, b.x), lerp(a.y, b.y));
            crossings.push(p);
            kept.push(p);
        }
        if db >= 0. {
            kept.push(b);
        }
        a = b;
        da = db;
    }
    *points = kept;
    crossings
}

// Positive where a forward ray intersects the horizontal datum. In true
// elevations the datum is edge-on, so tint the earth below its projected line.
fn backdrop(camera: Camera, rect: Rect, elevation: f64) -> (Vec<Pos2>, Vec<Pos2>) {
    let [right, up, eye] = camera.basis().map(|axis| axis[2] as f64);
    let d = camera.eye_distance(rect.height()) as f64;
    let dz = elevation - camera.target[2] as f64;
    let mut corners = vec![
        rect.left_top(),
        rect.right_top(),
        rect.right_bottom(),
        rect.left_bottom(),
    ];
    let horizon = clip(&mut corners, |p| {
        let delta = p - rect.center();
        let offset = (delta.x as f64 * right - delta.y as f64 * up) / camera.scale as f64;
        if camera.perspective {
            (dz - d * eye).signum() * (offset - d * eye)
        } else if eye == 0. {
            dz - offset
        } else {
            1.
        }
    });
    (corners, horizon)
}

// A sparse field of survey points gives the plane a visible scale and
// elevation even when no horizon is on screen. Anchor the samples in world
// coordinates but choose the neighborhood from the current view.
fn survey_points(
    painter: &Painter,
    camera: Camera,
    rect: Rect,
    ground: &GroundDefinition,
    base: &[Pos2],
) {
    use multicad_precision::PortableMath as _;
    if base.len() < 3 {
        return;
    }
    let center = (base
        .iter()
        .fold(crate::egui::Vec2::ZERO, |sum, p| sum + p.to_vec2())
        / base.len() as f32)
        .to_pos2();
    let plane = multicad_core::sketch::Frame {
        origin: [0., 0., ground.elevation_mm],
        ..multicad_core::sketch::Datum::Xy.frame()
    };
    let Some([x, y]) = camera.on_plane(center, rect, plane) else {
        return;
    };
    let depth = camera.project([x as f32, y as f32, ground.elevation_mm as f32], rect)[2];
    let distance = if camera.perspective {
        depth / camera.eye_distance(rect.height())
    } else {
        1.
    };
    let spacing = rect.width().max(rect.height()).max(640.) / 12. * distance / camera.scale;
    if !spacing.is_finite() || spacing <= 0. {
        return;
    }
    let step = 2_f64.portable_powf(f64::from(spacing).portable_log2().ceil());
    let [x, y] = [x, y].map(|v| (v / step).round() * step);
    for i in -12_i32..=12 {
        for j in -12_i32..=12 {
            let xy = [x + i as f64 * step, y + j as f64 * step];
            let [u, v, z] = camera.project(
                [xy[0] as f32, xy[1] as f32, ground.height_at(xy) as f32],
                rect,
            );
            let p = pos2(u, v);
            if rect.contains(p) && (!camera.perspective || z >= crate::camera::PERSPECTIVE_NEAR_MM)
            {
                let fade = (13 - i.abs().max(j.abs())).min(5) as u8;
                painter.circle_filled(
                    p,
                    1.1,
                    Color32::from_rgba_unmultiplied(168, 206, 150, fade * 15),
                );
            }
        }
    }
}

fn ring(patch: &GradePatch, scale: f64, z: f64) -> [Point; 4] {
    let [x, y] = patch.center_mm;
    let [w, h] = patch.half_size_mm.map(|v| v * scale);
    [
        [x - w, y - h, z],
        [x + w, y - h, z],
        [x + w, y + h, z],
        [x - w, y + h, z],
    ]
}

fn face(camera: Camera, rect: Rect, vertices: [Point; 4]) -> Vec<Pos2> {
    // camera.segment clips the edges against the near plane before projection.
    let mut points = Vec::with_capacity(8);
    for i in 0..4 {
        if let Some([a, b]) = camera.segment(vertices[i], vertices[(i + 1) % 4], rect) {
            points.extend([a, b]);
        }
    }
    for axis in 0..2 {
        let _ = clip(&mut points, |p| p[axis] as f64 - rect.min[axis] as f64);
        let _ = clip(&mut points, |p| rect.max[axis] as f64 - p[axis] as f64);
    }
    points.dedup();
    if points.first() == points.last() {
        points.pop();
    }
    points
}

fn fill(painter: &Painter, points: Vec<Pos2>, color: Color32) {
    if points.len() >= 3 && points.iter().all(|p| p.is_finite()) {
        painter.add(Shape::convex_polygon(points, color, Stroke::NONE));
    }
}

pub(crate) fn paint_ground(
    painter: &Painter,
    camera: Camera,
    rect: Rect,
    ground: &GroundDefinition,
) {
    if !rect.is_positive() || !rect.is_finite() || !camera.scale.is_finite() || camera.scale <= 0. {
        return;
    }
    let tint = Color32::from_rgba_unmultiplied;
    let (base, horizon) = backdrop(camera, rect, ground.elevation_mm);
    survey_points(painter, camera, rect, ground, &base);
    fill(painter, base, tint(99, 150, 100, 34));
    if let [a, b] = horizon.as_slice() {
        painter.line_segment([*a, *b], Stroke::new(1.0, tint(151, 196, 128, 172)));
    }
    for patch in &ground.patches {
        let outer = ring(patch, 1., ground.elevation_mm);
        let inner = ring(patch, 0.5, ground.elevation_mm + patch.rise_mm);
        let [r, g, b] = if patch.rise_mm >= 0. {
            [138, 202, 130]
        } else {
            [226, 164, 97]
        };
        let color = |alpha| tint(r, g, b, alpha);
        for (i, alpha) in [56, 32, 70, 90].into_iter().enumerate() {
            let j = (i + 1) % 4;
            fill(
                painter,
                face(camera, rect, [outer[i], outer[j], inner[j], inner[i]]),
                color(alpha),
            );
        }
        fill(painter, face(camera, rect, inner), color(105));
        // Stroke only real grade breaks. Clipping a face must never add a
        // fictitious ridge along the edge of a pane.
        for i in 0..4 {
            let j = (i + 1) % 4;
            for (a, b, alpha) in [
                (outer[i], outer[j], 170),
                (inner[i], inner[j], 235),
                (outer[i], inner[i], 145),
            ] {
                if let Some([a, b]) = camera.segment(a, b, rect)
                    && let Some(segment) = clip_screen_segment(rect, a, b)
                {
                    painter.line_segment(segment, Stroke::new(1.25, color(alpha)));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::egui::vec2;

    #[test]
    fn pan_does_not_move_the_horizon_or_expose_an_outer_edge() {
        let rect = Rect::from_min_size(pos2(100., 100.), vec2(640., 480.));
        let mut camera = Camera {
            pitch: 0.,
            scale: 1.,
            target: [0., 0., 100.],
            ..Default::default()
        };
        let (earth, line) = backdrop(camera, rect, 50.);
        assert_eq!(earth.len(), 4);
        assert_eq!(line.len(), 2);
        assert!(line.iter().all(|p| p.y == rect.center().y + 50.));
        camera.perspective = true;
        camera.pitch = 0.08;
        let view = backdrop(camera, rect, 0.);
        assert_eq!(view.1.len(), 2);
        camera.target = [9_000_000., -9_000_000., 100.];
        assert_eq!(backdrop(camera, rect, 0.), view);
        camera.pitch = std::f32::consts::FRAC_PI_2;
        let (earth, line) = backdrop(camera, rect, 0.);
        assert!(line.is_empty());
        assert_eq!(Rect::from_points(&earth), rect);
    }

    #[test]
    fn raised_and_lowered_break_lines_match_the_ground_surface() {
        for rise_mm in [-200., 350.] {
            let patch = GradePatch {
                center_mm: [10., -15.],
                half_size_mm: [400., 600.],
                rise_mm,
            };
            let ground = GroundDefinition {
                elevation_mm: 120.,
                patches: vec![patch],
            };
            let outer = ring(&patch, 1., ground.elevation_mm);
            let inner = ring(&patch, 0.5, ground.elevation_mm + rise_mm);
            for (a, b) in outer.into_iter().zip(inner) {
                for t in [0., 0.5, 1.] {
                    let [x, y, z] = std::array::from_fn(|i| a[i] + t * (b[i] - a[i]));
                    assert_eq!(ground.height_at([x, y]), z);
                }
            }
        }
    }
}
