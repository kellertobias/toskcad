//! Cached viewport-only cut. Keep the canonical mesh, instance identity,
//! analytic references and stock frames available to modeling tools.
use super::*;
use crate::viewport::SectionPlane;
use multicad_core::{
    document::{Document, EntityData},
    hierarchy::{self, Index},
    materials::{HatchPattern, HatchStyle, Resolver},
};
use multicad_rust_kernel::section_hatch::{self as hatch, Pattern, Stroke};

pub(super) const CAP: u32 = 100_000; // source ordinals are strictly below this
type Segment = [[f64; 2]; 2];

fn expand(doc: &Document, sources: &BTreeSet<EntityId>) -> Result<BTreeSet<EntityId>, String> {
    let index = Index::new(doc).map_err(|e| e.to_string())?;
    let mut pending: Vec<_> = sources.iter().copied().collect();
    let mut result = BTreeSet::new();
    while let Some(id) = pending.pop() {
        if !result.insert(id) {
            continue;
        }
        if id == doc.id()
            || doc
                .get(id)
                .is_some_and(|e| hierarchy::container_kind(&e.data).is_some())
        {
            pending.extend(
                index
                    .children((id != doc.id()).then_some(id))
                    .map_err(|e| e.to_string())?,
            );
        }
    }
    Ok(result)
}
fn component(doc: &Document, id: EntityId) -> EntityId {
    match doc.get(id).map(|e| &e.data) {
        Some(EntityData::Instance { component, .. }) => *component,
        _ => id,
    }
}

impl Scene {
    pub(crate) fn display_geometry(&self, i: &Instance) -> &Arc<Geometry> {
        self.cut_meshes
            .get(&i.id)
            .unwrap_or_else(|| &self.geometries[&i.geometry])
    }
    pub(in crate::viewport) fn cut_meshes(&self) -> impl Iterator<Item = &Arc<Geometry>> {
        self.cut_meshes.values()
    }
    pub(crate) fn sectioned(
        &self,
        doc: &Document,
        plane: SectionPlane,
        scope: Option<&BTreeSet<EntityId>>,
    ) -> Result<Arc<Self>, String> {
        if self.stamp.document != doc.id() {
            return Err("The section belongs to another document".into());
        }
        let mut ids = scope
            .map(|ids| expand(doc, ids))
            .transpose()?
            .unwrap_or_default();
        // Saved-feature tools can expose a predecessor producer directly
        // in place of its body. Keep that body in the captured cut scope.
        if let SceneScope::Sources(roots) = &self.scope {
            for id in ids.clone() {
                if let Some(EntityData::Part { features, .. }) = doc.get(id).map(|e| &e.data) {
                    ids.extend(features.iter().filter(|f| roots.contains(f)).copied());
                }
            }
        }
        let all = scope.is_none();
        let mut view = self.clone();
        let mut visible = Vec::new();
        let mut whole = BTreeSet::new();
        let [nx, ny, nz, _] = plane.coefficients();
        let near = [nx, ny, nz].map(|n| usize::from(n < 0.));
        let mut hatches = SectionHatches {
            materials: Some(Resolver::new(doc).map_err(|e| e.to_string())?),
            budget: hatch::Budget::default(),
            // Use one physical pitch across a building, independent of camera zoom.
            spacing: self.world_bounds().map_or(3., |[lo, hi]| {
                sub(hi, lo).into_iter().fold(0., f64::max) / 125.
            }),
        };
        for i in self.instances.iter() {
            let part = component(doc, i.id);
            let full =
                all || ids.contains(&i.id) || ids.contains(&part) || ids.contains(&i.geometry);
            if full {
                whole.insert(i.id);
                // While scrubbing a storey, skip topology and triangle walks on
                // other floors. Test the two extreme corners along the normal
                // in world space. Keep touching and partial cuts on the exact path.
                let bounds = self.display_instance_bounds(i);
                if plane.signed(std::array::from_fn(|k| bounds[near[k]][k])) > 1e-6 {
                    visible.push(i.clone());
                    continue;
                }
                if plane.signed(std::array::from_fn(|k| bounds[1 - near[k]][k])) < -1e-6 {
                    continue;
                }
            }
            let source = &self.geometries[&i.geometry];
            if !full
                && !matches!(
                    doc.get(part).map(|e| &e.data),
                    Some(EntityData::Assembly { .. })
                )
            {
                visible.push(i.clone());
                continue;
            }
            let layers = multicad_core::model::wall_face_materials(
                doc,
                &self.geometry_snapshot(i.geometry).unwrap(),
            )
            .map_err(|e| e.to_string())?;
            let mut regions = BTreeMap::new();
            // The same inner member can occur under several placements.
            // Isolate each path and layer, including repeated use of a wall type.
            let mut keys = BTreeMap::new();
            for element in &source.topology {
                let mut leaf = part;
                let mut path = Vec::new();
                let mut included = full;
                for _ in 0..32 {
                    let Some(member) = element
                        .origins
                        .iter()
                        .filter(|o| o.source == leaf)
                        .find_map(|o| {
                            EntityId::parse(o.role.strip_prefix("assembly/member/")?).ok()
                        })
                    else {
                        break;
                    };
                    path.push(member);
                    leaf = component(doc, member);
                    included |= ids.contains(&member) || ids.contains(&leaf);
                }
                if included {
                    let layer = layers
                        .get(&element.key.ordinal)
                        .filter(|_| element.key.kind == TopologyKind::Face);
                    let next = keys.len();
                    let index = *keys
                        .entry((path, layer.map(|l| (l.wall, l.layer))))
                        .or_insert(next);
                    regions.insert(element.key, (index, layer.map_or(leaf, |l| l.material)));
                }
            }
            if !full && regions.is_empty() {
                visible.push(i.clone());
                continue;
            }
            if let Some(mesh) = clip_mesh(source, i.transform, plane, full, &regions, &mut hatches)?
            {
                if !Arc::ptr_eq(&mesh, source) {
                    view.cut_meshes.insert(i.id, mesh);
                }
                visible.push(i.clone());
            }
        }
        let mut elements = vec![];
        for e in self.display_elements() {
            let Some(host) = visible.iter().find(|i| i.id == e.host) else {
                continue;
            };
            let mut element = e.clone();
            if whole.contains(&e.host) || ids.contains(&e.id) {
                let Some(mesh) = clip_mesh(
                    &e.geometry,
                    host.transform,
                    plane,
                    true,
                    &BTreeMap::new(),
                    &mut hatches,
                )?
                else {
                    continue;
                };
                element.geometry = mesh;
            }
            elements.push(element);
        }
        view.display_elements = elements.into();
        view.instances = visible.into();
        Ok(Arc::new(view))
    }
}

type Regions = BTreeMap<TopologyKey, (usize, EntityId)>;

struct SectionHatches<'a> {
    materials: Option<Resolver<'a>>,
    budget: hatch::Budget,
    spacing: f64,
}

fn triangle(g: &mut Geometry, vertices: [Point; 3], face: u32) {
    let start = g.vertices.len() as u32;
    g.indices.extend([start, start + 1, start + 2]);
    g.vertices.extend(vertices);
    g.triangle_faces.push(face);
}

impl Geometry {
    /// Studio works on posed assembly leaves and has no document on its render
    /// thread. Use the same capped section as Model with a uniform hatch.
    pub(crate) fn render_section(
        self: &Arc<Self>,
        pose: Transform,
        plane: SectionPlane,
        spacing: f64,
        budget: &mut hatch::Budget,
    ) -> Result<Option<Arc<Self>>, String> {
        let mut hatches = SectionHatches {
            materials: None,
            budget: std::mem::take(budget),
            spacing,
        };
        let result = clip_mesh(self, pose, plane, true, &Regions::new(), &mut hatches);
        *budget = hatches.budget;
        result
    }
    pub(crate) fn is_section_face(face: u32) -> bool {
        face >= CAP
    }
}

fn clip_mesh(
    source: &Arc<Geometry>,
    pose: Transform,
    plane: SectionPlane,
    whole: bool,
    regions: &Regions,
    hatches: &mut SectionHatches<'_>,
) -> Result<Option<Arc<Geometry>>, String> {
    // Use producer coordinates throughout, including for patterned stock.
    let [x, y, z, offset] = plane.coefficients();
    let normal = pose
        .inverse_ray(Ray {
            origin: [0.; 3],
            direction: [x, y, z],
        })
        .direction;
    let local = SectionPlane::new(normal, offset - dot(pose.translation, [x, y, z]))?;
    let distances: Vec<_> = source.vertices.iter().map(|&v| local.signed(v)).collect();
    if distances.iter().all(|d| *d >= 0.) {
        return Ok(Some(source.clone()));
    }
    if whole && distances.iter().all(|d| *d <= 0.) {
        return Ok(None);
    }
    let mut g = Geometry {
        id: EntityId::new(),
        vertices: vec![],
        indices: vec![],
        triangle_faces: vec![],
        face_colors: source.face_colors.clone(),
        stock_surfaces: source.stock_surfaces.clone(),
        topology: source.topology.clone(),
        picking: OnceLock::new(),
        mesh_bounds: OnceLock::new(),
        edges: vec![],
        coplanar_edges: source.coplanar_edges.clone(),
        points: vec![],
        display_error_mm: source.display_error_mm,
        mesh_reference: source.mesh_reference,
    };
    let frame = CutFrame::new(normal, local.coefficients()[3]);
    let mut contours: BTreeMap<_, Vec<Segment>> = BTreeMap::new();
    // Reject a completely removed member even if its last face coincides
    // with the plane and an unselected sibling survives in the same mesh.
    let mut retained = BTreeSet::new();
    let mut hidden = BTreeSet::new();
    for (&face, tri) in source
        .triangle_faces
        .iter()
        .zip(source.indices.as_chunks::<3>().0)
    {
        if let Some(region) = regions.get(&TopologyKey {
            kind: TopologyKind::Face,
            ordinal: face,
        }) {
            if tri.iter().any(|&i| distances[i as usize] > 0.) {
                retained.insert(region.0);
            } else {
                hidden.insert(region.0);
            }
        }
    }
    hidden.retain(|id| !retained.contains(id));
    for (&face, tri) in source
        .triangle_faces
        .iter()
        .zip(source.indices.as_chunks::<3>().0)
    {
        let key = TopologyKey {
            kind: TopologyKind::Face,
            ordinal: face,
        };
        let vertices = tri.map(|i| source.vertices[i as usize]);
        let region = regions.get(&key);
        if region.is_some_and(|r| !retained.contains(&r.0)) {
            continue;
        }
        let d = tri.map(|i| distances[i as usize]);
        if (!whole && region.is_none()) || d.iter().all(|x| *x >= 0.) {
            triangle(&mut g, vertices, face);
            continue;
        }
        let mut clipped = [[0.; 3]; 4];
        let mut count = 0;
        let mut ends = Vec::with_capacity(2);
        for i in 0..3 {
            let j = (i + 1) % 3;
            if d[i] >= 0. {
                clipped[count] = vertices[i];
                count += 1;
            }
            if (d[i] < 0.) != (d[j] < 0.) {
                let t = d[i] / (d[i] - d[j]);
                let p =
                    std::array::from_fn(|k| vertices[i][k] + t * (vertices[j][k] - vertices[i][k]));
                clipped[count] = p;
                count += 1;
                ends.push(frame.project(p));
            }
        }
        for i in 2..count {
            let [a, b, c] = [clipped[0], clipped[i - 1], clipped[i]];
            if a != b && b != c && a != c {
                triangle(&mut g, [a, b, c], face);
            }
        }
        if let [a, b] = ends.as_slice()
            && a != b
        {
            let key = region.copied().unwrap_or((usize::MAX, source.id));
            contours.entry(key).or_default().push([*a, *b]);
        }
    }
    if g.indices.is_empty() {
        return Ok(None);
    }
    let selected = |kind, ordinal| whole || regions.contains_key(&TopologyKey { kind, ordinal });
    let removed = |kind, ordinal| {
        regions
            .get(&TopologyKey { kind, ordinal })
            .is_some_and(|(key, _)| hidden.contains(key))
    };
    for edge in &source.edges {
        if removed(TopologyKind::Edge, edge.index) {
            continue;
        }
        if !selected(TopologyKind::Edge, edge.index) {
            g.edges.push(edge.clone());
            continue;
        }
        for pair in edge.points_mm.windows(2) {
            if let Some(segment) = local.clip_segment(pair[0], pair[1]) {
                g.edges.push(DisplayEdge {
                    index: edge.index,
                    points_mm: segment.into(),
                });
            }
        }
    }
    g.points.extend(
        source
            .points
            .iter()
            .filter(|p| {
                !removed(TopologyKind::Vertex, p.index)
                    && (!selected(TopologyKind::Vertex, p.index) || local.contains(p.position_mm))
            })
            .cloned(),
    );
    for ((_, id), boundary) in contours {
        let style = hatches.materials.as_ref().and_then(|materials| {
            materials
                .resolve_material(id)
                .or_else(|_| materials.resolve(id))
                .ok()
                .and_then(|p| p.hatch)
        });
        frame.cap(
            &mut g,
            &boundary,
            style,
            hatches.spacing,
            &mut hatches.budget,
        )?;
    }
    Ok(Some(Arc::new(g)))
}

struct CutFrame {
    origin: Point,
    u: Point,
    v: Point,
    normal: Point,
}
impl CutFrame {
    fn new(normal: Point, offset: f64) -> Self {
        let seed = if normal[0].abs() < 0.9 {
            [1., 0., 0.]
        } else {
            [0., 1., 0.]
        };
        // Measure zero degrees from projected +X in a plan. Reversing
        // visibility must not mirror the material pattern.
        let raw = sub(seed, normal.map(|v| v * dot(seed, normal)));
        let basis = if normal
            .iter()
            .rev()
            .find(|v| v.abs() > 1e-10)
            .is_some_and(|v| *v < 0.)
        {
            normal.map(|v| -v)
        } else {
            normal
        };
        let u = raw.map(|v| v / dot(raw, raw).sqrt());
        Self {
            origin: normal.map(|v| v * offset),
            u,
            v: cross(basis, u),
            normal,
        }
    }
    fn project(&self, p: Point) -> [f64; 2] {
        // Adjacent triangles may intersect a shared edge in opposite directions.
        // Match their endpoints before feeding the planar even-odd hatcher.
        [dot(p, self.u), dot(p, self.v)].map(|v| (v * 1e6).round() / 1e6)
    }
    fn lift(&self, [x, y]: [f64; 2], bias: f64) -> Point {
        std::array::from_fn(|i| {
            self.origin[i] + self.u[i] * x + self.v[i] * y - self.normal[i] * bias
        })
    }
    fn line(&self, g: &mut Geometry, [a, b]: Segment, width: f64, face: u32) {
        let [dx, dy] = [b[0] - a[0], b[1] - a[1]];
        let length = (dx * dx + dy * dy).sqrt();
        if length <= 1e-8 {
            return;
        }
        let delta = [-dy, dx].map(|v| v * width * 0.5 / length);
        let [p, q, r, s] = [(a, 1.), (a, -1.), (b, -1.), (b, 1.)].map(|(center, sign)| {
            self.lift(std::array::from_fn(|i| center[i] + sign * delta[i]), 0.01)
        });
        triangle(g, [p, q, r], face);
        triangle(g, [p, r, s], face);
    }
    fn cap(
        &self,
        g: &mut Geometry,
        boundary: &[Segment],
        style: Option<HatchStyle>,
        fallback_spacing: f64,
        budget: &mut hatch::Budget,
    ) -> Result<(), String> {
        let automatic = style.is_none();
        let style = style.unwrap_or_default();
        let pattern = match style.pattern {
            HatchPattern::None => Pattern::None,
            HatchPattern::Solid => Pattern::Solid,
            HatchPattern::Lines => Pattern::Lines,
            HatchPattern::Cross => Pattern::Cross,
            HatchPattern::Alternating => Pattern::Alternating,
            HatchPattern::Dots => Pattern::Dots,
            HatchPattern::SmallCrosses => Pattern::SmallCrosses,
            HatchPattern::Brick => Pattern::Brick,
            HatchPattern::Concrete => Pattern::Concrete,
            HatchPattern::Grass => Pattern::Grass,
        };
        let mut min = [f64::INFINITY; 2];
        let mut max = [f64::NEG_INFINITY; 2];
        for p in boundary.iter().flatten() {
            for k in 0..2 {
                min[k] = min[k].min(p[k]);
                max[k] = max[k].max(p[k]);
            }
        }
        // Drawing patterns have paper-space units. Keep the 3D illustration
        // legible for architectural walls as well as small machined parts.
        let span = (max[0] - min[0]).max(max[1] - min[1]);
        // Only a missing assignment gets diagonal lines. An explicit No hatch
        // stays blank. Limit the pitch for small items like bathroom fittings.
        let scale = if automatic {
            fallback_spacing.clamp(span / 150., span / 8.).max(1e-5) / style.spacing_mm
        } else {
            (span / 350.).clamp(1., 25.)
        };
        // Symbol lattices test every cell in their rotated bounding box.
        // Bound density so that a large room does not exhaust the shared budget.
        let divisions = match pattern {
            Pattern::Grass | Pattern::Concrete | Pattern::SmallCrosses => 40.,
            Pattern::Lines | Pattern::Cross => 300.,
            _ => 80.,
        };
        let width = style.line_width_mm.max(if automatic { 0.5 } else { 0.35 }) * scale;
        let options = hatch::Options {
            angle_rad: style.angle_deg.to_radians(),
            spacing_mm: (style.spacing_mm * scale).max(span / divisions),
            line_width_mm: width,
            tolerance_mm: 1e-7,
            stroke_limit: 100_000,
        };
        let fill = match hatch::hatch_with_budget(boundary, Pattern::Solid, options, budget) {
            Ok(strokes) => strokes,
            // Open display surfaces have no enclosed region to fill.
            Err(hatch::HatchError::Invalid) => return Ok(()),
            Err(hatch::HatchError::Limit) => {
                return Err("Section fill exceeds display budget".into());
            }
        };
        let base = CAP + g.face_colors.len() as u32;
        let [red, green, blue] = style.color_rgb.unwrap_or([48, 54, 60]);
        let ink = [red, green, blue, 255];
        g.face_colors.insert(
            base,
            if pattern == Pattern::Solid {
                ink
            } else {
                [238, 235, 223, 255]
            },
        );
        g.face_colors.insert(base + 1, ink);
        g.face_colors.insert(base + 2, [28, 33, 40, 255]);
        for stroke in fill {
            if let Stroke::Triangle(t) = stroke {
                triangle(g, t.map(|p| self.lift(p, 0.)), base);
            }
        }
        if !matches!(pattern, Pattern::None | Pattern::Solid) {
            let strokes = hatch::hatch_with_budget(boundary, pattern, options, budget)
                .map_err(|_| "Section hatch exceeds display budget or has invalid spacing")?;
            for stroke in strokes {
                if let Stroke::Line(line) = stroke {
                    self.line(g, line, width, base + 1);
                }
            }
        }
        for &line in boundary {
            self.line(g, line, width.max(0.55 * scale), base + 2);
        }
        Ok(())
    }
}

#[cfg(test)]
pub(in crate::viewport) mod tests;
