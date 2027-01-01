//! Production composition: exact native evaluation to immutable UI scenes.
use multicad_core::{
    document::{Document, EntityData, EntityId},
    materials::{Resolver, StockPattern},
    model::{EvaluationOptions, ModelEvaluationInfo, OccurrencePath, RigidPose},
    project_file::ProjectResources,
    references::{AnalyticGeometry, TopologyElement, TopologyKind},
};
use multicad_model::{
    Compiler, GeometryBackend, ModelError, ModelSnapshot, Runtime, ShapeSnapshot,
};
use multicad_ui::viewport::{self, SceneBackend, SceneReply, SceneStamp};
use std::{
    cell::{OnceCell, RefCell},
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Weak},
};
#[cfg(test)]
#[path = "modeling/architecture_authoring_tests.rs"]
mod architecture_authoring_tests;
#[path = "modeling/architecture_plan.rs"]
mod architecture_plan;
#[cfg(test)]
#[path = "modeling/curved_cutout_tests.rs"]
mod curved_cutout_tests;
#[cfg(test)]
#[path = "modeling/curved_wall_tests.rs"]
mod curved_wall_tests;
#[cfg(test)]
#[path = "modeling/ground_tests.rs"]
mod ground_tests;
#[cfg(test)]
#[path = "modeling/modeled_fence_tests.rs"]
mod modeled_fence_tests;
#[path = "modeling/opening_display.rs"]
mod opening_display;
#[cfg(test)]
#[path = "modeling/opening_display_tests.rs"]
mod opening_display_tests;
#[path = "modeling/panel_bands.rs"]
mod panel_bands;
#[cfg(test)]
#[path = "modeling/pedestal_tests.rs"]
mod pedestal_tests;
#[cfg(test)]
#[path = "modeling/planting_tests.rs"]
mod planting_tests;
#[cfg(test)]
#[path = "modeling/stairwell_tests.rs"]
mod stairwell_tests;
#[cfg(test)]
#[path = "modeling/tests.rs"]
mod tests;

pub struct Backend {
    runtime: Result<Runtime<Arc<viewport::Scene>>, String>,
    expected: Option<(u64, SceneStamp)>,
    geometry_backend: GeometryBackend,
}
impl Backend {
    fn runtime(backend: GeometryBackend) -> Result<Runtime<Arc<viewport::Scene>>, String> {
        let display = RefCell::new(DisplayCache::default());
        let architecture = RefCell::new(architecture_plan::Cache::default());
        Runtime::with_model_and_snapshot_backend(
            Compiler::default(),
            backend,
            move |document, model, snapshot, generation| {
                let mut published = scene_with_display_cache(
                    document,
                    snapshot,
                    generation,
                    &mut display.borrow_mut(),
                )?;
                if published.is_editable_model() {
                    let plan = architecture.borrow_mut().plan(document, model);
                    let published = Arc::get_mut(&mut published)
                        .expect("publication is not shared before return");
                    published.set_sheet_faces(model.sheet_authoring_faces(document));
                    use multicad_ui::sheet_pattern::Mark;
                    let mut marks = Vec::new();
                    for (part, paths) in model.sheet_weld_paths(document) {
                        marks.extend(
                            paths
                                .into_iter()
                                .map(|path| (part, Mark::Weld, path.world_mm)),
                        );
                    }
                    for (part, paths) in model.sheet_etch_strokes(document) {
                        marks.extend(
                            paths
                                .into_iter()
                                .map(|path| (part, Mark::Etch(path.side), path.world_mm)),
                        );
                    }
                    published.set_sheet_marks(marks);
                    published.set_sheet_flange_guides(model.sheet_flange_guides(document));
                    published.set_sheet_cut_previews(
                        snapshot
                            .body_sources
                            .keys()
                            .filter_map(|&part| {
                                snapshot
                                    .verified_developed_cut(part)
                                    .cloned()
                                    .map(|cut| (part, cut))
                            })
                            .collect(),
                    );
                    published.set_sheet_bend_schedules(
                        model
                            .sheet_bend_schedules(document)
                            .into_iter()
                            .map(|(part, records)| {
                                let bends = records
                                    .into_iter()
                                    .enumerate()
                                    .map(|(order, record)| multicad_ui::sheet_pattern::Bend {
                                        order,
                                        line: record.line,
                                        reference: record.reference,
                                        position: record.position,
                                        direction: record.direction,
                                        angle_deg: record.angle_deg,
                                        inside_radius_mm: record.inside_radius_mm,
                                        allowance_mm: record.allowance_mm,
                                    })
                                    .collect();
                                (part, bends)
                            })
                            .collect(),
                    );
                    published
                        .set_architecture_plan(plan)
                        .map_err(|message| ModelError {
                            entity: None,
                            message,
                        })?;
                    if multicad_core::model::welds(document).next().is_some() {
                        published.set_weld_markers(model.weld_displays(document));
                        published.set_weld_schedule_rows(
                            model
                                .weld_schedule_rows(document)
                                .map_err(|e| e.to_string()),
                        );
                    }
                }
                Ok(published)
            },
        )
    }
    pub fn new() -> Self {
        let geometry_backend = GeometryBackend::default();
        Self {
            runtime: Self::runtime(geometry_backend),
            expected: None,
            geometry_backend,
        }
    }
    /// Each backend publishes independently while exact geometry remains on
    /// one app-owned native worker across preview and canonical requests.
    pub fn factory(backend: GeometryBackend) -> Result<viewport::BackendFactory, String> {
        let owner = if backend == GeometryBackend::default() {
            Self::new().runtime?
        } else {
            Self::runtime(backend)?
        };
        Ok(Arc::new(move || {
            Box::new(Self {
                runtime: owner.fork(),
                expected: None,
                geometry_backend: backend,
            })
        }))
    }
    fn evaluate(
        &mut self,
        document: &Document,
        stamp: SceneStamp,
        options: &EvaluationOptions,
    ) -> Result<(), String> {
        if stamp.document != document.id() {
            return Err("Model scene request belongs to another document".into());
        }
        let runtime = self.runtime.as_mut().map_err(|e| e.clone())?;
        let generation =
            runtime.request_evaluation(document, stamp.revision, stamp.generation, options)?;
        self.expected = Some((generation, stamp));
        Ok(())
    }
}
impl SceneBackend for Backend {
    fn supports_fast_hardware_preview(&self) -> bool {
        self.geometry_backend == GeometryBackend::Rust
    }
    fn cancel(&mut self) {
        self.expected = None;
        if let Ok(runtime) = self.runtime.as_mut() {
            runtime.cancel();
        }
    }
    fn request(&mut self, document: &Document, stamp: SceneStamp) -> Result<(), String> {
        self.evaluate(document, stamp, &EvaluationOptions::default())
    }
    fn request_evaluation(
        &mut self,
        document: &Document,
        _resources: &ProjectResources,
        stamp: SceneStamp,
        options: &EvaluationOptions,
    ) -> Result<(), String> {
        self.evaluate(document, stamp, options)
    }
    fn request_submodel(
        &mut self,
        document: &Document,
        _resources: &ProjectResources,
        stamp: SceneStamp,
        focus: EntityId,
        options: &EvaluationOptions,
    ) -> Result<(), String> {
        if stamp.document != document.id() {
            return Err("Submodel belongs to another document".into());
        }
        let runtime = self.runtime.as_mut().map_err(|e| e.clone())?;
        let generation =
            runtime.request_submodel(document, stamp.revision, stamp.generation, focus, options)?;
        self.expected = Some((generation, stamp));
        Ok(())
    }
    fn request_sources(
        &mut self,
        document: &Document,
        _resources: &ProjectResources,
        stamp: SceneStamp,
        roots: &[multicad_core::document::EntityId],
    ) -> Result<(), String> {
        if stamp.document != document.id() {
            return Err("Source inspection belongs to another document".into());
        }
        let runtime = self.runtime.as_mut().map_err(|e| e.clone())?;
        let generation =
            runtime.request_sources(document, stamp.revision, stamp.generation, roots)?;
        self.expected = Some((generation, stamp));
        Ok(())
    }
    fn poll(&mut self) -> Option<SceneReply> {
        let (expected, stamp) = self.expected?;
        let reply = self.runtime.as_mut().ok()?.poll()?;
        if reply.generation != expected {
            return None;
        }
        self.expected = None;
        let result = reply.result.map_err(|e| e.to_string()).and_then(|scene| {
            if scene.stamp() != stamp {
                return Err("Native model publication stamp does not match its request".into());
            }
            Ok(scene)
        });
        Some(SceneReply { stamp, result })
    }
}
/// Native aid inspections as scene review data.
fn aid_reviews(
    inspections: &Result<Vec<multicad_model::AidInspection>, String>,
) -> Result<Vec<viewport::AidReview>, String> {
    let list = inspections.as_ref().map_err(Clone::clone)?;
    Ok(list
        .iter()
        .map(|a| viewport::AidReview {
            feature: a.feature,
            part: a.part,
            target: a.target.part,
            touches_target: a.target.relation != multicad_kernel::SolidPairRelation::Separated,
            target_distance_mm: a.target.distance_mm,
            crowded: a.crowded.clone(),
            issues: a.issues.clone(),
            contact_issues: a.contact_issues.clone(),
            bounds_mm: a.bounds_mm,
            exact_contact: a.exact_contact.map(|c| viewport::ExactContact {
                point_mm: c.point_mm,
                angle_deg: c.angle_deg,
            }),
        })
        .collect())
}

/// Follow the exact member origin at each level of the native compound.
/// Keeping the aggregate mesh preserves its face ordinals and pick identity.
fn assembly_face_part(
    document: &Document,
    mut component: EntityId,
    face: &TopologyElement,
) -> Option<(EntityId, Vec<EntityId>)> {
    let mut path = vec![];
    for _ in 0..=32 {
        let instances = match &document.get(component)?.data {
            EntityData::Part { .. } => return Some((component, path)),
            EntityData::Assembly { instances } => instances,
            _ => return None,
        };
        let mut members = face
            .origins
            .iter()
            .filter(|origin| origin.source == component)
            .filter_map(|origin| origin.role.strip_prefix("assembly/member/"));
        let member = EntityId::parse(members.next()?).ok()?;
        if members.next().is_some() || !instances.contains(&member) {
            return None;
        }
        let EntityData::Instance {
            component: next, ..
        } = document.get(member)?.data
        else {
            return None;
        };
        path.push(member);
        component = next;
    }
    None
}

#[derive(Default)]
struct DisplayCache {
    document: Option<EntityId>,
    entries: BTreeMap<EntityId, CachedDisplay>,
}

struct CachedDisplay {
    mesh: Weak<multicad_kernel::Mesh>,
    edges: Weak<Vec<multicad_kernel::DisplayEdge>>,
    coplanar_edges: Weak<BTreeSet<u32>>,
    points: Weak<Vec<multicad_kernel::DisplayVertex>>,
    colors: BTreeMap<u32, [u8; 4]>,
    stock: viewport::StockSurfaces,
    geometry: Weak<viewport::Geometry>,
}

#[derive(Clone, Copy)]
struct PartLook {
    color: [u8; 4],
    stock: Option<viewport::StockSurface>,
}

impl DisplayCache {
    fn prepare(&mut self, document: EntityId) {
        if self.document == Some(document) {
            self.entries.retain(|_, entry| {
                entry.mesh.strong_count() > 0 && entry.geometry.strong_count() > 0
            });
        } else {
            self.document = Some(document);
            self.entries.clear();
        }
    }

    fn geometry(
        &mut self,
        id: EntityId,
        shape: &ShapeSnapshot,
        face_colors: BTreeMap<u32, [u8; 4]>,
        stock: viewport::StockSurfaces,
    ) -> Result<Arc<viewport::Geometry>, String> {
        // The compiler shares these buffers only when re-stamping the same
        // producer result. Its topology elements stay unchanged.
        let mesh = Arc::downgrade(&shape.mesh);
        let edges = Arc::downgrade(&shape.edges);
        let coplanar_edges = Arc::downgrade(&shape.coplanar_edges);
        let points = Arc::downgrade(&shape.vertices);
        if let Some(entry) = self.entries.get(&id)
            && entry.mesh.ptr_eq(&mesh)
            && entry.edges.ptr_eq(&edges)
            && entry.coplanar_edges.ptr_eq(&coplanar_edges)
            && entry.points.ptr_eq(&points)
            && entry.colors == face_colors
            && entry.stock == stock
            && let Some(geometry) = entry.geometry.upgrade()
        {
            return Ok(geometry);
        }
        let geometry = Arc::new(
            viewport::Geometry::new_deferred(
                id,
                shape.mesh.vertices.as_chunks::<3>().0.to_vec(),
                shape.mesh.indices.clone(),
                shape.mesh.face_indices.clone(),
                shape.topology.elements.clone(),
            )?
            .with_face_colors(face_colors.clone())?
            .with_stock_surfaces(stock.clone())
            .with_topology_display(
                shape
                    .edges
                    .iter()
                    .map(|edge| viewport::DisplayEdge {
                        index: edge.index,
                        points_mm: edge.points_mm.clone(),
                    })
                    .collect(),
                shape
                    .vertices
                    .iter()
                    .map(|point| viewport::DisplayPoint {
                        index: point.index,
                        position_mm: point.position_mm,
                    })
                    .collect(),
                0.1,
            )?
            .with_coplanar_edges(shape.coplanar_edges.clone())?,
        );
        if self.entries.len() < multicad_model::MAX_MODEL_FEATURES || self.entries.contains_key(&id)
        {
            self.entries.insert(
                id,
                CachedDisplay {
                    mesh,
                    edges,
                    coplanar_edges,
                    points,
                    colors: face_colors,
                    stock,
                    geometry: Arc::downgrade(&geometry),
                },
            );
        }
        Ok(geometry)
    }
}

/// The display colour of surface bodies: reference geometry, not material.
const SURFACE_COLOR: [u8; 4] = [168, 196, 140, 255];

/// A surface body's display geometry: its sheet mesh and every boundary
/// edge, with no vertex markers.
fn surface_geometry(
    id: EntityId,
    surface: &multicad_model::SurfaceShapeSnapshot,
) -> Result<viewport::Geometry, String> {
    viewport::Geometry::new_deferred(
        id,
        surface.mesh.vertices.as_chunks::<3>().0.to_vec(),
        surface.mesh.indices.clone(),
        surface.mesh.face_indices.clone(),
        surface.topology.elements.clone(),
    )?
    .with_topology_display(
        surface
            .edges
            .iter()
            .map(|edge| viewport::DisplayEdge {
                index: edge.index,
                points_mm: edge.points_mm.clone(),
            })
            .collect(),
        vec![],
        0.1,
    )
}

pub(crate) fn scene(
    document: &Document,
    model: &ModelSnapshot,
    generation: u64,
) -> Result<Arc<viewport::Scene>, ModelError> {
    scene_with_display_cache(document, model, generation, &mut DisplayCache::default())
}

fn pedestal_face_materials(
    document: &Document,
    shape: &ShapeSnapshot,
    parameters: &OnceCell<Option<multicad_core::parameters::EvaluatedParameters>>,
) -> Result<BTreeMap<u32, EntityId>, String> {
    use multicad_core::model;
    let Some(EntityData::Feature { definition, .. }) =
        document.get(shape.producer).map(|entity| &entity.data)
    else {
        return Ok(BTreeMap::new());
    };
    if definition.type_id != model::SLAB_TYPE || definition.data.get("pedestal").is_none() {
        return Ok(BTreeMap::new());
    }
    let slab = model::read_slab(document, shape.producer).map_err(|error| error.to_string())?;
    let Some(finishes) = &slab.pedestal else {
        return Ok(BTreeMap::new());
    };
    if finishes.top_material.is_none() && finishes.side_material.is_none() {
        return Ok(BTreeMap::new());
    }
    let parameters = parameters
        .get_or_init(|| multicad_core::parameters::evaluate(document).ok())
        .as_ref()
        .ok_or("Could not evaluate the pedestal's finish surfaces")?;
    let top = model::resolve_pedestal_top(document, parameters, &slab)
        .map_err(|error| error.to_string())?;
    let tolerance = multicad_kernel::GeometryPolicy::default().linear_tolerance_mm;
    Ok(shape
        .topology
        .elements
        .iter()
        .filter(|face| face.key.kind == TopologyKind::Face)
        .filter_map(|face| {
            let material = match face.geometry {
                Some(AnalyticGeometry::Plane { frame })
                    if (frame.normal()[2].abs() - 1.).abs() <= 1e-8 =>
                {
                    if (frame.origin_mm[2] - top).abs() <= tolerance {
                        finishes.top_material
                    } else {
                        None
                    }
                }
                // A pedestal is a vertical extrusion trimmed by vertical stair
                // landing clearances. Its nonplanar faces are the curved sides.
                Some(AnalyticGeometry::Plane { frame }) if frame.normal()[2].abs() <= 1e-8 => {
                    finishes.side_material
                }
                None => finishes.side_material,
                _ => None,
            };
            material.map(|material| (face.key.ordinal, material))
        })
        .collect())
}

fn scene_with_display_cache(
    document: &Document,
    model: &ModelSnapshot,
    generation: u64,
    display: &mut DisplayCache,
) -> Result<Arc<viewport::Scene>, ModelError> {
    display.prepare(document.id());
    let invalid = |message: String| ModelError {
        entity: None,
        message,
    };
    let materials = Resolver::new(document).map_err(|e| invalid(e.to_string()))?;
    let has_stock_patterns = materials.has_stock_patterns();
    let parameters = OnceCell::new();
    let mut panel_bands = panel_bands::PanelBands::new(document, &parameters);
    // Distinguish the substrate and approximate footprint envelopes from
    // dimensioned component solids while respecting assigned appearances.
    let mut pcb_colors = BTreeMap::new();
    {
        use multicad_core::model::imports;
        for entity in imports::boards(document) {
            if let Ok(board) = imports::read_board(document, entity.id) {
                pcb_colors.insert(board.output.body, [35, 123, 88, 255]);
            }
        }
        for entity in imports::components(document) {
            if let Ok(c) = imports::read_component(document, entity.id) {
                pcb_colors.insert(
                    c.output.body,
                    if c.model.is_some() {
                        [82, 94, 110, 255]
                    } else {
                        [215, 153, 67, 255]
                    },
                );
            }
        }
    }
    let mut parts = BTreeMap::new();
    let mut part_look = |part| -> Result<PartLook, String> {
        if let std::collections::btree_map::Entry::Vacant(entry) = parts.entry(part) {
            let properties = materials.resolve(part).map_err(|e| e.to_string())?;
            let mut stock = None;
            if has_stock_patterns
                && let Some(parameters) =
                    parameters.get_or_init(|| multicad_core::parameters::evaluate(document).ok())
                && let Some((source_stock, frame)) =
                    multicad_model::stock_frame(document, parameters, model, part)
                && let pattern = materials.stock_pattern(source_stock)
                && pattern != StockPattern::MaterialColor
            {
                stock = Some(viewport::StockSurface { pattern, frame });
            }
            entry.insert(PartLook {
                color: if properties.material.is_none()
                    && properties.appearance == Default::default()
                {
                    pcb_colors
                        .get(&part)
                        .copied()
                        .unwrap_or(properties.appearance.color_rgba)
                } else {
                    properties.appearance.color_rgba
                },
                stock,
            });
        }
        Ok(parts[&part])
    };
    let part_by_producer: BTreeMap<_, _> = model
        .body_sources
        .iter()
        .map(|(&part, &producer)| (producer, part))
        .collect();
    let placement_by_producer: BTreeMap<_, _> = model
        .occurrences
        .values()
        .map(|occurrence| (occurrence.producer, occurrence))
        .collect();
    let mut geometries = model
        .shapes
        .iter()
        .map(|(id, shape)| {
            let wall_materials =
                multicad_core::model::wall_face_materials(document, &shape.topology)
                    .map_err(|e| e.to_string())?;
            let pedestal_materials = pedestal_face_materials(document, shape, &parameters)?;
            let mut palette = std::collections::BTreeMap::new();
            let mut face_colors = std::collections::BTreeMap::new();
            if let Ok(wall) = multicad_core::model::read_curtain_wall(document, *id) {
                let glazing = format!("component/{}", wall.output.body);
                for face in shape
                    .topology
                    .elements
                    .iter()
                    .filter(|e| e.key.kind == TopologyKind::Face)
                {
                    if face
                        .origins
                        .iter()
                        .any(|o| o.source == *id && o.role == glazing)
                    {
                        face_colors.insert(face.key.ordinal, opening_display::GLAZING_RGBA);
                    }
                }
            }
            let mut stock = viewport::StockSurfaces::None;
            for (face, material) in wall_materials
                .into_iter()
                .map(|(face, assignment)| (face, assignment.material))
                .chain(pedestal_materials)
            {
                if let std::collections::btree_map::Entry::Vacant(entry) = palette.entry(material) {
                    entry.insert(
                        materials
                            .resolve_material(material)
                            .map_err(|e| e.to_string())?
                            .appearance
                            .color_rgba,
                    );
                }
                face_colors.insert(face, palette[&material]);
            }
            if matches!(
                document.get(*id).map(|e| &e.data),
                Some(EntityData::Assembly { .. })
            ) {
                let mut member_stock = BTreeMap::new();
                let placement = placement_by_producer.get(id);
                let root = placement.map_or(*id, |placement| placement.instance);
                let into_geometry = placement.map_or(Some(RigidPose::default()), |placement| {
                    placement.pose.inverse().ok()
                });
                for face in shape
                    .topology
                    .elements
                    .iter()
                    .filter(|face| face.key.kind == TopologyKind::Face)
                {
                    if let std::collections::btree_map::Entry::Vacant(entry) =
                        face_colors.entry(face.key.ordinal)
                        && let Some((part, members)) = assembly_face_part(document, *id, face)
                    {
                        let look = part_look(part)?;
                        let banded = panel_bands.covers(face);
                        entry.insert(if banded {
                            panel_bands::finish(look.color)
                        } else {
                            look.color
                        });
                        if !banded
                            && let Some(surface) = look.stock
                            && let Some(into_geometry) = into_geometry
                            && let Some(leaf) = model
                                .leaf_occurrences
                                .get(&OccurrencePath { root, members })
                            && let Ok(pose) = leaf.pose.then(into_geometry)
                        {
                            member_stock.insert(
                                face.key.ordinal,
                                viewport::StockSurface {
                                    frame: surface.frame.placed(pose),
                                    ..surface
                                },
                            );
                        }
                    }
                }
                if !member_stock.is_empty() {
                    stock = viewport::StockSurfaces::Faces(member_stock);
                }
            } else if let Some(&part) = part_by_producer.get(id) {
                let look = part_look(part)?;
                let faces = || {
                    shape
                        .topology
                        .elements
                        .iter()
                        .filter(|face| face.key.kind == TopologyKind::Face)
                };
                let banded: std::collections::BTreeSet<_> = faces()
                    .filter(|face| panel_bands.covers(face))
                    .map(|face| face.key.ordinal)
                    .collect();
                for &face in &banded {
                    face_colors
                        .entry(face)
                        .or_insert_with(|| panel_bands::finish(look.color));
                }
                if let Some(surface) = look.stock {
                    stock = if banded.is_empty() {
                        viewport::StockSurfaces::Whole(surface)
                    } else {
                        viewport::StockSurfaces::Faces(
                            faces()
                                .filter(|face| !banded.contains(&face.key.ordinal))
                                .map(|face| (face.key.ordinal, surface))
                                .collect(),
                        )
                    };
                }
            }
            display.geometry(*id, shape, face_colors, stock)
        })
        .collect::<Result<Vec<_>, String>>()
        .map_err(invalid)?;
    let mut instances: Vec<_> = model
        .bodies
        .iter()
        .map(|(body, producer)| {
            let color = part_look(*body).map_err(invalid)?.color;
            Ok(viewport::Instance {
                id: *body,
                geometry: *producer,
                transform: Default::default(),
                color,
            })
        })
        .collect::<Result<Vec<_>, ModelError>>()?;
    for occurrence in model.occurrences.values() {
        // Aggregate faces carry their member colors. The instance color is the
        // fallback for any face without a resolved member.
        let color = if matches!(
            document
                .get(occurrence.component)
                .map(|entity| &entity.data),
            Some(EntityData::Assembly { .. })
        ) {
            multicad_core::materials::Appearance::default().color_rgba
        } else {
            part_look(occurrence.component).map_err(invalid)?.color
        };
        instances.push(viewport::Instance {
            id: occurrence.instance,
            geometry: occurrence.producer,
            transform: viewport::Transform::from_rigid_pose(occurrence.pose).map_err(invalid)?,
            color,
        });
    }
    // Surface bodies are open sheets: the viewport lights both sides of
    // every triangle and draws no back-face culling, so the same mesh shows
    // either side. They carry their edges and a reference colour of their own.
    for (id, surface) in &model.surface_shapes {
        geometries.push(Arc::new(surface_geometry(*id, surface).map_err(invalid)?));
        instances.push(viewport::Instance {
            id: *id,
            geometry: *id,
            transform: Default::default(),
            color: SURFACE_COLOR,
        });
    }
    let mesh_bounds = if matches!(model.scope, multicad_model::EvaluationScope::Full) {
        viewport::append_mesh_references(document, &mut geometries, &mut instances)
            .map_err(invalid)?
    } else {
        Default::default()
    };
    if let multicad_model::EvaluationScope::Sources(roots) = &model.scope {
        for root in roots {
            if model.shapes.contains_key(root)
                && !matches!(document.get(*root).map(|entity| &entity.data),
                    Some(EntityData::Feature { definition, .. }) if definition.type_id == multicad_core::model::SHEET_FLAT_SUPPORT_TYPE)
                && !instances.iter().any(|instance| instance.geometry == *root)
            {
                instances.push(viewport::Instance {
                    id: *root,
                    geometry: *root,
                    transform: Default::default(),
                    color: [145, 173, 195, 255],
                });
            }
        }
    }
    let stamp = SceneStamp {
        document: model.stamp.document,
        revision: model.stamp.revision,
        generation,
    };
    let mut native_bounds: std::collections::BTreeMap<_, _> = model
        .shapes
        .iter()
        .map(|(id, shape)| (*id, [shape.bounds.min, shape.bounds.max]))
        .collect();
    for (id, surface) in &model.surface_shapes {
        native_bounds.insert(*id, [surface.bounds.min, surface.bounds.max]);
    }
    native_bounds.extend(mesh_bounds);
    for (body, producer) in &model.body_sources {
        let bounds = model
            .shapes
            .get(producer)
            .ok_or_else(|| invalid("Native Part bounds have no current producer".into()))?
            .bounds;
        native_bounds.insert(*body, [bounds.min, bounds.max]);
    }
    for occurrence in model.occurrences.values() {
        native_bounds.insert(
            occurrence.instance,
            [occurrence.bounds.min, occurrence.bounds.max],
        );
    }
    viewport::Scene::new(stamp, geometries, instances)
        .and_then(|scene| match &model.scope {
            multicad_model::EvaluationScope::Full => Ok(scene),
            multicad_model::EvaluationScope::Submodel(focus) => scene.with_submodel_scope(*focus),
            multicad_model::EvaluationScope::Sources(roots) => {
                scene.with_source_scope(roots.clone())
            }
        })
        .and_then(|scene| scene.with_reference_aliases(model.body_sources.clone()))
        .and_then(|scene| {
            scene.with_model_evaluation(Arc::new(ModelEvaluationInfo {
                source_hash: model.stamp.source_hash,
                consumed_bodies: model.consumed_bodies.clone(),
                cut_targets: model.cut_targets.clone(),
                screw_connection_checks: model.screw_connection_checks.clone(),
            }))
        })
        .and_then(|scene| {
            scene.with_native_reference_report(model.stamp.source_hash, model.references.clone())
        })
        .and_then(|scene| {
            if !scene.is_full_model() {
                return Ok(scene);
            }
            scene.with_assembly_volumes(
                Arc::new(multicad_core::model::AssemblyEvaluationInfo {
                    source_hash: model.stamp.source_hash,
                    leaves: model
                        .leaf_occurrences
                        .values()
                        .map(|leaf| multicad_core::model::AssemblyLeafReceipt {
                            path: leaf.path.clone(),
                            component: leaf.component,
                            producer: leaf.producer,
                            pose: leaf.pose,
                        })
                        .collect(),
                }),
                |producer| model.shapes.get(&producer).map(|shape| shape.volume_mm3),
            )
        })
        .and_then(|scene| {
            if !scene.is_full_model() {
                return Ok(scene);
            }
            scene.with_transfer_evaluation(Arc::new(multicad_core::model::TransferEvaluationInfo {
                source_hash: model.stamp.source_hash,
                counts: model.transfer_counts.clone(),
            }))
        })
        .and_then(|scene| {
            scene.with_modeled_fence_evaluations(
                model.stamp.source_hash,
                model.modeled_fences.clone(),
            )
        })
        .and_then(|scene| scene.with_native_bounds(model.stamp.source_hash, native_bounds))
        .and_then(|scene| {
            // CAD-429: doors and windows inside their wall openings.
            let elements = opening_display::elements(document, model, &scene)?;
            scene.with_display_elements(elements)
        })
        .and_then(|scene| scene.with_envelope_boxes(model.envelope_boxes.clone()))
        .and_then(|scene| scene.with_plant_root_spaces(model.plant_root_spaces.clone()))
        .and_then(|scene| scene.with_guide_outlines(model.guide_outlines.clone()))
        .and_then(|scene| {
            scene.with_fdm_reviews(model.stamp.source_hash, aid_reviews(&model.fdm_aids))
        })
        .map(Arc::new)
        .map_err(invalid)
}

/// Packaged-runtime check of the canonical source → native model → display
/// adapter path. The resulting editable project is also usable for UI review.
pub fn smoke(directory: &std::path::Path) -> Result<(), String> {
    use multicad_core::{
        commands::{Actor, Channel, Session},
        constraint_sketch::source::Source,
        document::Document,
        model::{self, ExtrudeRequest},
        project_file::{self, ProjectFile},
        sketch::Datum,
        sketch_regions,
    };
    let actor = Actor::local(Channel::CommandLine);
    let (sketch, edits) =
        Source::create(Datum::Xy, "Shared profiles").map_err(|e| e.to_string())?;
    let mut document = Document::new("Parametric solids review")
        .map_err(|e| e.to_string())?
        .edited(&edits)
        .map_err(|e| e.to_string())?;
    let mut source = Source::read(&document, sketch)
        .map_err(|e| e.to_string())?
        .0;
    source
        .add_rectangle([0., 0.], [80., 60.])
        .map_err(|e| e.to_string())?;
    source
        .add_rectangle([100., 0.], [140., 40.])
        .map_err(|e| e.to_string())?;
    document = document
        .edited(
            &source
                .replace(&document, sketch)
                .map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
    let regions = sketch_regions::extract(&source);
    if !regions.diagnostics.is_empty() || regions.regions.len() != 2 {
        return Err("Canonical smoke profiles did not close".into());
    }
    let mut session = Session::new(document).map_err(|e| e.to_string())?;
    let request = ExtrudeRequest::new(
        sketch,
        regions.regions.iter().map(|r| r.intent()).collect(),
        Default::default(),
    );
    let prepared =
        model::prepare_extrude(&session, 0, actor, &request).map_err(|e| e.to_string())?;
    let exact = Compiler::default()
        .compile(prepared.prepared.document(), 0)
        .map_err(|e| e.to_string())?;
    if exact.snapshot().bodies.len() != 2
        || (exact
            .snapshot()
            .shapes
            .values()
            .map(|s| s.volume_mm3)
            .sum::<f64>()
            - 64000.)
            .abs()
            > 1e-5
    {
        return Err("Canonical native model volume/identity smoke check failed".into());
    }
    // The same exact candidate is committed only after native validation.
    session
        .commit(prepared.prepared)
        .map_err(|e| e.to_string())?;
    let exact = Compiler::default()
        .compile(session.document(), session.revision())
        .map_err(|e| e.to_string())?;
    let display = scene(session.document(), exact.snapshot(), 1).map_err(|e| e.to_string())?;
    if display.reference_instances().len() != 2 {
        return Err("Native model display lost a Part".into());
    }
    for (index, producer) in exact.snapshot().bodies.values().enumerate() {
        exact
            .solid(*producer)
            .ok_or("Model lost an exact producer")?
            .write_step(&directory.join(format!("parametric-body-{}.step", index + 1)))
            .map_err(|e| e.to_string())?;
    }
    let project = ProjectFile::new(session.document().clone())?;
    let mut bytes = Vec::new();
    project_file::write(&project, &mut bytes, Default::default())?;
    std::fs::write(directory.join("parametric-solids.tcd"), bytes).map_err(|e| e.to_string())?;
    std::fs::write(directory.join("parametric-solids.txt"),"Canonical shared sketch; two independent native B-reps; checked preview/commit; viewport adapter; editable project and exact STEP bodies: passed\n").map_err(|e|e.to_string())?;
    Ok(())
}
