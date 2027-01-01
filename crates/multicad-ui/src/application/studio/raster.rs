//! CPU preview of the visible display meshes. Camera coordinates are in mm,
//! with positive depth looking forward and pixel (0, 0) at the top left.
use crate::{
    egui::{Color32, ColorImage},
    modeling::gizmo::math::{Point, add, cross, dot, mul, sub},
    viewport::{Geometry, Ray, Scene, Transform},
};
use multicad_core::{
    document::EntityId,
    materials::Appearance,
    model::{Projection, RenderCamera, RenderDisplay, RenderLight, RenderScene},
};
use multicad_precision::PortableMath as _;
use std::collections::{BTreeMap, BTreeSet};

mod environment;
pub(super) const MAX_PIXELS: usize = 4096 * 2160;
const NEAR: f64 = 1e-5;
fn unit(v: Point) -> Option<Point> {
    let n = dot(v, v).sqrt();
    (n.is_finite() && n > 1e-14).then(|| mul(v, n.recip()))
}

struct View {
    eye: Point,
    axes: [Point; 3],
    center: [f64; 2],
    scale: f64,
    perspective: bool,
}
impl View {
    fn new(camera: &RenderCamera, size: [usize; 2]) -> Option<Self> {
        let forward = unit(sub(camera.target_mm, camera.eye_mm))?;
        let right = unit(cross(forward, [0., 0., 1.]))?;
        let up = cross(right, forward);
        let center = size.map(|n| n as f64 * 0.5);
        let (height, perspective) = match camera.projection {
            Projection::Perspective { fov_deg } => {
                (2. * (fov_deg.to_radians() * 0.5).portable_tan(), true)
            }
            Projection::Orthographic { height_mm } => (height_mm, false),
        };
        let scale = size[1] as f64 / height;
        (size[0] > 0 && scale.is_finite() && scale > 0.).then_some(Self {
            eye: camera.eye_mm,
            axes: [right, up, forward],
            center,
            scale,
            perspective,
        })
    }

    fn vector(&self, v: Point) -> Point {
        self.axes.map(|axis| dot(axis, v))
    }
    fn local(&self, p: Point) -> Point {
        self.vector(sub(p, self.eye))
    }
    fn screen(&self, [x, y, z]: Point) -> [f64; 2] {
        let k = if self.perspective {
            self.scale / z
        } else {
            self.scale
        };
        [self.center[0] + x * k, self.center[1] - y * k]
    }
    fn offset(&self, [x, y]: [f64; 2]) -> [f64; 2] {
        [
            (x - self.center[0]) / self.scale,
            (self.center[1] - y) / self.scale,
        ]
    }
}

pub(super) fn project(camera: &RenderCamera, size: [usize; 2], world: Point) -> Option<[f64; 2]> {
    let view = View::new(camera, size)?;
    let p = view.local(world);
    let xy = view.screen(p);
    (p[2] >= NEAR && xy.into_iter().all(f64::is_finite)).then_some(xy)
}

pub(super) fn ray(camera: &RenderCamera, size: [usize; 2], pixel: [f64; 2]) -> Option<Ray> {
    let view = View::new(camera, size)?;
    let [x, y] = view.offset(pixel);
    let [right, up, forward] = view.axes;
    let offset = add(mul(right, x), mul(up, y));
    if view.perspective {
        Ray::new(view.eye, add(forward, offset))
    } else {
        Ray::new(add(view.eye, offset), forward)
    }
    .ok()
}

fn linear(color: [u8; 3]) -> Point {
    color.map(|v| (v as f64 / 255.).powi(2))
}

struct Light {
    source: Point,
    radiance: Point,
    point: bool,
    maps: Vec<environment::Shadow>,
}
impl Light {
    fn new(light: &RenderLight, view: &View) -> Self {
        match *light {
            RenderLight::Sun {
                direction,
                strength_w_m2,
                color_rgb,
                ..
            } => Self {
                // Stored direction describes light travel, not the vector to the lamp.
                source: mul(unit(view.vector(direction)).unwrap_or_default(), -1.),
                radiance: mul(linear(color_rgb), strength_w_m2),
                point: false,
                maps: vec![],
            },
            RenderLight::Point {
                position_mm,
                power_w,
                color_rgb,
                ..
            } => Self {
                source: view.local(position_mm),
                // Inverse-square attenuation uses metres.
                radiance: mul(
                    linear(color_rgb),
                    1e6 * power_w / (4. * std::f64::consts::PI),
                ),
                point: true,
                maps: vec![],
            },
        }
    }
}

#[derive(Clone, Copy)]
struct Finish {
    base: Point,
    alpha: f64,
    metal: f64,
    rough: f64,
}
impl Finish {
    fn new(look: &Appearance, [r, g, b, a]: [u8; 4], mode: RenderDisplay) -> Self {
        let opacity = if mode == RenderDisplay::Xray {
            0.34
        } else {
            1.
        };
        Self {
            base: linear([r, g, b]),
            alpha: opacity * a as f64 / 255.,
            metal: look.metallic.clamp(0., 1.),
            rough: look.roughness.clamp(0.08, 1.),
        }
    }
}

// Metallic Fresnel and a GGX highlight over diffuse studio fill. Evaluate
// lighting at the actual fragment, including on large unsplit planar faces.
fn shade(f: Finish, p: Point, mut n: Point, view: &View, lights: &[Light]) -> Point {
    let eye = if view.perspective {
        unit(mul(p, -1.)).unwrap_or([0., 0., -1.])
    } else {
        [0., 0., -1.]
    };
    if dot(n, eye) < 0. {
        n = mul(n, -1.);
    }
    let nv = dot(n, eye).clamp(0.001, 1.);
    let up = view.axes.map(|axis| axis[2]);
    let sky = 0.5 + 0.5 * dot(n, up);
    let reflected = dot(sub(mul(n, 2. * nv), eye), up);
    let fill = (0.18 + 0.22 * sky) * (1. - f.metal)
        + (0.18 + 0.38 * (0.5 + 0.5 * reflected) + 0.18 * (1. - f.rough)) * f.metal;
    let mut color = mul(f.base, fill);
    let a2 = f.rough.powi(4);
    let k = (1. + f.rough).powi(2) / 8.;
    let world = add(view.eye, view.world_vector(p));
    for light in lights {
        let (l, power) = if light.point {
            let delta = sub(light.source, p);
            let d2 = dot(delta, delta).max(1e-8);
            (mul(delta, 1. / d2.sqrt()), 1. / d2.max(1.))
        } else {
            (light.source, 1.)
        };
        let nl = dot(n, l).min(1.);
        if nl <= 0. {
            continue;
        }
        let h = unit(add(l, eye)).unwrap_or(n);
        let nh = dot(n, h).clamp(0., 1.);
        let fresnel = (1. - dot(eye, h).clamp(0., 1.)).powi(5);
        let distribution = a2 / (nh * nh * (a2 - 1.) + 1.).powi(2);
        let specular = distribution / (4. * (nv * (1. - k) + k) * (nl * (1. - k) + k));
        let intensity = nl * power * light.visibility(world, nl) / std::f64::consts::PI;
        for (i, c) in color.iter_mut().enumerate() {
            let f0 = 0.04 * (1. - f.metal) + f.base[i] * f.metal;
            let reflection = f0 + (1. - f0) * fresnel;
            let diffuse = f.base[i] * (1. - f.metal) * (1. - reflection);
            *c += light.radiance[i] * intensity * (diffuse + reflection * specular);
        }
    }
    // A soft shoulder preserves headroom for bright lamps.
    color.map(|c| {
        if c < 0.72 {
            c
        } else {
            1. - 0.28 * 0.28 / (c - 0.44)
        }
    })
}

struct Mesh {
    owner: EntityId,
    geometry: std::sync::Arc<Geometry>,
    transform: Transform,
    look: Appearance,
}

fn visible(
    scene: &Scene,
    config: &RenderScene,
    looks: &BTreeMap<EntityId, Appearance>,
) -> Result<Vec<Mesh>, String> {
    let parts: BTreeSet<_> = config.parts.iter().copied().collect();
    let mut roots = BTreeMap::new();
    for leaf in scene
        .assembly_evaluation()
        .into_iter()
        .flat_map(|info| &info.leaves)
    {
        roots
            .entry(leaf.path.root)
            .or_insert_with(Vec::new)
            .push(leaf);
    }
    let mut meshes = Vec::new();
    let mut hosts = BTreeMap::new();
    for item in scene.instances() {
        let show = parts.is_empty() || parts.contains(&item.id);
        let fallback = Appearance {
            color_rgba: item.color,
            ..Default::default()
        };
        let before = meshes.len();
        if let Some(leaves) = roots.get(&item.id) {
            for leaf in leaves {
                if !show
                    && !parts.contains(&leaf.component)
                    && !leaf.path.members.iter().any(|id| parts.contains(id))
                {
                    continue;
                }
                let look = looks
                    .get(&item.id)
                    .or_else(|| looks.get(&leaf.component))
                    .or_else(|| looks.get(&leaf.producer))
                    .unwrap_or(&fallback);
                meshes.push(Mesh {
                    owner: leaf.component,
                    geometry: scene.geometries()[&leaf.producer].clone(),
                    transform: Transform::from_rigid_pose(leaf.pose)?,
                    look: look.clone(),
                });
            }
        } else {
            if !show
                && !config
                    .parts
                    .iter()
                    .any(|id| scene.source_producer(*id) == Some(item.geometry))
            {
                continue;
            }
            meshes.push(Mesh {
                owner: item.id,
                geometry: scene.geometries()[&item.geometry].clone(),
                transform: item.transform,
                look: looks
                    .get(&item.id)
                    .or_else(|| looks.get(&item.geometry))
                    .cloned()
                    .unwrap_or(fallback),
            });
        }
        if meshes.len() > before {
            hosts.insert(item.id, item.transform);
        }
    }
    for element in scene.display_elements() {
        if let Some(&transform) = hosts.get(&element.host) {
            meshes.push(Mesh {
                owner: element.host,
                geometry: element.geometry.clone(),
                transform,
                look: Appearance {
                    color_rgba: element.color,
                    ..Default::default()
                },
            });
        }
    }
    if let Some(cut) = config.studio.section {
        let sign = if cut.keep_positive { 1. } else { -1. };
        let mut normal = [0.; 3];
        *normal
            .get_mut(usize::from(cut.axis))
            .ok_or("Invalid section axis")? = sign;
        let plane = crate::viewport::SectionPlane::new(normal, cut.position_mm * sign)?;
        let spacing = scene.world_bounds().map_or(3., |[lo, hi]| {
            sub(hi, lo).into_iter().fold(0., f64::max) / 125.
        });
        let mut budget = Default::default();
        let mut kept = Vec::new();
        for mut mesh in meshes {
            if let Some(section) =
                mesh.geometry
                    .render_section(mesh.transform, plane, spacing, &mut budget)?
            {
                mesh.geometry = section;
                kept.push(mesh);
            }
        }
        if kept.is_empty() {
            return Err(
                "The section hides all selected parts. Move the cut or reverse its side.".into(),
            );
        }
        return Ok(kept);
    }
    Ok(meshes)
}

pub(super) fn pick(
    scene: &Scene,
    config: &RenderScene,
    ray: Ray,
) -> Result<Option<(EntityId, Point)>, String> {
    let mut limit = f64::INFINITY;
    let mut result = None;
    for mesh in visible(scene, config, &BTreeMap::new())? {
        if let Some(depth) = mesh.geometry.display_depth(mesh.transform, ray, limit) {
            limit = depth;
            result = Some((mesh.owner, ray.point(depth)));
        }
    }
    Ok(result)
}
// Translucent fragments accumulate only in front of opaque surfaces. Weighted
// coverage keeps overlapping transparent parts independent of traversal order.
#[derive(Clone, Copy, Default)]
struct Glass {
    rgb: [f32; 3],
    weight: f32,
    coverage: f32,
    closest: f32,
}

struct Canvas {
    size: [usize; 2],
    view: View,
    lights: Vec<Light>,
    finishes: BTreeMap<(EntityId, u32), Appearance>,
    mode: RenderDisplay,
    depth: Vec<f32>,
    colors: Vec<[f32; 3]>,
    faces: Vec<u64>,
    glass: Vec<Glass>,
}

fn edge(a: [f64; 2], b: [f64; 2], p: [f64; 2]) -> f64 {
    (p[0] - a[0]) * (b[1] - a[1]) - (p[1] - a[1]) * (b[0] - a[0])
}

impl Canvas {
    fn draw(&mut self, meshes: &[Mesh], overrides: &BTreeSet<EntityId>) -> bool {
        let mut transparent = false;
        let glass_pass = !self.glass.is_empty();
        for (index, mesh) in meshes.iter().enumerate() {
            let geometry = &mesh.geometry;
            let points: Vec<_> = geometry
                .vertices()
                .iter()
                .map(|&v| self.view.local(mesh.transform.point(v)))
                .collect();
            for (triangle, &face) in geometry
                .indices()
                .as_chunks::<3>()
                .0
                .iter()
                .zip(geometry.triangle_faces())
            {
                let custom = self.finishes.get(&(mesh.owner, face));
                let rgba = if let Some(a) = custom {
                    a.color_rgba
                } else if overrides.contains(&mesh.owner) && !Geometry::is_section_face(face) {
                    mesh.look.color_rgba
                } else {
                    geometry.face_color(face).unwrap_or(mesh.look.color_rgba)
                };
                if rgba[3] == 0 {
                    continue;
                }
                let translucent = rgba[3] != 255 || self.mode == RenderDisplay::Xray;
                transparent |= translucent;
                if translucent != glass_pass {
                    continue;
                }
                let positions = [0, 1, 2].map(|i| points[triangle[i] as usize]);
                if positions.iter().all(|p| p[2] < NEAR) {
                    continue;
                }
                let [a, b, c] = positions;
                let Some(normal) = unit(cross(sub(b, a), sub(c, a))) else {
                    continue;
                };
                let finish = Finish::new(custom.unwrap_or(&mesh.look), rgba, self.mode);
                let key = ((index as u64 + 1) << 32) | u64::from(face);
                if positions.iter().all(|p| p[2] >= NEAR) {
                    self.triangle(positions, normal, finish, key);
                } else {
                    // Clip before dividing by depth. A triangle crossing the
                    // camera plane produces at most four visible vertices.
                    let mut clipped = [[0.; 3]; 4];
                    let mut count = 0;
                    let mut prev = c;
                    for p in positions {
                        if (p[2] >= NEAR) != (prev[2] >= NEAR) {
                            let t = (NEAR - prev[2]) / (p[2] - prev[2]);
                            clipped[count] = add(prev, mul(sub(p, prev), t));
                            clipped[count][2] = NEAR;
                            count += 1;
                        }
                        if p[2] >= NEAR {
                            clipped[count] = p;
                            count += 1;
                        }
                        prev = p;
                    }
                    for i in 2..count {
                        self.triangle(
                            [clipped[0], clipped[i - 1], clipped[i]],
                            normal,
                            finish,
                            key,
                        );
                    }
                }
            }
        }
        transparent
    }

    fn triangle(&mut self, points: [Point; 3], normal: Point, finish: Finish, key: u64) {
        let [a, b, c] = points.map(|p| self.view.screen(p));
        let area = edge(a, b, c);
        if area.abs() < 1e-10 || !area.is_finite() {
            return;
        }
        let range = |i: usize| {
            let lo = a[i].min(b[i]).min(c[i]).floor() as usize;
            let hi = a[i].max(b[i]).max(c[i]).ceil() as usize;
            lo..hi.min(self.size[i])
        };
        let [za, zb, zc] = points.map(|p| {
            if self.view.perspective {
                1. / p[2]
            } else {
                p[2]
            }
        });
        // Half-open coverage prevents a transparent shared edge blending twice.
        let inclusive = |p: [f64; 2], q: [f64; 2]| {
            (p[1] < q[1] || (p[1] == q[1] && p[0] < q[0])) == (area > 0.)
        };
        let [ia, ib, ic] = [inclusive(b, c), inclusive(c, a), inclusive(a, b)];
        let columns = range(0);
        if columns.is_empty() {
            return;
        }
        for y in range(1) {
            for x in columns.clone() {
                let center = [x as f64 + 0.5, y as f64 + 0.5];
                let u = edge(b, c, center) / area;
                let v = edge(c, a, center) / area;
                let w = edge(a, b, center) / area;
                if u < 0.
                    || v < 0.
                    || w < 0.
                    || (!ia && u == 0.)
                    || (!ib && v == 0.)
                    || (!ic && w == 0.)
                {
                    continue;
                }
                let d = u * za + v * zb + w * zc;
                let z = if self.view.perspective { d.recip() } else { d };
                let i = y * self.size[0] + x;
                if z as f32 >= self.depth[i] {
                    continue;
                }
                if self.colors.is_empty() {
                    self.depth[i] = z as f32;
                    continue;
                }
                let [px, py] = self.view.offset(center);
                let k = if self.view.perspective { z } else { 1. };
                let rgb = shade(
                    finish,
                    [px * k, py * k, z],
                    normal,
                    &self.view,
                    &self.lights,
                )
                .map(|c| c as f32);
                if self.glass.is_empty() {
                    self.depth[i] = z as f32;
                    self.colors[i] = rgb;
                    self.faces[i] = key;
                } else {
                    let glass = &mut self.glass[i];
                    let alpha = finish.alpha as f32;
                    for (dst, src) in glass.rgb.iter_mut().zip(rgb) {
                        *dst += alpha * src;
                    }
                    glass.weight += alpha;
                    glass.coverage += (1. - glass.coverage) * alpha;
                    if glass.closest == 0. || (z as f32) < glass.closest {
                        glass.closest = z as f32;
                        self.faces[i] = key;
                    }
                }
            }
        }
    }

    fn resolve(&self, index: usize, background: [f32; 3]) -> [f32; 3] {
        let mut rgb = self.colors[index];
        if let Some(glass) = self.glass.get(index)
            && glass.weight > 0.
        {
            rgb = std::array::from_fn(|i| {
                rgb[i] * (1. - glass.coverage) + glass.rgb[i] * glass.coverage / glass.weight
            });
        }
        if self.mode != RenderDisplay::Shaded && self.faces[index] != 0 {
            let width = self.size[0];
            let x = index % width;
            let line = (x > 0 && self.faces[index - 1] != self.faces[index])
                || (index >= width && self.faces[index - width] != self.faces[index])
                || (x + 1 < width && self.faces[index + 1] == 0)
                || (index + width < self.faces.len() && self.faces[index + width] == 0);
            if line {
                return rgb.map(|c| 0.015 + 0.18 * c);
            }
            if self.mode == RenderDisplay::Wireframe {
                return background;
            }
        }
        rgb
    }
}

pub(super) fn render(
    scene: &Scene,
    config: &RenderScene,
    looks: &BTreeMap<EntityId, Appearance>,
    overrides: &BTreeSet<EntityId>,
    area: super::RenderArea,
) -> Result<ColorImage, String> {
    let super::RenderArea {
        size,
        frame,
        interactive,
    } = area;
    config.validate().map_err(|e| e.to_string())?;
    let pixels = size[0]
        .checked_mul(size[1])
        .filter(|count| (1..=MAX_PIXELS).contains(count))
        .ok_or("Choose a nonempty preview up to 4096 × 2160 pixels")?;
    let meshes = visible(scene, config, looks)?;
    let background = linear(config.background_rgb).map(|c| c as f32);
    // Four coverage samples for the settled preview. Large output
    // stays at native resolution to bound the depth and transparency buffers.
    let samples = if !interactive && pixels <= super::PREVIEW_PIXELS {
        2
    } else {
        1
    };
    let extent = size.map(|n| n * samples);
    let count = extent[0] * extent[1];
    let mut view = View::new(&config.camera, extent).ok_or("Invalid studio camera")?;
    // Image center is unchanged. The saved lens spans just the outlined frame.
    view.scale *= frame[1] / size[1] as f64;
    let mut finishes = BTreeMap::new();
    for f in &config.studio.finishes {
        use multicad_core::references::{self, Resolution};
        if let Some(snapshot) = scene.topology_snapshot(f.owner)
            && let Resolution::Resolved { key, .. } =
                references::resolve(&f.intent, &snapshot, snapshot.revision)
        {
            finishes.insert((f.owner, key.ordinal), f.appearance.clone());
        }
    }
    let mut canvas = Canvas {
        finishes,
        size: extent,
        lights: config
            .lights
            .iter()
            .map(|light| Light::new(light, &view))
            .collect(),
        view,
        mode: config.display,
        depth: vec![f32::INFINITY; count],
        colors: vec![background; count],
        faces: vec![0; count],
        glass: Vec::new(),
    };
    let bounds = scene.world_bounds();
    if let Some(bounds) = bounds
        && !interactive
    {
        canvas.shadows(&meshes, overrides, bounds);
    }
    let transparent = canvas.draw(&meshes, overrides);
    if let Some(bounds) = bounds {
        canvas.environment(
            config,
            bounds,
            &meshes,
            overrides,
            interactive,
            frame[1] * samples as f64,
        );
    }
    if transparent {
        canvas.glass.resize(count, Glass::default());
        canvas.draw(&meshes, overrides);
    }
    let mut image = Vec::with_capacity(pixels);
    for y in 0..size[1] {
        for x in 0..size[0] {
            let at = samples * (y * extent[0] + x);
            let mut rgb = canvas.resolve(at, background);
            if samples == 2 {
                for i in [at + 1, at + extent[0], at + extent[0] + 1] {
                    let sample = canvas.resolve(i, background);
                    for (dst, src) in rgb.iter_mut().zip(sample) {
                        *dst += src;
                    }
                }
                rgb = rgb.map(|c| c * 0.25);
            }
            let [r, g, b] = rgb.map(|c| (c.sqrt() * 255.).round() as u8);
            image.push(Color32::from_rgb(r, g, b));
        }
    }
    if let Some(focus) = config.studio.focus
        && canvas.view.perspective
        && !interactive
    {
        canvas.defocus(&mut image, focus, samples, frame[0]);
    }
    Ok(ColorImage::new(size, image))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::viewport::{Instance, SceneStamp};
    use multicad_core::model::RigidPose;
    use std::sync::Arc;

    fn camera(projection: Projection) -> RenderCamera {
        RenderCamera {
            eye_mm: [0., -100., 0.],
            target_mm: [0.; 3],
            projection,
        }
    }

    #[test]
    fn both_lenses_cast_back_through_the_projected_point() {
        for projection in [
            Projection::Perspective { fov_deg: 55. },
            Projection::Orthographic { height_mm: 80. },
        ] {
            let camera = camera(projection);
            let size = [320, 200];
            let point = [10., 20., 15.];
            let pixel = project(&camera, size, point).unwrap();
            assert!(pixel[0] > 160. && pixel[1] < 100.);
            let pick = ray(&camera, size, pixel).unwrap();
            let nearest = pick.point(dot(sub(point, pick.origin()), pick.direction()));
            assert!(sub(point, nearest).iter().all(|v| v.abs() < 1e-8));
            assert!(project(&camera, size, [0., -110., 0.]).is_none());
        }
    }

    #[test]
    fn posed_instances_use_depth_visibility_materials_and_light_color() {
        let id = EntityId::new();
        let geometry = Geometry::new(
            id,
            vec![[-30., 0., -30.], [30., 0., -30.], [0., 0., 30.]],
            vec![0, 1, 2],
            vec![0],
            Default::default(),
        )
        .unwrap();
        let [near, far] = [EntityId::new(), EntityId::new()];
        let scene = Scene::new(
            SceneStamp {
                document: EntityId::new(),
                revision: 0,
                generation: 1,
            },
            vec![Arc::new(geometry)],
            vec![
                Instance {
                    id: near,
                    geometry: id,
                    color: [255; 4],
                    transform: Transform::from_rigid_pose(RigidPose {
                        translation_mm: [0., -10., 0.],
                        ..Default::default()
                    })
                    .unwrap(),
                },
                Instance {
                    id: far,
                    geometry: id,
                    transform: Default::default(),
                    color: [0, 0, 255, 255],
                },
            ],
        )
        .unwrap();
        let mut settings = RenderScene {
            camera: camera(Projection::Orthographic { height_mm: 100. }),
            background_rgb: [27, 38, 53],
            lights: vec![],
            ..Default::default()
        };
        let mut looks = BTreeMap::from([(
            near,
            Appearance {
                color_rgba: [255, 0, 0, 255],
                ..Default::default()
            },
        )]);
        let pixel = |settings: &RenderScene, looks: &BTreeMap<_, _>| {
            let image = render(
                &scene,
                settings,
                looks,
                &BTreeSet::new(),
                super::super::RenderArea::full([40, 40]),
            )
            .unwrap();
            assert_eq!(image.pixels[0], Color32::from_rgb(27, 38, 53));
            image.pixels[820]
        };
        let dark = pixel(&settings, &looks);
        assert!(dark.r() > dark.b());
        settings.lights.push(RenderLight::Sun {
            name: "Key".into(),
            direction: [0., 1., 0.],
            strength_w_m2: 2.,
            color_rgb: [255, 0, 0],
        });
        assert!(pixel(&settings, &looks).r() > dark.r());
        settings.lights.clear();
        let lamp = |distance_mm: f64| RenderLight::Point {
            name: "Lamp".into(),
            position_mm: [0., -10. - distance_mm, 0.],
            power_w: 0.03,
            color_rgb: [255; 3],
        };
        settings.lights = vec![lamp(200.)];
        let distant = pixel(&settings, &looks);
        settings.lights = vec![lamp(80.)];
        let matte = pixel(&settings, &looks);
        assert!(matte.r() > distant.r());
        looks.get_mut(&near).unwrap().metallic = 1.;
        let metal = pixel(&settings, &looks);
        assert!(metal.g() < matte.g());
        looks.get_mut(&near).unwrap().roughness = 0.2;
        assert!(pixel(&settings, &looks).r() > metal.r());
        settings.lights.clear();
        settings.parts = vec![far];
        let blue = pixel(&settings, &looks);
        assert!(blue.b() > blue.r());
        settings.parts.clear();
        looks.get_mut(&near).unwrap().color_rgba[3] = 128;
        let mix = pixel(&settings, &looks);
        assert!(mix.r() > blue.r() && mix.b() > dark.b());
        assert!(
            render(
                &scene,
                &settings,
                &looks,
                &BTreeSet::new(),
                super::super::RenderArea::full([usize::MAX, 2])
            )
            .is_err()
        );
    }
}
