//! Light-space depth passes use the same clipping and visibility as the main camera.
use super::*;
use multicad_core::model::{RenderBackground, RenderFocus};

impl View {
    pub(super) fn world_vector(&self, p: Point) -> Point {
        let [a, b, c] = self.axes;
        add(add(mul(a, p[0]), mul(b, p[1])), mul(c, p[2]))
    }
}

pub(super) struct Shadow {
    view: View,
    depth: Vec<f32>,
    width: usize,
}

impl Shadow {
    fn new(
        view: View,
        width: usize,
        finishes: &BTreeMap<(EntityId, u32), Appearance>,
        meshes: &[Mesh<'_>],
        overrides: &BTreeSet<EntityId>,
    ) -> Self {
        let mut pass = Canvas {
            size: [width; 2],
            view,
            lights: vec![],
            mode: RenderDisplay::Shaded,
            finishes: finishes.clone(),
            depth: vec![f32::INFINITY; width * width],
            colors: vec![],
            faces: vec![],
            glass: vec![],
        };
        pass.draw(meshes, overrides);
        Self {
            view: pass.view,
            depth: pass.depth,
            width,
        }
    }

    // Looking up from below records the actual lowest surface at each
    // floor location. Only nearby geometry contributes to contact shading.
    fn contact(&self, point: Point, span: f64) -> f64 {
        let [x, y] = self.view.screen(self.view.local(point));
        let mut occlusion = 0.;
        for dx in [-4., 0., 4.] {
            for dy in [-4., 0., 4.] {
                let (u, v) = ((x + dx) as isize, (y + dy) as isize);
                if u < 0 || v < 0 || u as usize >= self.width || v as usize >= self.width {
                    continue;
                }
                let distance =
                    (self.depth[v as usize * self.width + u as usize] as f64 / span - 1.).max(0.);
                occlusion += 1. / (1. + (distance * 24.).powi(2));
            }
        }
        1. - 0.45 * occlusion / 9.
    }
}

impl Light {
    pub(super) fn visibility(&self, world: Point, cosine: f64) -> f64 {
        for map in &self.maps {
            let p = map.view.local(world);
            if p[2] <= NEAR {
                continue;
            }
            let [x, y] = map.view.screen(p);
            let width = map.width;
            if x < 0. || y < 0. || x >= width as f64 || y >= width as f64 {
                continue;
            }
            let texel = if map.view.perspective { p[2] } else { 1. } / map.view.scale;
            let bias =
                texel * (0.25 + 1.6 * (1. - cosine * cosine).max(0.).sqrt() / cosine.max(0.1));
            let x = (x - 0.5).clamp(0., (width - 1) as f64);
            let y = (y - 0.5).clamp(0., (width - 1) as f64);
            let (i, j) = (x as usize, y as usize);
            let sample = |i: usize, j: usize| {
                if p[2] - bias > map.depth[j.min(width - 1) * width + i.min(width - 1)] as f64 {
                    0.
                } else {
                    1.
                }
            };
            let row = |j| sample(i, j) * (1. - x.fract()) + sample(i + 1, j) * x.fract();
            return row(j) * (1. - y.fract()) + row(j + 1) * y.fract();
        }
        1.
    }
}

impl Canvas {
    pub(super) fn shadows(
        &mut self,
        meshes: &[Mesh<'_>],
        overrides: &BTreeSet<EntityId>,
        [low, high]: [Point; 2],
    ) {
        let center = mul(add(low, high), 0.5);
        let diagonal = sub(high, low);
        let span = dot(diagonal, diagonal).sqrt().max(0.1) * 1.02;
        for light in &mut self.lights {
            let source = self.view.world_vector(light.source);
            let (eye, width, directions) = if light.point {
                // Six 90 degree views also cover lamps inside the model bounds.
                let axes = [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];
                (
                    add(source, self.view.eye),
                    384,
                    axes.into_iter().flat_map(|d| [d, mul(d, -1.)]).collect(),
                )
            } else {
                (add(center, mul(source, span)), 768, vec![mul(source, -1.)])
            };
            for forward in directions {
                let up = if forward[2].abs() > 0.95 {
                    [0., 1., 0.]
                } else {
                    [0., 0., 1.]
                };
                let Some(right) = unit(cross(forward, up)) else {
                    continue;
                };
                let view = View {
                    eye,
                    axes: [right, cross(right, forward), forward],
                    center: [width as f64 / 2.; 2],
                    scale: if light.point {
                        width as f64 / 2.
                    } else {
                        width as f64 / span
                    },
                    perspective: light.point,
                };
                light
                    .maps
                    .push(Shadow::new(view, width, &self.finishes, meshes, overrides));
            }
        }
    }

    pub(super) fn environment(
        &mut self,
        config: &RenderScene,
        [low, high]: [Point; 2],
        meshes: &[Mesh<'_>],
        overrides: &BTreeSet<EntityId>,
        interactive: bool,
        frame_height: f64,
    ) {
        let [width, height] = self.size;
        let floor = match config.studio.background {
            RenderBackground::Solid => return,
            RenderBackground::Gradient { bottom_rgb } => {
                let top = linear(config.background_rgb);
                let bottom = linear(bottom_rgb);
                for y in 0..height {
                    let top_row = (height as f64 - frame_height) * 0.5;
                    let t = ((y as f64 - top_row) / (frame_height - 1.).max(1.)).clamp(0., 1.);
                    let rgb = add(mul(top, 1. - t), mul(bottom, t)).map(|v| v as f32);
                    for i in y * width..(y + 1) * width {
                        if self.faces[i] == 0 {
                            self.colors[i] = rgb;
                        }
                    }
                }
                return;
            }
            RenderBackground::Studio { floor_rgb } => floor_rgb,
        };
        let diagonal = sub(high, low);
        let span = dot(diagonal, diagonal).sqrt().max(0.1);
        let contact = (!interactive).then(|| {
            Shadow::new(
                View {
                    eye: [
                        low[0].midpoint(high[0]),
                        low[1].midpoint(high[1]),
                        low[2] - span,
                    ],
                    axes: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
                    center: [128.; 2],
                    scale: 240. / span,
                    perspective: false,
                },
                256,
                &self.finishes,
                meshes,
                overrides,
            )
        });
        let wall = |i: usize| {
            if self.view.eye[i] < (low[i] + high[i]) * 0.5 {
                high[i] + span * 0.55
            } else {
                low[i] - span * 0.55
            }
        };
        let planes = [wall(0), wall(1), low[2]];
        let paint = |rgb| Finish {
            base: linear(rgb),
            alpha: 1.,
            metal: 0.,
            rough: 0.92,
        };
        let finishes = [
            paint(config.background_rgb),
            paint(config.background_rgb),
            paint(floor),
        ];
        for i in 0..self.depth.len() {
            let [x, y] = self
                .view
                .offset([(i % width) as f64 + 0.5, (i / width) as f64 + 0.5]);
            let (start, dir) = if self.view.perspective {
                ([0.; 3], [x, y, 1.])
            } else {
                ([x, y, 0.], [0., 0., 1.])
            };
            let origin = add(self.view.eye, self.view.world_vector(start));
            let direction = self.view.world_vector(dir);
            let mut depth = self.depth[i] as f64;
            let mut hit = None;
            for k in 0..3 {
                if direction[k].abs() < 1e-10 || (k == 2 && direction[k] >= 0.) {
                    continue;
                }
                let z = (planes[k] - origin[k]) / direction[k];
                if z > NEAR && z < depth {
                    depth = z;
                    hit = Some(k);
                }
            }
            if let Some(k) = hit {
                let p = add(start, mul(dir, depth));
                let normal = self.view.axes.map(|a| a[k]);
                let mut color = shade(finishes[k], p, normal, &self.view, &self.lights);
                if k == 2
                    && let Some(map) = &contact
                {
                    color = mul(color, map.contact(add(origin, mul(direction, depth)), span));
                }
                self.colors[i] = color.map(|c| c as f32);
                self.depth[i] = depth as f32;
            }
        }
    }

    pub(super) fn defocus(
        &self,
        image: &mut [Color32],
        focus: RenderFocus,
        samples: usize,
        frame_width: f64,
    ) {
        // Thin-lens circle of confusion in output pixels. Gather a fixed disk
        // of taps and avoid bleeding foreground silhouettes into the far field.
        let width = self.size[0] / samples;
        let height = self.size[1] / samples;
        let input = image.to_vec();
        let scale = self.view.scale * focus.aperture_mm / (2. * samples as f64);
        let depth = |x: usize, y: usize| {
            let i = (y * self.size[0] + x) * samples;
            self.glass
                .get(i)
                .filter(|g| g.closest > 0.)
                .map_or(self.depth[i], |g| g.closest) as f64
        };
        let taps: [(f64, f64); 24] = std::array::from_fn(|i| {
            let r = ((i as f64 + 0.5) / 24.).sqrt();
            let (s, c) = (i as f64 * 2.39996323).portable_sin_cos();
            (r * c, r * s)
        });
        for (i, pixel) in image.iter_mut().enumerate() {
            let (x, y) = (i % width, i / width);
            let z = depth(x, y);
            let radius = (scale * (1. / z - 1. / focus.distance_mm).abs()).min(frame_width * 0.025);
            if radius < 0.55 {
                continue;
            }
            let mut sum = [0u32; 3];
            let mut count = 0;
            for (dx, dy) in taps {
                let u = (((x as f64 + radius * dx).round()) as usize).min(width - 1);
                let v = (((y as f64 + radius * dy).round()) as usize).min(height - 1);
                if depth(u, v) < z * 0.94 {
                    continue;
                }
                let p = input[v * width + u];
                for (s, c) in sum.iter_mut().zip([p.r(), p.g(), p.b()]) {
                    *s += u32::from(c);
                }
                count += 1;
            }
            if count != 0 {
                let [r, g, b] = sum.map(|v| (v / count) as u8);
                *pixel = Color32::from_rgb(r, g, b);
            }
        }
    }
}
