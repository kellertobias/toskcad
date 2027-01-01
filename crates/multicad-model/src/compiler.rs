use multicad_core::{
    document::{Document, EntityData, EntityId},
    manufacturing::PlanarContours,
    model::{self, CutTargetProbeResult, Operation},
    project_file::ContentHash,
    references::{self, Origin, ReferenceReport, TopologySnapshot},
    sketch_regions::{Extraction, RegionIntent, RegionQueries},
};
use multicad_kernel::{
    Bounds, CurvedEdge2d, CurvedProfile, DisplayEdge, DisplayVertex, GeometryErrorKind,
    GeometryPolicy, Mesh, MeshOptions, NativeRegionQueries, PlaneFrame, RevolutionAxis, Solid,
    TopologyDisplay,
};
use multicad_solver::SketchEvaluationContext;
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    rc::Rc,
    sync::Arc,
};
#[path = "advanced_profiles.rs"]
mod advanced_profiles;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModelStamp {
    pub document: EntityId,
    pub revision: u64,
    pub source_hash: ContentHash,
}
#[derive(Clone, Debug)]
pub struct ShapeSnapshot {
    pub producer: EntityId,
    pub bounds: Bounds,
    pub volume_mm3: f64,
    pub solid_count: u32,
    pub mesh: Arc<Mesh>,
    pub topology: TopologySnapshot,
    pub edges: Arc<Vec<DisplayEdge>>,
    pub coplanar_edges: Arc<BTreeSet<u32>>,
    pub vertices: Arc<Vec<DisplayVertex>>,
}
/// One surface body as published for display, picking and inspection. A
/// surface has area and no volume; it is never a physical Part.
#[derive(Clone, Debug)]
pub struct SurfaceShapeSnapshot {
    pub producer: EntityId,
    /// The STEP import the surface came from.
    pub source: EntityId,
    pub bounds: Bounds,
    pub area_mm2: f64,
    /// Triangles about each face's stated normal; draw both sides.
    pub mesh: Arc<Mesh>,
    pub topology: TopologySnapshot,
    pub edges: Arc<Vec<DisplayEdge>>,
    /// Ordinals of the edges on the sheet's free border.
    pub border_edges: Vec<u32>,
}
/// Source inspection is deliberately incomplete and cannot authorize a full-model operation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EvaluationScope {
    Full,
    Sources(Vec<EntityId>),
    /// An editable focus, never a full-document manufacturing receipt.
    Submodel(EntityId),
}
#[derive(Clone, Debug)]
pub struct ModelSnapshot {
    pub screw_connection_checks: Vec<crate::ScrewConnectionCheck>,
    pub scope: EvaluationScope,
    pub stamp: ModelStamp,
    /// Includes upstream producers needed by attached sketches and repair.
    pub shapes: BTreeMap<EntityId, Arc<ShapeSnapshot>>,
    /// Canonical Part identity to its final unsuppressed producing feature.
    pub bodies: BTreeMap<EntityId, EntityId>,
    /// Current canonical Part definitions, including consumed tool geometry.
    /// These are reference sources, not additional physical output occurrences.
    pub body_sources: BTreeMap<EntityId, EntityId>,
    /// Explicit occurrence poses/world topology; component meshes remain shared.
    pub occurrences: BTreeMap<EntityId, Arc<crate::OccurrenceSnapshot>>,
    /// Final physical Part leaves only; source definitions are accessed explicitly.
    pub leaf_occurrences: BTreeMap<model::OccurrencePath, Arc<crate::LeafOccurrenceSnapshot>>,
    /// Canonical tool Parts retained as source/history but consumed by an
    /// unsuppressed Boolean rather than emitted as independent final bodies.
    pub consumed_bodies: BTreeSet<EntityId>,
    /// Optional derived query receipts for this exact evaluation request.
    pub cut_targets: Vec<CutTargetProbeResult>,
    /// Actual native transfer profile count by evaluated receiving feature.
    pub transfer_counts: BTreeMap<EntityId, usize>,
    pub modeled_fences: BTreeMap<EntityId, model::ModeledFenceEvaluation>,
    pub references: ReferenceReport,
    /// Service envelope boxes in world millimeters (bottom four corners then
    /// top four), for display. Clearance checks use `Model::envelopes`.
    pub envelope_boxes: BTreeMap<EntityId, [[f64; 3]; 8]>,
    /// Placed plants with a plan supplied by their pinned native template.
    pub plant_occurrences: BTreeSet<EntityId>,
    /// Root-space cylinders below tree occurrences, for planning display only.
    pub plant_root_spaces: BTreeMap<EntityId, multicad_core::plants::PlantRootSpace>,
    /// Drawing guide outlines (cut planes, section and elevation frames) as
    /// closed four-corner loops in world millimeters, for display.
    pub guide_outlines: BTreeMap<EntityId, Vec<[[f64; 3]; 4]>>,
    /// Cabinetry panel frames by panel feature: thickness runs along u × v.
    pub panel_frames: BTreeMap<EntityId, PlaneFrame>,
    /// Solved weldment member path segments by member feature.
    pub member_paths: BTreeMap<EntityId, model::PathSegment>,
    /// Sheet-metal base layouts by sheet feature.
    pub sheet_layouts: BTreeMap<EntityId, crate::sheet_metal::SheetLayout>,
    /// FDM aid inspections of a full evaluation, so a preview can show and
    /// gate an aid's contacts; an inspection failure is kept as its message.
    pub fdm_aids: Result<Vec<crate::AidInspection>, String>,
    /// Surface bodies by their `import.step_surface` entity: reference
    /// bodies beside the physical Parts, absent from `shapes` and `bodies`.
    pub surface_shapes: BTreeMap<EntityId, Arc<SurfaceShapeSnapshot>>,
}
impl ModelSnapshot {
    /// A complete, exact developed-contour proof already built by the
    /// current compatible cut feature, without a new kernel operation.
    pub fn verified_developed_cut(&self, part: EntityId) -> Option<&PlanarContours> {
        if self.scope != EvaluationScope::Full || self.consumed_bodies.contains(&part) {
            return None;
        }
        let head = self.body_sources.get(&part)?;
        self.sheet_layouts.get(head)?.developed.as_ref()
    }

    pub fn transfer_evaluation(&self) -> model::TransferEvaluationInfo {
        model::TransferEvaluationInfo {
            source_hash: self.stamp.source_hash,
            counts: self.transfer_counts.clone(),
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelError {
    pub entity: Option<EntityId>,
    pub message: String,
}
impl fmt::Display for ModelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(id) = self.entity {
            write!(f, "{id}: ")?;
        }
        f.write_str(&self.message)
    }
}
impl std::error::Error for ModelError {}
pub(crate) fn error(entity: Option<EntityId>, message: impl fmt::Display) -> ModelError {
    ModelError {
        entity,
        message: message.to_string(),
    }
}
/// Whether an evaluation error reports an interrupted (superseded) request
/// rather than a problem with the model source.
pub fn is_superseded(error: &ModelError) -> bool {
    error.message.ends_with("superseded")
}
pub(crate) fn checkpoint(interrupt: Option<&dyn Fn() -> bool>) -> Result<(), ModelError> {
    if interrupt.is_some_and(|f| f()) {
        Err(error(None, "Model evaluation superseded"))
    } else {
        Ok(())
    }
}

struct Profiles<'a> {
    context: &'a SketchEvaluationContext<'a>,
    references: Option<references::ReferenceInspector>,
    queries: &'a dyn RegionQueries,
    body_heads: &'a BTreeMap<EntityId, EntityId>,
    policy: GeometryPolicy,
    cache: BTreeMap<(EntityId, SketchRegionMode), (multicad_core::sketch::Frame, Extraction)>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum SketchRegionMode {
    CylinderChart,
    Supported,
    Authored,
}

impl<'a> Profiles<'a> {
    fn get(
        &mut self,
        sketch: EntityId,
        intent: &RegionIntent,
        feature: EntityId,
        solids: &BTreeMap<EntityId, Solid>,
        topologies: &BTreeMap<EntityId, TopologySnapshot>,
        interrupt: Option<&dyn Fn() -> bool>,
    ) -> Result<(CurvedProfile, Vec<Origin>), ModelError> {
        self.sketch_region(
            (sketch, intent),
            feature,
            solids,
            topologies,
            interrupt,
            SketchRegionMode::Supported,
        )
    }

    fn sketch_region(
        &mut self,
        source: (EntityId, &RegionIntent),
        feature: EntityId,
        solids: &BTreeMap<EntityId, Solid>,
        topologies: &BTreeMap<EntityId, TopologySnapshot>,
        interrupt: Option<&dyn Fn() -> bool>,
        mode: SketchRegionMode,
    ) -> Result<(CurvedProfile, Vec<Origin>), ModelError> {
        let (sketch, intent) = source;
        if mode != SketchRegionMode::CylinderChart
            && multicad_core::sketch::cylinder::support(self.context.document(), sketch).is_some()
        {
            return Err(error(
                Some(feature),
                "This operation requires a planar profile. A cylinder sketch cannot be flattened.",
            ));
        }
        let key = (sketch, mode);
        let external = self.external_sources(solids, topologies);
        if let std::collections::btree_map::Entry::Vacant(entry) = self.cache.entry(key) {
            let evaluated = Self::evaluate_sketch(
                self.context,
                &mut self.references,
                &external,
                sketch,
                interrupt,
            )?;
            let regions = match mode {
                SketchRegionMode::Supported => {
                    evaluated.regions_with_queries_and_interrupt(self.queries, interrupt)
                }
                SketchRegionMode::Authored | SketchRegionMode::CylinderChart => {
                    evaluated.authored_regions_with_queries_and_interrupt(self.queries, interrupt)
                }
            }
            .map_err(|e| error(e.source, e))?;
            entry.insert((evaluated.frame, regions));
        }
        let (frame, regions) = &self.cache[&key];
        let region = regions.resolve(intent).ok_or_else(|| {
            error(
                Some(feature),
                "Selected profile changed or is no longer closed; reselect its boundary and holes",
            )
        })?;
        let origins = region
            .outer
            .edges
            .iter()
            .chain(region.holes.iter().flat_map(|h| &h.edges))
            .map(|edge| Origin {
                source: edge.authored,
                role: edge
                    .fragment
                    .map(|hash| format!("profile.edge.{hash}"))
                    .unwrap_or_else(|| "profile.edge".into()),
            })
            .collect();
        Ok((
            NativeRegionQueries::profile(
                region,
                PlaneFrame {
                    origin: frame.origin,
                    u: frame.u,
                    v: frame.v,
                },
            ),
            origins,
        ))
    }
    fn external_sources<'s>(
        &self,
        solids: &'s BTreeMap<EntityId, Solid>,
        topologies: &'s BTreeMap<EntityId, TopologySnapshot>,
    ) -> crate::external::Sources<'s>
    where
        'a: 's,
    {
        crate::external::Sources {
            document: self.context.document(),
            revision: self.context.stamp().revision,
            parameters: self.context.parameters(),
            body_heads: self.body_heads,
            solids,
            topologies,
            policy: self.policy,
        }
    }

    fn evaluate_sketch(
        context: &SketchEvaluationContext<'_>,
        references: &mut Option<references::ReferenceInspector>,
        external: &crate::external::Sources<'_>,
        sketch: EntityId,
        interrupt: Option<&dyn Fn() -> bool>,
    ) -> Result<multicad_solver::EvaluatedSketch, ModelError> {
        let report =
            Self::sketch_reference_report(context, references, external, sketch, interrupt)?;
        context
            .evaluate(sketch, Some(&report), interrupt)
            .map_err(|e| error(e.source, e))
    }

    fn sketch_reference_report(
        context: &SketchEvaluationContext<'_>,
        references: &mut Option<references::ReferenceInspector>,
        external: &crate::external::Sources<'_>,
        sketch: EntityId,
        interrupt: Option<&dyn Fn() -> bool>,
    ) -> Result<multicad_core::references::ReferenceReport, ModelError> {
        let mut report = references
            .get_or_insert_with(|| {
                references::ReferenceInspector::new(context.document(), context.stamp().revision)
            })
            .inspect(external.topologies);
        external.populate(&mut report, Some(sketch), interrupt)?;
        Ok(report)
    }

    fn wall_route(
        &mut self,
        route: &model::WallRoute,
        feature: EntityId,
        solids: &BTreeMap<EntityId, Solid>,
        topologies: &BTreeMap<EntityId, TopologySnapshot>,
        interrupt: Option<&dyn Fn() -> bool>,
    ) -> Result<model::ResolvedWallRoute, ModelError> {
        let curves = match route {
            model::WallRoute::Drawn { curves } => curves.clone(),
            model::WallRoute::Sketch { sketch, .. } => {
                let (frame, solved) = self.route_sketch(*sketch, solids, topologies, interrupt)?;
                let curves = route
                    .selected_curves(&solved)
                    .map_err(|e| error(Some(feature), e))?;
                model::horizontal_route_curves(curves, frame)
                    .map_err(|e| error(Some(*sketch), e))?
            }
        };
        model::resolve_wall_route(&curves).map_err(|e| error(Some(feature), e))
    }

    fn route_sketch(
        &mut self,
        sketch: EntityId,
        solids: &BTreeMap<EntityId, Solid>,
        topologies: &BTreeMap<EntityId, TopologySnapshot>,
        interrupt: Option<&dyn Fn() -> bool>,
    ) -> Result<
        (
            multicad_core::sketch::Frame,
            Vec<multicad_core::sketch::Geometry>,
        ),
        ModelError,
    > {
        let external = self.external_sources(solids, topologies);
        let source = self.context.document();
        let legacy = matches!(source.get(sketch).map(|e| &e.data),
            Some(EntityData::Sketch { definition, .. }) if definition.type_id == multicad_core::sketch::TYPE);
        if legacy {
            let report = Self::sketch_reference_report(
                self.context,
                &mut self.references,
                &external,
                sketch,
                interrupt,
            )?;
            let (geometry, frame, _) = multicad_core::sketch::Sketch::read_evaluated(
                source,
                sketch,
                self.context.stamp().revision,
                &report,
            )
            .map_err(|e| error(Some(sketch), e))?;
            Ok((frame, geometry.geometry))
        } else {
            let evaluated = Self::evaluate_sketch(
                self.context,
                &mut self.references,
                &external,
                sketch,
                interrupt,
            )?;
            Ok((
                evaluated.frame,
                evaluated.geometry().map_err(|e| error(e.source, e))?,
            ))
        }
    }

    fn cutout_outline(
        &mut self,
        route: &model::WallRoute,
        feature: EntityId,
        solids: &BTreeMap<EntityId, Solid>,
        topologies: &BTreeMap<EntityId, TopologySnapshot>,
        interrupt: Option<&dyn Fn() -> bool>,
    ) -> Result<model::ResolvedWallRoute, ModelError> {
        let (frame, curves) = match route {
            model::WallRoute::Drawn { .. } => (None, vec![]),
            model::WallRoute::Sketch { sketch, .. } => {
                let (frame, curves) = self.route_sketch(*sketch, solids, topologies, interrupt)?;
                (Some(frame), curves)
            }
        };
        model::resolve_compound_cutout_outline(route, &curves, frame)
            .map_err(|cause| error(Some(feature), cause))
    }

    fn modeled_fence_evaluation(
        &mut self,
        id: EntityId,
        solids: &BTreeMap<EntityId, Solid>,
        topologies: &BTreeMap<EntityId, TopologySnapshot>,
        shapes: &BTreeMap<EntityId, Arc<ShapeSnapshot>>,
        interrupt: Option<&dyn Fn() -> bool>,
    ) -> Result<model::ModeledFenceEvaluation, ModelError> {
        let document = self.context.document();
        let checked = (|| {
            let source = model::read_modeled_fence(document, id).map_err(|e| error(Some(id), e))?;
            let producer = self
                .body_heads
                .get(&source.component)
                .copied()
                .unwrap_or(source.component);
            let shape = shapes.get(&producer).ok_or_else(|| {
                error(
                    Some(source.component),
                    "The selected fence section has no current native solid",
                )
            })?;
            let current = model::ModeledFenceSection {
                bounds_min_mm: shape.bounds.min,
                bounds_max_mm: shape.bounds.max,
                base_z_mm: source.section.base_z_mm,
            };
            let route = self.wall_route(&source.route, id, solids, topologies, interrupt)?;
            let layout = model::layout_modeled_fence_route(&route, current)
                .map_err(|e| error(Some(id), e))?;
            let placed = source
                .placements(document)
                .map_err(|e| error(Some(id), e))?;
            let bounds_match = current
                .bounds_min_mm
                .into_iter()
                .zip(source.section.bounds_min_mm)
                .chain(
                    current
                        .bounds_max_mm
                        .into_iter()
                        .zip(source.section.bounds_max_mm),
                )
                .all(|(native, saved)| (native - saved).abs() <= 1e-5);
            let positions_match = placed.len() == layout.placements.len()
                && placed
                    .into_iter()
                    .zip(layout.placements)
                    .all(|(saved, native)| {
                        saved
                            .translation_mm
                            .into_iter()
                            .zip(native.translation_mm)
                            .all(|(saved, native)| (saved - native).abs() <= 1e-4)
                            && saved
                                .rotation
                                .into_iter()
                                .flatten()
                                .zip(native.rotation.into_iter().flatten())
                                .all(|(saved, native)| (saved - native).abs() <= 1e-8)
                    });
            let stale = if !bounds_match {
                Some("The modeled fence section dimensions changed. Open the fence and preview it again to refresh the placements.".into())
            } else if !positions_match {
                Some("The fence route changed. Open the fence and preview it again to refresh the placements.".into())
            } else {
                None
            };
            Ok(model::ModeledFenceEvaluation {
                stale,
                fit_issues: layout.fit_issues,
            })
        })();
        match checked {
            Err(cause) if !is_superseded(&cause) => Ok(model::ModeledFenceEvaluation {
                stale: Some(format!(
                    "The current fence route or section could not be evaluated ({cause}). Open the fence to repair its source and preview it again."
                )),
                fit_issues: vec![],
            }),
            result => result,
        }
    }

    fn bend_lines(
        &mut self,
        sheet: &model::SheetDefinition,
        solids: &BTreeMap<EntityId, Solid>,
        topologies: &BTreeMap<EntityId, TopologySnapshot>,
        interrupt: Option<&dyn Fn() -> bool>,
    ) -> Result<crate::sheet_metal::SketchBendLines, ModelError> {
        use multicad_core::constraint_sketch::CurveKind;
        let mut lines = BTreeMap::new();
        let mut sketches = BTreeMap::<EntityId, multicad_solver::EvaluatedSketch>::new();
        let external = self.external_sources(solids, topologies);
        for flange in &sheet.flanges {
            let model::FlangeReference::SketchLine { sketch, curve, .. } = flange.reference()
            else {
                continue;
            };
            let evaluated = match sketches.entry(sketch) {
                std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::btree_map::Entry::Vacant(entry) => {
                    entry.insert(Self::evaluate_sketch(
                        self.context,
                        &mut self.references,
                        &external,
                        sketch,
                        interrupt,
                    )?)
                }
            };
            let fail = |message| error(Some(sketch), message);
            let solved = evaluated
                .solved()
                .ok_or_else(|| fail("The bend sketch has no current solved geometry"))?;
            let Some(CurveKind::Line { start, end }) = solved
                .curves
                .iter()
                .find(|c| c.id == curve)
                .map(|c| &c.kind)
            else {
                return Err(fail(
                    "The selected bend curve is no longer a straight sketch line",
                ));
            };
            let point = |id| {
                solved
                    .points
                    .iter()
                    .find(|p| p.id == id)
                    .map(|p| evaluated.frame.point(p.position_mm))
                    .ok_or_else(|| fail("The selected bend line has a missing endpoint"))
            };
            let normal = model::SheetFrame {
                origin: evaluated.frame.origin,
                u: evaluated.frame.u,
                v: evaluated.frame.v,
            }
            .normal();
            lines.insert(
                (sketch, curve),
                crate::sheet_metal::SketchBendLine {
                    ends_mm: [point(*start)?, point(*end)?],
                    normal,
                },
            );
        }
        Ok(lines)
    }

    /// Sketch regions or an exact current planar model face (CAD-146).
    fn model(
        &mut self,
        profile: &model::ModelProfile,
        feature: EntityId,
        solids: &BTreeMap<EntityId, Solid>,
        topologies: &BTreeMap<EntityId, TopologySnapshot>,
        interrupt: Option<&dyn Fn() -> bool>,
    ) -> Result<(CurvedProfile, Vec<Origin>), ModelError> {
        match profile {
            model::ModelProfile::Sketch(source) => self.get(
                source.sketch,
                &source.region,
                feature,
                solids,
                topologies,
                interrupt,
            ),
            model::ModelProfile::Face(face) => crate::face_profile::FaceProfileInputs {
                document: self.context.document(),
                revision: self.context.stamp().revision,
                feature,
                solids,
                topologies,
                policy: self.policy,
            }
            .resolve(face.face),
        }
    }
}

/// An evaluated model owns genuine B-reps, never reconstructed display meshes.
/// Diagnostic wall times, not a cache key, source property or latency guarantee.
#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct ModelTimings {
    pub total_ms: f64,
    pub source_preparation_ms: f64,
    pub feature_cache_lookup_ms: f64,
    /// Time spent in feature providers, excluding display publication.
    pub feature_providers_ms: BTreeMap<String, f64>,
    pub reference_resolution_ms: f64,
    pub gear_construction_ms: f64,
    pub thread_construction_ms: f64,
    pub hardware_construction_ms: f64,
    pub receiving_cut_ms: f64,
    pub connection_validation_ms: f64,
    pub assembly_and_occurrence_ms: f64,
    /// Bounds, mass, tessellation and display payload preparation.
    pub shape_publication_ms: f64,
    pub pair_validation_ms: f64,
}
/// The kernel's !Send/!Sync ownership also applies to this container.
pub struct Model {
    pub(crate) backend: GeometryBackend,
    pub(crate) policy: GeometryPolicy,
    pub(crate) solids: Rc<BTreeMap<EntityId, Solid>>,
    pub(crate) surfaces: Rc<BTreeMap<EntityId, multicad_kernel::Surface>>,
    // Only the drawing compiler can authorize a partial model for
    // publication. Identical inspection roots are still preview-only.
    pub(crate) publication_pages: Option<BTreeSet<EntityId>>,
    snapshot: Arc<ModelSnapshot>,
    leaves: Rc<crate::assemblies::LeafStore>,
    gear_pair_checks: Rc<BTreeMap<EntityId, crate::GearPairCheck>>,
    timings: ModelTimings,
}
impl Model {
    pub(crate) fn share_completed(&self) -> Self {
        Self {
            backend: self.backend,
            policy: self.policy,
            solids: self.solids.clone(),
            surfaces: self.surfaces.clone(),
            publication_pages: self.publication_pages.clone(),
            snapshot: self.snapshot.clone(),
            leaves: self.leaves.clone(),
            gear_pair_checks: self.gear_pair_checks.clone(),
            timings: ModelTimings::default(),
        }
    }

    pub fn timings(&self) -> &ModelTimings {
        &self.timings
    }
    pub fn gear_pair_checks(&self) -> &BTreeMap<EntityId, crate::GearPairCheck> {
        &self.gear_pair_checks
    }
    pub fn leaf_solid(&self, path: &model::OccurrencePath) -> Option<&Solid> {
        self.leaves.solids.get(path).or_else(|| {
            path.members
                .is_empty()
                .then(|| self.solid(path.root))
                .flatten()
        })
    }
    pub(crate) fn component_leaves(
        &self,
        root: EntityId,
    ) -> impl Iterator<Item = &crate::LeafOccurrenceSnapshot> {
        crate::assemblies::LeafStore::paths(&self.leaves.snapshots, root)
            .map(|(_, leaf)| leaf.as_ref())
    }

    pub fn leaf_snapshot(
        &self,
        path: &model::OccurrencePath,
    ) -> Option<&crate::LeafOccurrenceSnapshot> {
        self.leaves.snapshots.get(path).map(Arc::as_ref)
    }
    pub fn assembly_evaluation(&self) -> model::AssemblyEvaluationInfo {
        model::AssemblyEvaluationInfo {
            source_hash: self.snapshot.stamp.source_hash,
            leaves: self
                .snapshot
                .leaf_occurrences
                .values()
                .map(|leaf| model::AssemblyLeafReceipt {
                    path: leaf.path.clone(),
                    component: leaf.component,
                    producer: leaf.producer,
                    pose: leaf.pose,
                })
                .collect(),
        }
    }
    pub fn snapshot(&self) -> &ModelSnapshot {
        &self.snapshot
    }
    /// A surface body by its `import.step_surface` entity.
    pub fn surface(&self, id: EntityId) -> Option<&multicad_kernel::Surface> {
        self.surfaces.get(&id)
    }
    /// Every surface body, by entity.
    pub fn surfaces(&self) -> &BTreeMap<EntityId, multicad_kernel::Surface> {
        &self.surfaces
    }
    pub fn solid(&self, source: EntityId) -> Option<&Solid> {
        self.solids.get(&source).or_else(|| {
            self.snapshot
                .body_sources
                .get(&source)
                .and_then(|producer| self.solids.get(producer))
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Compiler {
    pub policy: GeometryPolicy,
    pub mesh: MeshOptions,
    /// Exact derived operations can omit viewport-only tessellation and picking
    /// geometry. Native solids, topology and dimensional references remain complete.
    pub omit_display: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum GeometryBackend {
    OpenCascade,
    #[default]
    Rust,
}

struct EvaluationMode {
    focus: Option<EntityId>,
    roots: Option<Vec<EntityId>>,
    backend: GeometryBackend,
}

pub const MAX_MODEL_FEATURES: usize = 16_384;
pub const MAX_MODEL_TRIANGLES: usize = 4_000_000;
impl Compiler {
    pub fn compile(&self, document: &Document, revision: u64) -> Result<Model, ModelError> {
        self.compile_interruptible(document, revision, None)
    }
    pub fn compile_interruptible(
        &self,
        document: &Document,
        revision: u64,
        interrupt: Option<&dyn Fn() -> bool>,
    ) -> Result<Model, ModelError> {
        self.compile_with_backend(document, revision, GeometryBackend::default(), interrupt)
    }

    /// Evaluate the whole canonical document with one explicitly selected solid backend.
    pub fn compile_with_backend(
        &self,
        document: &Document,
        revision: u64,
        backend: GeometryBackend,
        interrupt: Option<&dyn Fn() -> bool>,
    ) -> Result<Model, ModelError> {
        let mode = EvaluationMode {
            focus: None,
            roots: None,
            backend,
        };
        crate::worker_cache::with_current_cache(|cache| {
            self.compile_scoped(document, revision, mode, interrupt, cache)
        })
    }
    /// A full compile that reuses unchanged feature results from earlier
    /// compiles through `cache` and records new ones (see [`EvaluationCache`]).
    /// The result is identical to [`Self::compile_interruptible`].
    pub fn compile_cached(
        &self,
        cache: &mut crate::EvaluationCache,
        document: &Document,
        revision: u64,
        interrupt: Option<&dyn Fn() -> bool>,
    ) -> Result<Model, ModelError> {
        self.compile_cached_with_backend(
            cache,
            document,
            revision,
            GeometryBackend::default(),
            interrupt,
        )
    }

    /// Use the caller's bounded owner cache with an explicit solid backend.
    pub fn compile_cached_with_backend(
        &self,
        cache: &mut crate::EvaluationCache,
        document: &Document,
        revision: u64,
        backend: GeometryBackend,
        interrupt: Option<&dyn Fn() -> bool>,
    ) -> Result<Model, ModelError> {
        self.compile_scoped(
            document,
            revision,
            EvaluationMode {
                focus: None,
                roots: None,
                backend,
            },
            interrupt,
            Some(cache),
        )
    }
    /// Evaluate only the focused roots and dependencies. Reusable assembly
    /// definitions can be edited directly in their own local coordinates.
    pub fn compile_submodel_cached_with_backend(
        &self,
        cache: &mut crate::EvaluationCache,
        document: &Document,
        revision: u64,
        focus: EntityId,
        backend: GeometryBackend,
        interrupt: Option<&dyn Fn() -> bool>,
    ) -> Result<Model, ModelError> {
        cache.reset_compile_stats();
        checkpoint(interrupt)?;
        let roots =
            model::submodel_roots(document, focus).map_err(|why| error(Some(focus), why))?;
        self.compile_scoped(
            document,
            revision,
            EvaluationMode {
                focus: Some(focus),
                roots: Some(roots),
                backend,
            },
            interrupt,
            Some(cache),
        )
    }

    /// Use the current owner thread's cache when invoked by a native tool worker.
    pub fn evaluate_submodel(
        &self,
        document: &Document,
        revision: u64,
        focus: EntityId,
        backend: GeometryBackend,
        interrupt: Option<&dyn Fn() -> bool>,
    ) -> Result<(Model, crate::CompileStats), ModelError> {
        crate::worker_cache::with_current_cache(|cache| {
            let mut temporary;
            let cache = match cache {
                Some(cache) => cache,
                None => {
                    temporary = crate::EvaluationCache::default();
                    &mut temporary
                }
            };
            let model = self.compile_submodel_cached_with_backend(
                cache, document, revision, focus, backend, interrupt,
            )?;
            Ok((model, cache.last_compile().clone()))
        })
    }

    /// [`Self::compile_sources_interruptible`] through an evaluation cache.
    pub fn compile_sources_cached(
        &self,
        cache: &mut crate::EvaluationCache,
        document: &Document,
        revision: u64,
        roots: &[EntityId],
        interrupt: Option<&dyn Fn() -> bool>,
    ) -> Result<Model, ModelError> {
        self.compile_sources_cached_with_backend(
            cache,
            document,
            revision,
            roots,
            GeometryBackend::default(),
            interrupt,
        )
    }

    /// Reuse cached source dependencies without mixing solid backends.
    pub fn compile_sources_cached_with_backend(
        &self,
        cache: &mut crate::EvaluationCache,
        document: &Document,
        revision: u64,
        roots: &[EntityId],
        backend: GeometryBackend,
        interrupt: Option<&dyn Fn() -> bool>,
    ) -> Result<Model, ModelError> {
        let roots =
            validate_source_roots(document, roots).inspect_err(|_| cache.reset_compile_stats())?;
        self.compile_scoped(
            document,
            revision,
            EvaluationMode {
                focus: None,
                roots: Some(roots),
                backend,
            },
            interrupt,
            Some(cache),
        )
    }
    /// Evaluate only explicitly selected current source roots and their dependencies.
    /// The stamp still covers the complete canonical document. The result is an
    /// incomplete inspection model, never a substitute for a full Apply/export.
    pub fn compile_sources(
        &self,
        document: &Document,
        revision: u64,
        roots: &[EntityId],
    ) -> Result<Model, ModelError> {
        self.compile_sources_interruptible(document, revision, roots, None)
    }
    pub fn compile_sources_interruptible(
        &self,
        document: &Document,
        revision: u64,
        roots: &[EntityId],
        interrupt: Option<&dyn Fn() -> bool>,
    ) -> Result<Model, ModelError> {
        self.compile_sources_with_backend(
            document,
            revision,
            roots,
            GeometryBackend::default(),
            interrupt,
        )
    }

    /// The full Rust model this owner thread already holds for exactly this
    /// document revision and source, without evaluating anything.
    pub(crate) fn cached_full_with_backend(
        &self,
        document: &Document,
        revision: u64,
        backend: GeometryBackend,
    ) -> Option<Model> {
        if backend != GeometryBackend::Rust {
            return None;
        }
        crate::worker_cache::with_current_cache(|cache| {
            cache?.reuse_full_rust(self, document, revision)
        })
    }

    /// Evaluate only selected source roots using the requested solid backend.
    pub fn compile_sources_with_backend(
        &self,
        document: &Document,
        revision: u64,
        roots: &[EntityId],
        backend: GeometryBackend,
        interrupt: Option<&dyn Fn() -> bool>,
    ) -> Result<Model, ModelError> {
        crate::worker_cache::with_current_cache(|mut cache| {
            let roots = validate_source_roots(document, roots).inspect_err(|_| {
                if let Some(cache) = cache.as_deref_mut() {
                    cache.reset_compile_stats();
                }
            })?;
            let mode = EvaluationMode {
                focus: None,
                roots: Some(roots),
                backend,
            };
            self.compile_scoped(document, revision, mode, interrupt, cache)
        })
    }
    /// Compile the dependencies proven necessary for these saved drawing
    /// pages, or the full model when the pages depend on global information.
    pub fn compile_drawing_pages(
        &self,
        document: &Document,
        revision: u64,
        pages: &BTreeSet<EntityId>,
        backend: GeometryBackend,
        interrupt: Option<&dyn Fn() -> bool>,
    ) -> Result<Model, ModelError> {
        if pages.is_empty() {
            return Err(error(None, "Select a drawing page"));
        }
        let mode = EvaluationMode {
            focus: None,
            roots: crate::drawings::publication_roots(document, pages),
            backend,
        };
        crate::worker_cache::with_current_cache(|cache| {
            let mut model = self.compile_scoped(document, revision, mode, interrupt, cache)?;
            if matches!(model.snapshot.scope, EvaluationScope::Sources(_)) {
                model.publication_pages = Some(pages.clone());
            }
            Ok(model)
        })
    }

    /// Nested evaluators report their own cancellation wording (for example
    /// a sketch "cancelled" or a wrapped native failure). A failure observed
    /// while the request is interrupted is reported as supersession so that
    /// callers never present an abandoned rebuild as a modeling error.
    fn compile_scoped(
        &self,
        document: &Document,
        revision: u64,
        mode: EvaluationMode,
        interrupt: Option<&dyn Fn() -> bool>,
        mut cache: Option<&mut crate::EvaluationCache>,
    ) -> Result<Model, ModelError> {
        let started = std::time::Instant::now();
        // Cancellation belongs to the whole request. Nested providers can
        // classify their errors without polling the caller after it cancelled.
        let cancelled = std::cell::Cell::new(false);
        let request_interrupt = || {
            if cancelled.get() {
                return true;
            }
            let value = interrupt.is_some_and(|probe| probe());
            cancelled.set(value);
            value
        };
        let interrupt = interrupt.map(|_| &request_interrupt as &dyn Fn() -> bool);
        let native_backend = mode.backend == GeometryBackend::OpenCascade;
        if native_backend && !multicad_kernel::OCCT_LINKED {
            return Err(error(None, "OpenCascade is unavailable in this build"));
        }
        let full_evaluation = mode.roots.is_none() && native_backend;
        let full_rust = mode.roots.is_none() && !native_backend;
        if full_rust && let Some(cache) = cache.as_deref_mut() {
            cache.reset_compile_stats();
            checkpoint(interrupt)?;
            if let Some(mut model) = cache.reuse_full_rust(self, document, revision) {
                checkpoint(interrupt)?;
                self.report_timings(&mut model, started);
                return Ok(model);
            }
        }
        let publication = crate::pair_cycle_proofs::PublicationScope::begin();
        let native_publication =
            crate::native_intersection_proofs::PublicationScope::begin(if full_evaluation {
                cache
                    .as_deref()
                    .map(|cache| cache.native_intersections.clone())
            } else {
                None
            });
        // An injected application store takes precedence over worker-local
        // receipts, including after clear or a change of application owner.
        // Both backends use it; their cycle keys carry distinct prefixes, so
        // one backend's proof never stands in for the other's.
        let store = crate::current_pair_cycle_proofs()
            .or_else(|| cache.as_deref().map(|cache| cache.gear_pairs.clone()));
        let mut pair_proofs = crate::pair_cycle_proofs::CycleTransaction::new(store);
        if let Some(cache) = cache.as_deref_mut() {
            cache.reset_compile_stats();
            cache.begin_symbol_proofs();
            cache.pipe_threads.begin_compile();
        }
        let mut result = self
            .compile_scoped_unchecked(
                document,
                revision,
                mode,
                interrupt,
                cache.as_deref_mut(),
                &mut pair_proofs,
            )
            .and_then(|model| {
                checkpoint(interrupt)?;
                Ok(model)
            })
            .map_err(|e| {
                if !is_superseded(&e) && interrupt.is_some_and(|f| f()) {
                    error(e.entity, "Model evaluation superseded")
                } else {
                    e
                }
            });
        if let Some(cache) = cache.as_deref_mut() {
            cache.finish_symbol_proofs(result.is_ok());
            cache.pipe_threads.finish_compile(result.is_ok());
        }
        native_publication.finish(result.is_ok() && full_evaluation);
        publication.finish(result.is_ok() && (full_evaluation || full_rust));
        if let Ok(model) = &mut result {
            // A gear-pair model re-certifies its current pose on every full
            // compile, reusing only member geometry and the completed cycle
            // proof, so its completed report is never replayed wholesale.
            if full_rust
                && model.gear_pair_checks().is_empty()
                && let Some(cache) = cache
            {
                cache.store_full_rust(self, model);
            }
            self.report_timings(model, started);
        }
        result
    }

    fn report_timings(&self, model: &mut Model, started: std::time::Instant) {
        model.timings.total_ms = started.elapsed().as_secs_f64() * 1000.;
        // Opt-in local diagnostics for controlled operator-path measurements.
        // No model source, native handle or manufacturing payload is logged.
        if let Some(path) = std::env::var_os("MULTICAD_MODEL_TIMINGS_JSONL") {
            use std::io::Write;
            let stamp = model.snapshot.stamp;
            if let Ok(mut output) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                && let Ok(mut line) = serde_json::to_vec(&serde_json::json!({
                    "document":stamp.document, "revision":stamp.revision,
                    "source_hash":stamp.source_hash,
                    "owner":std::thread::current().name(), "omit_display":self.omit_display,
                    "scope":format!("{:?}",model.snapshot.scope),
                    "timings":model.timings, "gear_pairs":model.gear_pair_checks(),
                }))
            {
                line.push(b'\n');
                let _ = output.write_all(&line);
            }
        }
    }
    fn compile_scoped_unchecked(
        &self,
        document: &Document,
        revision: u64,
        mode: EvaluationMode,
        interrupt: Option<&dyn Fn() -> bool>,
        mut cache: Option<&mut crate::EvaluationCache>,
        pair_proofs: &mut crate::pair_cycle_proofs::CycleTransaction,
    ) -> Result<Model, ModelError> {
        let EvaluationMode {
            focus,
            roots,
            backend,
        } = mode;
        let mut timings = ModelTimings::default();
        let preparation_started = std::time::Instant::now();
        checkpoint(interrupt)?;
        let source = document.validated().map_err(|e| error(None, e))?;
        self.policy.validate().map_err(|e| error(None, e))?;
        if roots.is_none() {
            crate::symbols::validate_definitions(
                self,
                document,
                revision,
                backend,
                interrupt,
                cache.as_deref_mut(),
            )?;
        }
        let context = SketchEvaluationContext::from_validated(&source, revision)
            .map_err(|e| error(e.source, e))?;
        if roots.is_none() {
            crate::gear_pairs::validate_parameters(document, context.parameters())?;
            for entity in model::carcasses(document) {
                checkpoint(interrupt)?;
                model::check_cabinet_connections(
                    document,
                    context.parameters(),
                    entity.id,
                    interrupt,
                )
                .map_err(|e| error(Some(entity.id), e))?;
            }
        }
        let stamp = ModelStamp {
            document: document.id(),
            revision,
            source_hash: context.stamp().source_hash,
        };
        let mut bodies = BTreeMap::new();
        for entity in document.entities() {
            if let EntityData::Part { features, .. } = &entity.data {
                for feature in features {
                    if roots.is_none()
                        && !matches!(
                            document.get(*feature).map(|e| &e.data),
                            Some(EntityData::Feature { .. })
                        )
                    {
                        return Err(error(
                            Some(entity.id),
                            format!(
                                "Body history producer {feature} is missing or invalid; repair its source before rebuilding"
                            ),
                        ));
                    }
                }
                if let Some(producer) = model::active_head(document, features) {
                    bodies.insert(entity.id, producer);
                }
            }
        }
        // Only model roots and their dependencies are executable. Unconsumed
        // sketches and opaque extensions do not prevent a document from opening.
        let mut needed = BTreeSet::new();
        let mut pending: Vec<_> = roots.clone().unwrap_or_else(|| {
            bodies
                .values()
                .copied()
                .chain(
                    document
                        .entities()
                        .filter(|e| matches!(&e.data, EntityData::Instance { .. })||matches!(&e.data,EntityData::Assembly{instances}if !instances.is_empty()))
                        .map(|e| e.id),
                )
                .collect()
        });
        while let Some(id) = pending.pop() {
            if needed.insert(id) {
                let entity = document
                    .get(id)
                    .ok_or_else(|| error(Some(id), "Missing model dependency"))?;
                if let EntityData::Part { features, .. } = &entity.data {
                    if features.iter().any(|id| {
                        !matches!(
                            document.get(*id).map(|e| &e.data),
                            Some(EntityData::Feature { .. })
                        )
                    }) {
                        return Err(error(
                            Some(id),
                            "Source body history contains a missing or invalid producer",
                        ));
                    }
                    if let Some(head) = bodies.get(&id) {
                        pending.push(*head);
                    }
                } else {
                    pending.extend(
                        document
                            .evaluation_dependencies(id)
                            .map_err(|e| error(Some(id), e))?,
                    );
                }
            }
        }
        if backend == GeometryBackend::Rust {
            crate::rust_backend::validate_document(document, Some(&needed))?;
        }
        let vertical = crate::levels::vertical::runs(document, context.parameters(), &bodies)?;
        let mut cached = cache.map(|cache| {
            crate::eval_cache::Session::new(
                cache,
                self,
                backend,
                document,
                context.parameters(),
                &vertical,
            )
        });
        let geometry_queries = match backend {
            GeometryBackend::OpenCascade => NativeRegionQueries::native(self.policy),
            GeometryBackend::Rust => NativeRegionQueries::analytic(self.policy),
        }
        .map_err(|e| error(None, e))?;
        let mut profiles = Profiles {
            references: None,
            context: &context,
            queries: &geometry_queries,
            body_heads: &bodies,
            policy: self.policy,
            cache: BTreeMap::new(),
        };
        let mut solids: BTreeMap<EntityId, Solid> = BTreeMap::new();
        // Surface bodies, read once when a surface cut first needs its cutter.
        let mut step_surfaces: Option<BTreeMap<EntityId, (EntityId, multicad_kernel::Surface)>> =
            None;
        let mut consumed_versions = BTreeSet::new();
        let mut shapes = BTreeMap::new();
        let mut occurrences = BTreeMap::new();
        let mut transfer_counts = BTreeMap::new();
        let mut panel_frames = BTreeMap::new();
        let mut member_paths = BTreeMap::new();
        let mut weld_paths = crate::weldment::Paths::new(&context);
        let mut sheet_layouts = BTreeMap::new();
        let mut fences = crate::fences::Context::new(document, context.parameters(), backend);
        let mut compound_cutouts = crate::compound_cutouts::Context::default();
        let mut leaves = crate::assemblies::LeafStore::default();
        let mut topologies: BTreeMap<EntityId, TopologySnapshot> = BTreeMap::new();
        let mut triangles = 0usize;
        timings.source_preparation_ms = preparation_started.elapsed().as_secs_f64() * 1000.;
        for &id in source.topological_order() {
            checkpoint(interrupt)?;
            let entity = document
                .get(id)
                .ok_or_else(|| error(Some(id), "Missing model source"))?;
            if matches!(entity.data, EntityData::Part { .. }) {
                if roots.is_some() && !needed.contains(&id) {
                    continue;
                }
                if let Some(head) = bodies.get(&id) {
                    let mut topology = topologies
                        .get(head)
                        .ok_or_else(|| {
                            error(Some(id), "Current Part head has no evaluated topology")
                        })?
                        .clone();
                    topology.owner = id;
                    topologies.insert(id, topology);
                }
                continue;
            }
            if !needed.contains(&id) {
                continue;
            }
            if matches!(entity.data, EntityData::Assembly { .. }) {
                if matches!(&entity.data,EntityData::Assembly{instances}if instances.is_empty()) {
                    continue;
                }
                let symbol_key = if roots.is_none() {
                    cached.as_mut().and_then(|c| c.symbol_key(id))
                } else {
                    None
                };
                if let Some(node) = symbol_key.and_then(|key| {
                    cached
                        .as_mut()
                        .and_then(|c| c.lookup_symbol(&key, id, revision))
                }) && let Some(snapshot) = node.shape
                {
                    multicad_core::model::wall_face_materials(document, &snapshot.topology)
                        .map_err(|e| error(Some(id), e))?;
                    triangles = triangles.saturating_add(snapshot.mesh.indices.len() / 3);
                    if triangles > MAX_MODEL_TRIANGLES {
                        return Err(error(
                            Some(id),
                            "Assembly display exceeds the native triangle budget",
                        ));
                    }
                    leaves.restore(node.leaves)?;
                    topologies.insert(id, snapshot.topology.clone());
                    shapes.insert(id, snapshot);
                    solids.insert(id, node.solid);
                    continue;
                }
                if symbol_key.is_some()
                    && let Some(cache) = cached.as_mut()
                {
                    cache.evaluated_symbol(id);
                }
                let assembly_started = std::time::Instant::now();
                // CAD-396: an unchanged composition of the same member solids.
                let composition = if (roots.is_none() || focus.is_some()) && symbol_key.is_none() {
                    cached.as_ref().and_then(|c| {
                        crate::assemblies::component_inputs(
                            document,
                            &occurrences,
                            &solids,
                            &leaves,
                            id,
                        )
                        .map(|(content, inputs)| (c.composition_key(id, &content), inputs))
                    })
                } else {
                    None
                };
                if let Some((key, inputs)) = &composition
                    && let Some(node) = cached
                        .as_mut()
                        .and_then(|c| c.lookup_composition(key, inputs, id, revision))
                    && let Some(snapshot) = node.shape
                {
                    multicad_core::model::wall_face_materials(document, &snapshot.topology)
                        .map_err(|e| error(Some(id), e))?;
                    triangles = triangles.saturating_add(snapshot.mesh.indices.len() / 3);
                    if triangles > MAX_MODEL_TRIANGLES {
                        return Err(error(
                            Some(id),
                            "Assembly display exceeds the native triangle budget",
                        ));
                    }
                    leaves.restore(node.leaves)?;
                    topologies.insert(id, snapshot.topology.clone());
                    shapes.insert(id, snapshot);
                    solids.insert(id, node.solid);
                    timings.assembly_and_occurrence_ms +=
                        assembly_started.elapsed().as_secs_f64() * 1000.;
                    continue;
                }
                if composition.is_some()
                    && let Some(cache) = cached.as_mut()
                {
                    cache.evaluated_composition(id);
                }
                let solid = crate::assemblies::component(
                    crate::assemblies::ComponentInputs {
                        document,
                        occurrences: &occurrences,
                        solids: &solids,
                        revision,
                        policy: self.policy,
                        interrupt,
                    },
                    id,
                    &mut leaves,
                )?;
                timings.assembly_and_occurrence_ms +=
                    assembly_started.elapsed().as_secs_f64() * 1000.;
                let publication_started = std::time::Instant::now();
                let TopologyDisplay {
                    topology,
                    edges,
                    vertices,
                } = solid
                    .topology_with_display(
                        id,
                        revision,
                        (!self.omit_display).then_some(self.mesh.linear_deflection_mm),
                    )
                    .map_err(|e| error(Some(id), e))?;
                multicad_core::model::wall_face_materials(document, &topology)
                    .map_err(|e| error(Some(id), e))?;
                let snapshot = ShapeSnapshot {
                    producer: id,
                    bounds: solid.bounds().map_err(|e| error(Some(id), e))?,
                    volume_mm3: solid.volume_mm3().map_err(|e| error(Some(id), e))?,
                    solid_count: solid.solid_count().map_err(|e| error(Some(id), e))?,
                    mesh: Arc::new(if self.omit_display {
                        Mesh {
                            vertices: vec![],
                            indices: vec![],
                            face_indices: vec![],
                        }
                    } else {
                        solid.mesh(self.mesh).map_err(|e| error(Some(id), e))?
                    }),
                    edges: Arc::new(edges),
                    coplanar_edges: Arc::new(if self.omit_display {
                        BTreeSet::new()
                    } else {
                        solid.coplanar_edge_indices()
                    }),
                    vertices: Arc::new(vertices),
                    topology: topology.clone(),
                };
                timings.shape_publication_ms += publication_started.elapsed().as_secs_f64() * 1000.;
                triangles = triangles.saturating_add(snapshot.mesh.indices.len() / 3);
                if triangles > MAX_MODEL_TRIANGLES {
                    return Err(error(
                        Some(id),
                        "Assembly display exceeds the native triangle budget",
                    ));
                }
                let snapshot = Arc::new(snapshot);
                if let (Some(key), Some(cache)) = (symbol_key, cached.as_mut())
                    && let (Ok(shared), Some(leaf)) = (solid.share(), leaves.capture(id))
                {
                    cache.stage_symbol(
                        key,
                        crate::eval_cache::SymbolNode {
                            solid: shared,
                            shape: Some(snapshot.clone()),
                            occurrence: None,
                            leaves: leaf,
                        },
                    );
                }
                if let (Some((key, inputs)), Some(cache)) = (composition, cached.as_mut())
                    && let (Ok(shared), Some(leaf)) = (solid.share(), leaves.capture(id))
                {
                    cache.stage_composition(
                        key,
                        inputs,
                        crate::eval_cache::SymbolNode {
                            solid: shared,
                            shape: Some(snapshot.clone()),
                            occurrence: None,
                            leaves: leaf,
                        },
                    );
                }
                topologies.insert(id, topology);
                shapes.insert(id, snapshot);
                solids.insert(id, solid);
                continue;
            }
            if matches!(entity.data, EntityData::Instance { .. }) {
                if occurrences.len() >= crate::MAX_MODEL_OCCURRENCES {
                    return Err(error(
                        Some(id),
                        "Model exceeds the explicit occurrence budget",
                    ));
                }
                let symbol_key = if roots.is_none() {
                    cached.as_mut().and_then(|c| c.symbol_key(id))
                } else {
                    None
                };
                if let Some(node) = symbol_key.and_then(|key| {
                    cached
                        .as_mut()
                        .and_then(|c| c.lookup_symbol(&key, id, revision))
                }) && let Some(occurrence) = node.occurrence
                {
                    leaves.restore(node.leaves)?;
                    topologies.insert(id, occurrence.topology.clone());
                    solids.insert(id, node.solid);
                    occurrences.insert(id, occurrence);
                    continue;
                }
                if symbol_key.is_some()
                    && let Some(cache) = cached.as_mut()
                {
                    cache.evaluated_symbol(id);
                }
                let occurrence_started = std::time::Instant::now();
                let inputs = crate::occurrences::Inputs {
                    document,
                    parameters: context.parameters(),
                    body_heads: &bodies,
                    solids: &solids,
                    topologies: &topologies,
                    policy: self.policy,
                };
                let placement = crate::occurrences::resolve(&inputs, id, revision)?;
                // CAD-396: the same resolved placement of the same source solid.
                let composition = if (roots.is_none() || focus.is_some()) && symbol_key.is_none() {
                    cached.as_ref().and_then(|c| {
                        crate::occurrences::placement_inputs(
                            &inputs, &leaves, id, revision, placement,
                        )
                        .map(|(content, inputs)| (c.composition_key(id, &content), inputs))
                    })
                } else {
                    None
                };
                if let Some((key, inputs)) = &composition
                    && let Some(node) = cached
                        .as_mut()
                        .and_then(|c| c.lookup_composition(key, inputs, id, revision))
                    && let Some(occurrence) = node.occurrence
                {
                    leaves.restore(node.leaves)?;
                    topologies.insert(id, occurrence.topology.clone());
                    solids.insert(id, node.solid);
                    occurrences.insert(id, occurrence);
                    timings.assembly_and_occurrence_ms +=
                        occurrence_started.elapsed().as_secs_f64() * 1000.;
                    continue;
                }
                if composition.is_some()
                    && let Some(cache) = cached.as_mut()
                {
                    cache.evaluated_composition(id);
                }
                let (occurrence, solid) =
                    crate::occurrences::place(&inputs, id, revision, placement)?;
                topologies.insert(id, occurrence.topology.clone());
                leaves.instance(document, &occurrence, revision, interrupt)?;
                timings.assembly_and_occurrence_ms +=
                    occurrence_started.elapsed().as_secs_f64() * 1000.;
                let occurrence = Arc::new(occurrence);
                if let (Some((key, inputs)), Some(cache)) = (composition, cached.as_mut())
                    && let (Ok(shared), Some(leaf)) = (solid.share(), leaves.capture(id))
                {
                    cache.stage_composition(
                        key,
                        inputs,
                        crate::eval_cache::SymbolNode {
                            solid: shared,
                            shape: None,
                            occurrence: Some(occurrence.clone()),
                            leaves: leaf,
                        },
                    );
                }
                if let (Some(key), Some(cache)) = (symbol_key, cached.as_mut())
                    && let (Ok(shared), Some(leaf)) = (solid.share(), leaves.capture(id))
                {
                    cache.stage_symbol(
                        key,
                        crate::eval_cache::SymbolNode {
                            solid: shared,
                            shape: None,
                            occurrence: Some(occurrence.clone()),
                            leaves: leaf,
                        },
                    );
                }
                solids.insert(id, solid);
                occurrences.insert(id, occurrence);
                continue;
            }
            let EntityData::Feature {
                definition,
                suppressed,
                ..
            } = &entity.data
            else {
                continue;
            };
            if *suppressed {
                return Err(error(Some(id), "Required model producer is suppressed"));
            }
            if shapes.len() >= MAX_MODEL_FEATURES {
                return Err(error(Some(id), "Model exceeds the native feature budget"));
            }
            // CAD-150: an unchanged result key reuses the earlier exact result.
            let fence_source = if definition.type_id == model::FENCE_MEMBER_TYPE {
                Some(fences.prepare(id, interrupt)?)
            } else {
                None
            };
            let cache_started = std::time::Instant::now();
            let key = cached.as_mut().and_then(|c| c.key(id));
            let hit = key.and_then(|key| cached.as_mut().and_then(|c| c.lookup(&key, revision)));
            timings.feature_cache_lookup_ms += cache_started.elapsed().as_secs_f64() * 1000.;
            if let Some((solid, shape, extras)) = hit {
                extras.apply(
                    id,
                    crate::eval_cache::Sides {
                        panel_frames: &mut panel_frames,
                        sheet_layouts: &mut sheet_layouts,
                        member_paths: &mut member_paths,
                        consumed: &mut consumed_versions,
                    },
                );
                triangles = triangles.saturating_add(shape.mesh.indices.len() / 3);
                if triangles > MAX_MODEL_TRIANGLES {
                    return Err(error(
                        Some(id),
                        "Model display exceeds the triangle budget; use coarser detail",
                    ));
                }
                multicad_core::model::wall_face_materials(document, &shape.topology)
                    .map_err(|e| error(Some(id), e))?;
                topologies.insert(id, shape.topology.clone());
                shapes.insert(id, shape);
                solids.insert(id, solid);
                continue;
            }
            if let Some(cached) = cached.as_mut() {
                cached.evaluated(id, key.is_some());
            }
            let mut consumed_by_feature = Vec::new();
            // Provider dispatch is confined to the native model layer. The UI,
            // document and storage layers do not implement geometry algorithms.
            let feature_started = std::time::Instant::now();
            let solid = match (definition.type_id.as_str(), definition.schema_version) {
                (model::EXTRUDE_TYPE, model::EXTRUDE_SCHEMA) => {
                    let source =
                        model::read_extrude(document, id).map_err(|e| error(Some(id), e))?;
                    if source.operation != Operation::NewBody
                        || !source.targets.is_empty()
                        || source.keep_tools
                    {
                        return Err(error(
                            Some(id),
                            "This evaluator currently supports New body extrusion only",
                        ));
                    }
                    let extent = source
                        .parameters
                        .resolve_controls(context.parameters())
                        .map_err(|e| error(Some(id), e))?;
                    let (profile, origins) =
                        profiles.model(&source.profile, id, &solids, &topologies, interrupt)?;
                    let associative = crate::extrude::has_associative_end(&extent.extent);
                    if backend == GeometryBackend::Rust && !associative {
                        crate::rust_backend::extrude(
                            id,
                            &source.parameters,
                            &extent,
                            profile,
                            &origins,
                            context.parameters(),
                            self.policy,
                            interrupt,
                        )?
                    } else {
                        let report = (associative && extent.taper_rad == 0.).then(|| {
                            profiles
                                .references
                                .get_or_insert_with(|| {
                                    references::ReferenceInspector::new(document, revision)
                                })
                                .inspect(&topologies)
                        });
                        let extrusion = crate::extrude::Extrusion {
                            document,
                            revision,
                            feature: id,
                            solids: &solids,
                            report: report.as_ref(),
                            policy: self.policy,
                            interrupt,
                        };
                        match backend {
                            GeometryBackend::OpenCascade => {
                                extrusion.build(profile, &origins, &extent)?
                            }
                            GeometryBackend::Rust => {
                                extrusion.build_rust_associative(profile, &origins, &extent)?
                            }
                        }
                    }
                }
                (model::PRIMITIVE_TYPE, model::PRIMITIVE_SCHEMA) => {
                    let source =
                        model::read_primitive(document, id).map_err(|e| error(Some(id), e))?;
                    if backend == GeometryBackend::Rust {
                        crate::rust_backend::primitive(
                            id,
                            &source.parameters,
                            context.parameters(),
                            self.policy,
                        )?
                    } else {
                        let primitive = source
                            .parameters
                            .resolve(context.parameters())
                            .map_err(|e| error(Some(id), e))?;
                        build_primitive(primitive, id, self.policy)
                            .map_err(|e| error(Some(id), e))?
                    }
                }
                (model::CURTAIN_TYPE, 1) => crate::levels::build_curtain(
                    document,
                    context.parameters(),
                    id,
                    self.policy,
                    backend,
                    interrupt,
                )?,
                (model::PAVING_TYPE, 1) => crate::levels::build_paving(
                    document,
                    context.parameters(),
                    id,
                    self.policy,
                    backend,
                    interrupt,
                )?,
                (model::CEILING_TYPE, 1) => crate::levels::build_ceiling(
                    document,
                    context.parameters(),
                    id,
                    self.policy,
                    backend,
                    interrupt,
                )?,
                (model::ROOF_TYPE, 1) => crate::levels::build_roof(
                    document,
                    context.parameters(),
                    id,
                    self.policy,
                    backend,
                )?,
                (model::STRUCTURAL_TYPE | model::CABINET_FITTING_TYPE, 1) => {
                    let source = if definition.type_id == model::CABINET_FITTING_TYPE {
                        model::resolve_cabinet_fitting(document, context.parameters(), id)
                    } else {
                        model::read_structural(document, id)
                            .and_then(|member| member.resolve(document, context.parameters()))
                    }
                    .map_err(|e| error(Some(id), e))?;
                    if backend == GeometryBackend::Rust {
                        crate::rust_backend::primitive(
                            id,
                            &source,
                            context.parameters(),
                            self.policy,
                        )?
                    } else {
                        build_primitive(
                            source
                                .resolve(context.parameters())
                                .map_err(|e| error(Some(id), e))?,
                            id,
                            self.policy,
                        )
                        .map_err(|e| error(Some(id), e))?
                    }
                }
                (model::SLAB_TYPE, 1) => {
                    let source = model::read_slab(document, id).map_err(|e| error(Some(id), e))?;
                    let outline = match source.pedestal.and_then(|pedestal| pedestal.footprint) {
                        Some(model::PedestalFootprint::Sketch { sketch, curves }) => {
                            let (frame, solved) =
                                profiles.route_sketch(sketch, &solids, &topologies, interrupt)?;
                            Some(
                                model::resolve_pedestal_sketch_outline(
                                    sketch, &curves, &solved, frame,
                                )
                                .map_err(|cause| error(Some(id), cause))?,
                            )
                        }
                        _ => None,
                    };
                    crate::levels::build_slab(
                        document,
                        context.parameters(),
                        id,
                        outline.as_ref(),
                        self.policy,
                        backend,
                        interrupt,
                    )?
                }
                (model::COMPOUND_CUTOUT_TYPE, model::COMPOUND_CUTOUT_SCHEMA) => {
                    let source = model::read_compound_cutout(document, id)
                        .map_err(|cause| error(Some(id), cause))?;
                    let outline = source
                        .outline
                        .as_ref()
                        .map(|route| {
                            profiles.cutout_outline(route, id, &solids, &topologies, interrupt)
                        })
                        .transpose()?;
                    compound_cutouts.build(
                        document,
                        context.parameters(),
                        id,
                        &source,
                        outline.as_ref(),
                        &solids,
                        self.policy,
                        backend,
                        interrupt,
                    )?
                }
                (model::COMPOUND_CUTOUT_RECEIVER_TYPE, model::COMPOUND_CUTOUT_SCHEMA) => {
                    compound_cutouts.take(id)?
                }
                (model::CONNECTION_RECEIVER_TYPE, 1) => {
                    let source = model::read_connection_receiver(document, id)
                        .map_err(|e| error(Some(id), e))?;
                    let started = std::time::Instant::now();
                    let inputs = crate::connection_receivers::Inputs {
                        document,
                        parameters: context.parameters(),
                        revision,
                        snapshots: &topologies,
                        solids: &solids,
                        policy: self.policy,
                    };
                    let solid = match backend {
                        GeometryBackend::OpenCascade => {
                            crate::connection_receivers::build(inputs, id, &source)?
                        }
                        GeometryBackend::Rust => {
                            crate::connection_receivers::build_rust(inputs, id, &source, interrupt)?
                        }
                    };
                    timings.receiving_cut_ms += started.elapsed().as_secs_f64() * 1000.;
                    solid
                }
                (model::THREAD_TYPE, model::THREAD_SCHEMA) => {
                    let source =
                        model::read_thread(document, id).map_err(|e| error(Some(id), e))?;
                    let started = std::time::Instant::now();
                    let solid = if backend == GeometryBackend::Rust {
                        crate::threads::build_rust(
                            id,
                            &source,
                            context.parameters(),
                            &solids,
                            self.policy,
                            interrupt,
                        )?
                    } else {
                        crate::threads::build(
                            id,
                            &source,
                            context.parameters(),
                            &solids,
                            self.policy,
                        )?
                    };
                    timings.thread_construction_ms += started.elapsed().as_secs_f64() * 1000.;
                    solid
                }
                (model::MECHANICAL_PART_TYPE, model::MECHANICAL_PART_SCHEMA) => {
                    let source = model::read_mechanical_part(document, id)
                        .map_err(|e| error(Some(id), e))?;
                    let started = std::time::Instant::now();
                    let solid = match backend {
                        GeometryBackend::Rust => {
                            crate::mechanical_parts::build_rust_with_pipe_factory(
                                id,
                                &source,
                                context.parameters(),
                                self.policy,
                                cached.as_mut().map(|c| c.pipe_thread_factory()),
                                interrupt,
                            )
                        }
                        GeometryBackend::OpenCascade => crate::mechanical_parts::build(
                            id,
                            &source,
                            context.parameters(),
                            self.policy,
                        ),
                    }?;
                    timings.hardware_construction_ms += started.elapsed().as_secs_f64() * 1000.;
                    solid
                }
                (model::GEAR_TYPE, model::GEAR_SCHEMA) => {
                    let source = model::read_gear(document, id).map_err(|e| error(Some(id), e))?;
                    let started = std::time::Instant::now();
                    let build = match backend {
                        GeometryBackend::OpenCascade => crate::gears::build,
                        GeometryBackend::Rust => crate::gears::build_rust,
                    };
                    let solid = build(id, &source, context.parameters(), self.policy)?;
                    timings.gear_construction_ms += started.elapsed().as_secs_f64() * 1000.;
                    solid
                }
                (model::STAIR_TYPE, 1) => crate::levels::build_stair(
                    document,
                    context.parameters(),
                    id,
                    self.policy,
                    backend,
                )?,
                (model::PANEL_TYPE, model::PANEL_SCHEMA | model::RECIPE_PANEL_SCHEMA) => {
                    let (solid, frame) = crate::cabinetry::build(
                        document,
                        context.parameters(),
                        id,
                        self.policy,
                        backend,
                        |sketch, region| {
                            profiles.get(sketch, region, id, &solids, &topologies, interrupt)
                        },
                    )?;
                    panel_frames.insert(id, frame);
                    solid
                }
                (model::FENCE_MEMBER_TYPE, model::FENCE_SCHEMA) => fences.build(
                    id,
                    fence_source.as_ref().expect("prepared fence source"),
                    self.policy,
                    interrupt,
                )?,
                (model::PANEL_JOINT_CUT_TYPE, model::PANEL_JOINT_CUT_SCHEMA) => {
                    crate::cabinetry::build_joint_cut(
                        document,
                        context.parameters(),
                        id,
                        self.policy,
                        &solids,
                        backend,
                    )?
                }
                (model::LOOSE_TENON_TYPE, model::LOOSE_TENON_SCHEMA) => {
                    crate::cabinetry::build_loose_tenon(
                        document,
                        context.parameters(),
                        id,
                        self.policy,
                        backend,
                    )?
                }
                (model::MACHINING_CUT_TYPE, model::MACHINING_CUT_SCHEMA) => {
                    crate::cabinetry::build_machining_cut(
                        document,
                        context.parameters(),
                        id,
                        self.policy,
                        &solids,
                        backend,
                    )?
                }
                (model::imports::STEP_BODY_TYPE, 1) => {
                    crate::imports::build_step_body(document, id, self.policy, backend)?
                }
                (model::imports::BOARD_TYPE, 1) => {
                    crate::imports::build_board(document, id, self.policy, backend)?
                }
                (model::imports::COMPONENT_TYPE, 1) => {
                    crate::imports::build_component(document, id, self.policy, backend)?
                }
                (model::AID_TYPE, model::AID_SCHEMA) => {
                    let target = model::read_aid(document, id)
                        .map_err(|e| error(Some(id), e))?
                        .target;
                    let target = bodies.get(&target).and_then(|head| solids.get(head));
                    crate::fdm::build(
                        document,
                        context.parameters(),
                        id,
                        self.policy,
                        target,
                        backend,
                    )?
                }
                (model::PLATE_TYPE, model::PLATE_SCHEMA) => crate::weldment::build_plate(
                    document,
                    context.parameters(),
                    id,
                    self.policy,
                    backend,
                )?,
                (model::MEMBER_TYPE, model::MEMBER_SCHEMA) => {
                    let (solid, member) = crate::weldment::build(
                        document,
                        context.parameters(),
                        id,
                        self.policy,
                        backend,
                        &mut weld_paths,
                        interrupt,
                    )?;
                    member_paths.insert(id, member.path);
                    solid
                }
                (model::SURFACE_EXTRUDE_TYPE, 1) => {
                    let source = model::read_surface_extrude(document, id)
                        .map_err(|e| error(Some(id), e))?;
                    let [angle, shift, depth] = source
                        .resolve(context.parameters())
                        .map_err(|e| error(Some(id), e))?;
                    let producer = source
                        .input
                        .resolve_producer(document)
                        .map_err(|e| error(Some(id), e))?;
                    let topology = topologies.get(&producer).ok_or_else(|| {
                        error(Some(id), "Rebuild the cylinder before the extrusion")
                    })?;
                    let multicad_core::references::Resolution::Resolved { key, .. } =
                        multicad_core::references::resolve(&source.face, topology, revision)
                    else {
                        return Err(error(Some(id), "Repair the cylindrical target face"));
                    };
                    let stock = solids
                        .get(&producer)
                        .ok_or_else(|| error(Some(id), "Missing cylinder solid"))?;
                    let (profile, _) = profiles.get(
                        source.profile.sketch,
                        &source.profile.region,
                        id,
                        &solids,
                        &topologies,
                        interrupt,
                    )?;
                    crate::extrude::surface_normal(
                        stock,
                        key.ordinal,
                        profile,
                        [angle, shift],
                        depth,
                        id,
                    )?
                }
                (model::SURFACE_STRUCTURE_TYPE, 1) => crate::surface_structure::build(
                    crate::face_profile::FaceProfileInputs {
                        document,
                        revision,
                        feature: id,
                        solids: &solids,
                        topologies: &topologies,
                        policy: self.policy,
                    },
                    context.parameters(),
                    backend,
                    interrupt,
                )?,
                (model::PROFILE_CONNECTION_OUTPUT_TYPE, 1) => crate::profile_connections::build(
                    crate::profile_connections::Inputs {
                        document,
                        parameters: context.parameters(),
                        revision,
                        snapshots: &topologies,
                        paths: &member_paths,
                        solids: &solids,
                        policy: self.policy,
                    },
                    id,
                    backend,
                )?,
                (model::SHEET_TYPE, model::SHEET_SCHEMA) => {
                    let sheet = model::read_sheet(document, id).map_err(|e| error(Some(id), e))?;
                    let lines = profiles.bend_lines(&sheet, &solids, &topologies, interrupt)?;
                    let (solid, layout) = crate::sheet_metal::build(
                        document,
                        context.parameters(),
                        id,
                        self.policy,
                        backend,
                        (&sheet, &lines),
                        |sketch, region| {
                            profiles.get(sketch, region, id, &solids, &topologies, interrupt)
                        },
                    )?;
                    sheet_layouts.insert(id, layout);
                    solid
                }
                (model::SHEET_FLAT_SUPPORT_TYPE, 1) => {
                    let owner = model::sheet_flat_support_owner(document, id)
                        .map_err(|e| error(Some(id), e))?;
                    let source = model::flat_sheet_source(document, owner)
                        .map_err(|e| error(Some(id), e))?;
                    let (blank, _) = crate::sheet_metal::build(
                        document,
                        context.parameters(),
                        owner,
                        self.policy,
                        backend,
                        (&source, &Default::default()),
                        |sketch, region| {
                            profiles.get(sketch, region, id, &solids, &topologies, interrupt)
                        },
                    )?;
                    blank
                }
                (model::SHEET_PROFILE_CUT_TYPE, model::SHEET_PROFILE_CUT_SCHEMA) => {
                    let source = model::read_sheet_profile_cut(document, id)
                        .map_err(|e| error(Some(id), e))?;
                    let producer = source.input.producer;
                    let (Some(prior), Some(sheet)) =
                        (sheet_layouts.get(&producer), solids.get(&producer))
                    else {
                        return Err(error(
                            Some(id),
                            "The previous feature no longer produces a developable sheet",
                        ));
                    };
                    let chart = model::developed_sheet_sketch(document, source.profile.sketch)
                        .map_err(|e| error(Some(id), e))?;
                    if chart.as_ref().is_some_and(|chart| {
                        chart.part != source.input.body
                            || chart.forming != prior.forming_feature
                            || chart.face != source.face
                    }) {
                        return Err(error(
                            Some(id),
                            "The developed sketch belongs to another sheet face",
                        ));
                    }
                    let (profile, origins) = profiles.get(
                        source.profile.sketch,
                        &source.profile.region,
                        id,
                        &solids,
                        &topologies,
                        interrupt,
                    )?;
                    let (solid, layout) = crate::sheet_metal::build_profile_cut(
                        prior,
                        sheet,
                        id,
                        source.face,
                        crate::sheet_metal::CutProfile {
                            geometry: profile,
                            developed: chart.is_some(),
                            backend,
                        },
                        &origins,
                        self.policy,
                    )?;
                    sheet_layouts.insert(id, layout);
                    solid
                }
                (model::SHEET_PROFILE_JOIN_TYPE, model::SHEET_PROFILE_JOIN_SCHEMA) => {
                    let source = model::read_sheet_profile_join(document, id)
                        .map_err(|e| error(Some(id), e))?;
                    let producer = source.input.producer;
                    let (Some(prior), Some(sheet)) =
                        (sheet_layouts.get(&producer), solids.get(&producer))
                    else {
                        return Err(error(
                            Some(id),
                            "The previous feature no longer produces a developable sheet",
                        ));
                    };
                    let (profile, origins) = profiles.sketch_region(
                        (source.profile.sketch, &source.profile.region),
                        id,
                        &solids,
                        &topologies,
                        interrupt,
                        SketchRegionMode::Authored,
                    )?;
                    let (solid, layout) = crate::sheet_metal::build_profile_extension(
                        prior,
                        sheet,
                        id,
                        source.face,
                        crate::sheet_metal::CutProfile {
                            geometry: profile,
                            developed: false,
                            backend,
                        },
                        &origins,
                        self.policy,
                    )?;
                    sheet_layouts.insert(id, layout);
                    solid
                }
                (model::HARDWARE_TYPE, model::HARDWARE_SCHEMA) => crate::sheet_hardware::build(
                    document,
                    id,
                    &sheet_layouts,
                    self.policy,
                    backend,
                )?,
                (model::WALL_TYPE, model::CURVED_WALL_SCHEMA) => {
                    let source = model::read_wall(document, id).map_err(|e| error(Some(id), e))?;
                    let route = source
                        .route
                        .as_ref()
                        .ok_or_else(|| error(Some(id), "Curved wall needs a wall route"))?;
                    let wall = model::resolve_wall(document, context.parameters(), &source)
                        .map_err(|e| error(Some(id), e))?;
                    let route = profiles.wall_route(route, id, &solids, &topologies, interrupt)?;
                    let linked = if let Some(cut) = source.stair_cut {
                        if !solids.contains_key(&cut.stair) {
                            return Err(error(Some(id), "Attached stair has no active solid"));
                        }
                        let st = model::read_stair(document, cut.stair)
                            .map_err(|e| error(Some(id), e))?;
                        let stair = model::resolve_stair(document, context.parameters(), &st)
                            .map_err(|e| error(Some(id), e))?;
                        Some((stair, cut.fit_under))
                    } else {
                        None
                    };
                    crate::walls::curved::build(
                        &wall,
                        &route,
                        linked.as_ref().map(|(s, fit)| (s, *fit)),
                        id,
                        self.policy,
                        backend,
                        interrupt,
                    )?
                }
                (model::WALL_TYPE, model::WALL_SCHEMA | model::LAYERED_WALL_SCHEMA) => {
                    crate::walls::build(
                        document,
                        context.parameters(),
                        id,
                        self.policy,
                        backend,
                        &solids,
                        interrupt,
                    )?
                }
                (model::REVOLVE_TYPE, model::REVOLVE_SCHEMA) => {
                    let source =
                        model::read_revolve(document, id).map_err(|e| error(Some(id), e))?;
                    let resolved = source
                        .parameters
                        .resolve(context.parameters())
                        .map_err(|e| error(Some(id), e))?;
                    let (profile, origins) =
                        profiles.model(&source.profile, id, &solids, &topologies, interrupt)?;
                    let axis = RevolutionAxis {
                        origin_mm: profile.frame.point(resolved.axis_origin_mm),
                        direction: std::array::from_fn(|i| {
                            profile.frame.u[i] * resolved.axis_direction[0]
                                + profile.frame.v[i] * resolved.axis_direction[1]
                        }),
                    };
                    let revolve = match backend {
                        GeometryBackend::OpenCascade => Solid::revolve_curved_profile_named,
                        GeometryBackend::Rust => Solid::rust_revolve_curved_profile_named,
                    };
                    revolve(
                        &profile,
                        axis,
                        resolved.angle_rad,
                        id,
                        &origins,
                        self.policy,
                    )
                    .map_err(|e| error(Some(id), e))?
                }
                (model::ALIGN_TYPE, model::ALIGN_SCHEMA) => {
                    let (source, references) =
                        model::read_alignment(document, id).map_err(|e| error(Some(id), e))?;
                    crate::alignment::build(
                        crate::alignment::Inputs {
                            document,
                            revision,
                            parameters: context.parameters(),
                            solids: &solids,
                            topologies: &topologies,
                        },
                        id,
                        &source,
                        &references,
                    )?
                }
                (model::TRANSFORM_TYPE, model::TRANSFORM_SCHEMA) => {
                    let source =
                        model::read_transform(document, id).map_err(|e| error(Some(id), e))?;
                    crate::transform::build(id, &source, context.parameters(), &solids)?
                }
                (model::SCALE_TYPE, model::SCALE_SCHEMA) => {
                    let source = model::read_scale(document, id).map_err(|e| error(Some(id), e))?;
                    crate::scale::build(
                        crate::scale::Inputs {
                            document,
                            revision,
                            parameters: context.parameters(),
                            body_heads: &bodies,
                            solids: &solids,
                            topologies: &topologies,
                            policy: self.policy,
                        },
                        id,
                        &source,
                    )?
                }
                (
                    model::EDGE_TREATMENT_TYPE,
                    model::EDGE_TREATMENT_SCHEMA
                    | model::EDGE_TREATMENT_V2_SCHEMA
                    | model::EDGE_TREATMENT_V3_SCHEMA
                    | model::EDGE_TREATMENT_V4_SCHEMA,
                ) => {
                    let (source, captures) =
                        model::read_edge_treatment(document, id).map_err(|e| error(Some(id), e))?;
                    crate::edge_treatment::build(
                        crate::edge_treatment::Inputs {
                            revision,
                            parameters: context.parameters(),
                            solids: &solids,
                            topologies: &topologies,
                            policy: self.policy,
                            interrupt,
                        },
                        id,
                        &source,
                        &captures,
                    )?
                }
                (model::RESHAPE_TYPE, model::RESHAPE_SCHEMA) => {
                    if backend != GeometryBackend::Rust {
                        return Err(error(
                            Some(id),
                            "Moving an edge or vertex requires the Rust geometry backend",
                        ));
                    }
                    crate::reshape::build(
                        crate::reshape::Inputs {
                            document,
                            revision,
                            parameters: context.parameters(),
                            solids: &solids,
                            topologies: &topologies,
                            policy: self.policy,
                            interrupt,
                        },
                        id,
                    )?
                }
                (model::HELICAL_TUBE_CUT_TYPE, model::HELICAL_TUBE_CUT_SCHEMA) => {
                    if backend != GeometryBackend::Rust {
                        return Err(error(
                            Some(id),
                            "Helical tube cut requires the Rust geometry backend",
                        ));
                    }
                    let source = model::read_helical_tube_cut(document, id)
                        .map_err(|e| error(Some(id), e))?;
                    let producer = source
                        .input
                        .resolve_producer(document)
                        .map_err(|e| error(Some(id), e))?;
                    let stock = solids.get(&producer).ok_or_else(|| {
                        error(
                            Some(id),
                            "Helical tube cut stock has no current exact solid",
                        )
                    })?;
                    let tool = source
                        .parameters
                        .resolve(context.parameters())
                        .map_err(|e| error(Some(id), e))?;
                    stock
                        .rust_cut_helical_tube(
                            multicad_kernel::HelicalTube {
                                radius_mm: tool.radius_mm,
                                pitch_mm: tool.pitch_mm,
                                path_height_mm: tool.path_height_mm,
                                start_height_mm: tool.start_height_mm,
                                start_angle_rad: tool.start_angle_rad,
                            },
                            id,
                            self.policy,
                        )
                        .map_err(|e| error(Some(id), e))?
                }
                (model::TRANSFER_TYPE, 1) => {
                    let (_, source, target, captures) = model::read_transfer_feature(document, id)
                        .map_err(|e| error(Some(id), e))?;
                    let result = crate::transfer::build(
                        crate::transfer::Inputs {
                            document,
                            revision,
                            parameters: context.parameters(),
                            body_heads: &bodies,
                            solids: &solids,
                            topologies: &topologies,
                            policy: self.policy,
                        },
                        id,
                        &source,
                        &target,
                        &captures,
                    )?;
                    transfer_counts.insert(id, result.count);
                    result.solid
                }
                (model::ADVANCED_TYPE, model::ADVANCED_SCHEMA) => {
                    let (source, captures) =
                        model::read_advanced(document, id).map_err(|e| error(Some(id), e))?;
                    let selected =
                        profiles.advanced(&source, id, &solids, &topologies, interrupt)?;
                    consumed_by_feature.extend(selected.supports);
                    crate::advanced::build(
                        crate::advanced::Inputs {
                            backend,
                            revision,
                            parameters: context.parameters(),
                            solids: &solids,
                            topologies: &topologies,
                            policy: self.policy,
                            sections: selected.sections,
                            path: selected.path,
                            rails: selected.rails,
                        },
                        id,
                        &source,
                        &captures,
                    )?
                }
                (model::SPLIT_TYPE, model::SPLIT_V2_SCHEMA) => {
                    let source =
                        model::read_split_v2(document, id).map_err(|e| error(Some(id), e))?;
                    let solid = crate::split::ExplicitSplit {
                        document,
                        revision,
                        parameters: context.parameters(),
                        solids: &solids,
                        topologies: &topologies,
                        policy: self.policy,
                        interrupt,
                    }
                    .build(id, &source)?;
                    consumed_by_feature.extend(
                        source
                            .consumed_inputs()
                            .iter()
                            .map(|input| (input.body, input.producer)),
                    );
                    solid
                }
                (model::PATCH_TYPE, 1) => {
                    let patch = model::read_patch(document, id).map_err(|e| error(Some(id), e))?;
                    if step_surfaces.is_none() {
                        step_surfaces = Some(crate::imports::build_step_surfaces(
                            document,
                            context.parameters(),
                            self.policy,
                        )?);
                    }
                    let (_, sheet) = step_surfaces
                        .as_ref()
                        .and_then(|s| s.get(&patch.surface))
                        .ok_or_else(|| error(Some(id), "Patch source surface is missing"))?;
                    sheet
                        .patch_join(&patch, id, self.policy)
                        .map_err(|e| error(Some(id), e))?
                }
                (model::SURFACE_SPLIT_TYPE, model::SURFACE_SPLIT_SCHEMA) => {
                    let source =
                        model::read_surface_split(document, id).map_err(|e| error(Some(id), e))?;
                    if step_surfaces.is_none() {
                        step_surfaces = Some(crate::imports::build_step_surfaces(
                            document,
                            context.parameters(),
                            self.policy,
                        )?);
                    }
                    let solid = crate::split::surface(
                        document,
                        id,
                        &source,
                        &solids,
                        step_surfaces.as_ref().expect("read above"),
                        self.policy,
                        interrupt,
                    )?;
                    consumed_by_feature.extend(
                        source
                            .consumed_inputs()
                            .iter()
                            .map(|input| (input.body, input.producer)),
                    );
                    solid
                }
                (model::SPLIT_TYPE, model::SPLIT_SCHEMA) => {
                    let source = model::read_split(document, id).map_err(|e| error(Some(id), e))?;
                    let solid = crate::split::build(
                        document,
                        id,
                        &source,
                        &solids,
                        self.policy,
                        interrupt,
                    )?;
                    consumed_by_feature.extend(
                        source
                            .consumed_inputs()
                            .iter()
                            .map(|input| (input.body, input.producer)),
                    );
                    solid
                }
                (model::BOOLEAN_TYPE, model::BOOLEAN_SCHEMA) => {
                    let source =
                        model::read_boolean(document, id).map_err(|e| error(Some(id), e))?;
                    source
                        .target
                        .resolve_producer(document)
                        .map_err(|e| error(Some(id), e))?;
                    let target = solids.get(&source.target.producer).ok_or_else(|| {
                        error(Some(id), "Boolean target has no current exact solid")
                    })?;
                    let operation = match source.operation {
                        Operation::Join => multicad_kernel::BooleanOperation::Union,
                        Operation::Cut => multicad_kernel::BooleanOperation::Subtract,
                        Operation::Intersect => multicad_kernel::BooleanOperation::Intersect,
                        _ => {
                            return Err(error(
                                Some(id),
                                "Unsupported standalone Boolean operation",
                            ));
                        }
                    };
                    let mut operands = Vec::with_capacity(source.tools.len() + 1);
                    operands.push(target);
                    for input in &source.tools {
                        checkpoint(interrupt)?;
                        input
                            .resolve_producer(document)
                            .map_err(|e| error(Some(id), e))?;
                        let tool = solids.get(&input.producer).ok_or_else(|| {
                            error(Some(id), "Boolean tool has no current exact solid")
                        })?;
                        operands.push(tool);
                    }
                    let analytic = if backend == GeometryBackend::Rust {
                        let certified = Solid::boolean_planar_certified(
                            &operands, operation, id, self.policy, interrupt,
                        ).map(|result| result.and_then(|solid| solid.ok_or_else(|| {
                            multicad_kernel::GeometryError {
                                operation: "planar Boolean",
                                kind: multicad_kernel::GeometryErrorKind::InvalidResult,
                                message: "Boolean removed all material; no output body can be committed".into(),
                            }
                        })));
                        certified
                            .or_else(|| {
                                Solid::boolean_spline_cap_relief(
                                    &operands,
                                    operation,
                                    id,
                                    self.policy,
                                    interrupt,
                                )
                            })
                            .or_else(|| match operation {
                                multicad_kernel::BooleanOperation::Union => {
                                    Solid::union_coaxial_cylinders(&operands, id, self.policy)
                                        .or_else(|| {
                                            Solid::union_round_rectangular_stack(
                                                &operands,
                                                id,
                                                self.policy,
                                            )
                                        })
                                        .or_else(|| {
                                            Solid::union_quarter_rounds(&operands, id, self.policy)
                                        })
                                        .or_else(|| {
                                            Solid::union_planar_pieces(&operands, id, self.policy)
                                        })
                                }
                                multicad_kernel::BooleanOperation::Subtract => target
                                    .subtract_warped_tools(&operands[1..], id, self.policy)
                                    .or_else(|| {
                                        target.subtract_cylindrical_compound_tools(
                                            &operands[1..],
                                            self.policy,
                                        )
                                    }),
                                multicad_kernel::BooleanOperation::Intersect => {
                                    Solid::intersect_warped_box(&operands, id, self.policy)
                                }
                            })
                    } else {
                        None
                    };
                    let solid = if let Some(analytic) = analytic {
                        analytic.map_err(|e| error(Some(id), e))?
                    } else {
                        let removed = || {
                            error(
                                Some(id),
                                "Boolean removed all material; no output body can be committed",
                            )
                        };
                        let mut result: Option<Solid> = None;
                        for &tool in &operands[1..] {
                            checkpoint(interrupt)?;
                            let next = result.as_ref().unwrap_or(target).boolean(
                                tool,
                                operation,
                                self.policy,
                            );
                            match next {
                                Err(cause)
                                    if backend == GeometryBackend::Rust
                                        && operation
                                            == multicad_kernel::BooleanOperation::Subtract
                                        && cause.kind == GeometryErrorKind::Unsupported =>
                                {
                                    // Trim all tools against the original stock so adjacent cuts
                                    // share boundaries in a single planar evaluation.
                                    let cut = target.rust_subtract_planar_tools(
                                        &operands[1..],
                                        id,
                                        self.policy,
                                    );
                                    result = Some(match cut {
                                        Err(e) if e.kind == GeometryErrorKind::Unsupported => {
                                            return Err(error(Some(id), cause));
                                        }
                                        cut => cut
                                            .map_err(|e| error(Some(id), e))?
                                            .ok_or_else(removed)?,
                                    });
                                    break;
                                }
                                next => {
                                    result = Some(
                                        next.map_err(|e| error(Some(id), e))?
                                            .ok_or_else(removed)?,
                                    );
                                }
                            }
                        }
                        result.ok_or_else(|| error(Some(id), "Boolean requires a tool"))?
                    };
                    if solid.solid_count().map_err(|e| error(Some(id), e))? != 1 {
                        return Err(error(
                            Some(id),
                            "Boolean produced disconnected fragments; independent Split outputs are not supported yet",
                        ));
                    }
                    if !source.keep_tools {
                        consumed_by_feature
                            .extend(source.tools.iter().map(|tool| (tool.body, tool.producer)));
                    }
                    solid
                }
                (kind, version) => {
                    return Err(error(
                        Some(id),
                        format!("No native model provider for {kind} schema {version}"),
                    ));
                }
            };
            let solid = if let Some(blocks) = vertical.get(&id) {
                crate::levels::vertical::extend(solid, blocks, id, self.policy, backend, interrupt)?
            } else {
                solid
            };
            let elapsed = feature_started.elapsed().as_secs_f64() * 1000.;
            if let Some(total) = timings.feature_providers_ms.get_mut(&definition.type_id) {
                *total += elapsed;
            } else {
                timings
                    .feature_providers_ms
                    .insert(definition.type_id.clone(), elapsed);
            }
            checkpoint(interrupt)?;
            let publication_started = std::time::Instant::now();
            let TopologyDisplay {
                topology,
                edges,
                vertices,
            } = solid
                .topology_with_display(
                    id,
                    revision,
                    (!self.omit_display).then_some(self.mesh.linear_deflection_mm),
                )
                .map_err(|e| error(Some(id), e))?;
            let snapshot = ShapeSnapshot {
                producer: id,
                bounds: solid.bounds().map_err(|e| error(Some(id), e))?,
                volume_mm3: solid.volume_mm3().map_err(|e| error(Some(id), e))?,
                solid_count: solid.solid_count().map_err(|e| error(Some(id), e))?,
                mesh: Arc::new(if self.omit_display {
                    Mesh {
                        vertices: vec![],
                        indices: vec![],
                        face_indices: vec![],
                    }
                } else {
                    solid.mesh(self.mesh).map_err(|e| error(Some(id), e))?
                }),
                edges: Arc::new(edges),
                coplanar_edges: Arc::new(if self.omit_display {
                    BTreeSet::new()
                } else {
                    solid.coplanar_edge_indices()
                }),
                vertices: Arc::new(vertices),
                topology: topology.clone(),
            };
            timings.shape_publication_ms += publication_started.elapsed().as_secs_f64() * 1000.;
            triangles = triangles.saturating_add(snapshot.mesh.indices.len() / 3);
            if triangles > MAX_MODEL_TRIANGLES {
                return Err(error(
                    Some(id),
                    "Model display exceeds the triangle budget; use coarser detail",
                ));
            }
            let snapshot = Arc::new(snapshot);
            consumed_versions.extend(consumed_by_feature.iter().copied());
            if let (Some(cached), Some(key)) = (cached.as_mut(), key) {
                let extras = crate::eval_cache::Extras {
                    panel_frame: panel_frames.get(&id).copied(),
                    sheet_layout: sheet_layouts.get(&id).cloned(),
                    member_path: member_paths.get(&id).copied(),
                    consumed: consumed_by_feature,
                };
                cached.store(key, &solid, &snapshot, extras);
            }
            topologies.insert(id, topology);
            shapes.insert(id, snapshot);
            solids.insert(id, solid);
        }
        drop(cached);
        // Surface bodies are reference geometry beside the Parts: they take
        // no part in features, Booleans, mass or physical leaves, but their
        // topology can be referenced like any other evaluated shape.
        let mut surfaces = BTreeMap::new();
        let mut surface_shapes = BTreeMap::new();
        if roots.is_none() {
            let started = std::time::Instant::now();
            let built = match step_surfaces.take() {
                Some(built) => built,
                None => crate::imports::build_step_surfaces(
                    document,
                    context.parameters(),
                    self.policy,
                )?,
            };
            for (id, (source, surface)) in built {
                checkpoint(interrupt)?;
                let topology = surface.topology(id, revision);
                let (mesh, edges) = if self.omit_display {
                    (
                        Mesh {
                            vertices: vec![],
                            indices: vec![],
                            face_indices: vec![],
                        },
                        vec![],
                    )
                } else {
                    (
                        surface
                            .display_mesh(self.mesh)
                            .map_err(|e| error(Some(id), e))?,
                        surface
                            .display_edges(self.mesh.linear_deflection_mm)
                            .map_err(|e| error(Some(id), e))?,
                    )
                };
                triangles = triangles.saturating_add(mesh.indices.len() / 3);
                if triangles > MAX_MODEL_TRIANGLES {
                    return Err(error(
                        Some(id),
                        "Model display exceeds the triangle budget; use coarser detail",
                    ));
                }
                topologies.insert(id, topology.clone());
                surface_shapes.insert(
                    id,
                    Arc::new(SurfaceShapeSnapshot {
                        producer: id,
                        source,
                        bounds: surface.bounds(),
                        area_mm2: surface.area_mm2(),
                        mesh: Arc::new(mesh),
                        topology,
                        edges: Arc::new(edges),
                        border_edges: surface.border_edges(),
                    }),
                );
                surfaces.insert(id, surface);
            }
            timings.shape_publication_ms += started.elapsed().as_secs_f64() * 1000.;
        }
        let pair_started = std::time::Instant::now();
        let gear_pair_checks = if roots.is_none() {
            let inputs = crate::gear_pairs::ValidationInputs {
                document,
                evaluated: context.parameters(),
                solids: &solids,
                occurrences: &occurrences,
                revision,
                policy: self.policy,
                interrupt,
            };
            match backend {
                GeometryBackend::OpenCascade => {
                    crate::gear_pairs::validate(inputs, Some(pair_proofs))?
                }
                GeometryBackend::Rust => {
                    crate::gear_pairs::validate_rust(inputs, Some(pair_proofs))?
                }
            }
        } else {
            BTreeMap::new()
        };
        checkpoint(interrupt)?;
        timings.pair_validation_ms = pair_started.elapsed().as_secs_f64() * 1000.;
        let reference_started = std::time::Instant::now();
        let mut modeled_fences = BTreeMap::new();
        if roots.is_none() {
            for id in model::modeled_fences(document) {
                checkpoint(interrupt)?;
                modeled_fences.insert(
                    id,
                    profiles.modeled_fence_evaluation(
                        id,
                        &solids,
                        &topologies,
                        &shapes,
                        interrupt,
                    )?,
                );
            }
        }
        // Artwork may depend on the very face it marks. Resolve it only
        // after every solid and downstream opening has been rebuilt, even
        // on cache hits. Etching is never a solid operation.
        if roots.is_none() || focus.is_some() {
            let external = profiles.external_sources(&solids, &topologies);
            for producer in bodies.values() {
                let Some(layout) = sheet_layouts.get_mut(producer) else {
                    continue;
                };
                let source = model::read_sheet(document, layout.forming_feature)
                    .map_err(|e| error(Some(*producer), e))?;
                if source.etchings.is_empty() {
                    continue;
                }
                layout.etchings = crate::sheet_metal::place_etchings(
                    document,
                    layout,
                    &source.etchings,
                    self.policy,
                    profiles.queries,
                    |sketch| {
                        checkpoint(interrupt)?;
                        Profiles::evaluate_sketch(
                            &context,
                            &mut profiles.references,
                            &external,
                            sketch,
                            interrupt,
                        )
                    },
                )?;
            }
        }
        let mut references = profiles
            .references
            .take()
            .unwrap_or_else(|| references::ReferenceInspector::new(document, revision))
            .inspect(&topologies);
        if focus.is_some() {
            references
                .entries
                .retain(|entry| needed.contains(&entry.address.owner));
        }
        crate::external::complete_report(
            self,
            &crate::external::Sources {
                document,
                revision,
                parameters: context.parameters(),
                body_heads: &bodies,
                solids: &solids,
                topologies: &topologies,
                policy: self.policy,
            },
            &mut references,
            roots.is_none(),
            backend,
            interrupt,
        )?;
        timings.reference_resolution_ms = reference_started.elapsed().as_secs_f64() * 1000.;
        if roots.is_some() {
            bodies.retain(|_, producer| shapes.contains_key(producer));
        }
        let consumed_bodies = bodies
            .iter()
            .filter_map(|(body, producer)| {
                consumed_versions
                    .contains(&(*body, *producer))
                    .then_some(*body)
            })
            .collect::<BTreeSet<_>>();
        let body_sources = bodies.clone();
        bodies.retain(|body, _| !consumed_bodies.contains(body));
        for body in body_sources.keys() {
            if model::scale_component_owner(document, *body)
                .map_err(|e| error(Some(*body), e))?
                .is_some()
            {
                bodies.remove(body);
            }
        }
        let definitions = model::assembly_definition_parts(document).map_err(|e| error(None, e))?;
        let reusable = model::reusable_assemblies(document).map_err(|e| error(None, e))?;
        let fence_sections = model::modeled_fences(document)
            .filter_map(|id| model::read_modeled_fence(document, id).ok())
            .filter_map(
                |source| match document.get(source.assembly).map(|e| &e.data) {
                    Some(EntityData::Assembly { instances }) => Some(instances),
                    _ => None,
                },
            )
            .flatten()
            .copied()
            .collect::<BTreeSet<_>>();
        let referenced_components = document
            .entities()
            // A fence repeats the selected source without replacing an
            // existing physical Assembly occurrence.
            .filter(|entity| !fence_sections.contains(&entity.id))
            .filter_map(|e| {
                if let EntityData::Instance { component, .. } = e.data {
                    Some(component)
                } else {
                    None
                }
            })
            .collect::<BTreeSet<_>>();
        for entity in document.entities() {
            if matches!(&entity.data,EntityData::Assembly{instances}if !instances.is_empty())
                && (focus == Some(entity.id)
                    || (!reusable.contains(&entity.id)
                        && !referenced_components.contains(&entity.id)))
                && let Some(shape) = shapes.get(&entity.id)
            {
                occurrences.insert(
                    entity.id,
                    Arc::new(crate::OccurrenceSnapshot {
                        instance: entity.id,
                        component: entity.id,
                        producer: entity.id,
                        pose: Default::default(),
                        bounds: shape.bounds,
                        topology: shape.topology.clone(),
                    }),
                );
            }
        }
        let members = model::assembly_member_instances(document).map_err(|e| error(None, e))?;
        // A placed building's level is edited in its own local frame. Its
        // physical roots can belong to the enclosing placement's assembly.
        let local_level = focus.and_then(|id| document.get(id)).is_some_and(|entity|
            matches!(&entity.data,EntityData::Extension{definition,..} if definition.type_id==model::LEVEL_KIND));
        bodies.retain(|body, _| local_level || focus == Some(*body) || !definitions.contains(body));
        occurrences.retain(|instance, _| {
            local_level || focus == Some(*instance) || !members.contains(instance)
        });
        if focus.is_some() {
            // Assembly dependencies supply geometry, but must not be drawn a
            // second time as separate parts at the origin.
            let visible: BTreeSet<_> = roots.iter().flatten().copied().collect();
            bodies.retain(|id, _| visible.contains(id));
            occurrences.retain(|id, _| visible.contains(id));
        }
        for (body, producer) in &body_sources {
            if let Some(shape) = shapes.get(producer) {
                leaves.part(
                    *body,
                    *body,
                    *producer,
                    Default::default(),
                    shape.bounds,
                    shape.topology.clone(),
                )?;
            }
        }
        let leaf_occurrences = leaves
            .snapshots
            .iter()
            .filter(|(path, _)| {
                bodies.contains_key(&path.root) || occurrences.contains_key(&path.root)
            })
            .map(|(path, leaf)| (path.clone(), leaf.clone()))
            .collect::<BTreeMap<_, _>>();
        if leaf_occurrences.len() > model::MAX_ASSEMBLY_LEAVES {
            return Err(error(
                None,
                format!(
                    "Physical Assembly expansion exceeds the {}-leaf budget",
                    model::MAX_ASSEMBLY_LEAVES
                ),
            ));
        }
        let full = roots.is_none();
        let mut model = Model {
            backend,
            policy: self.policy,
            solids: Rc::new(solids),
            surfaces: Rc::new(surfaces),
            leaves: Rc::new(leaves),
            gear_pair_checks: Rc::new(gear_pair_checks),
            timings,
            publication_pages: None,
            snapshot: Arc::new(ModelSnapshot {
                screw_connection_checks: vec![],
                scope: match focus {
                    Some(id) => EvaluationScope::Submodel(id),
                    None => roots.map_or(EvaluationScope::Full, EvaluationScope::Sources),
                },
                stamp,
                shapes,
                bodies,
                body_sources,
                occurrences,
                leaf_occurrences,
                consumed_bodies,
                cut_targets: vec![],
                transfer_counts,
                modeled_fences,
                references,
                envelope_boxes: BTreeMap::new(),
                plant_occurrences: BTreeSet::new(),
                plant_root_spaces: BTreeMap::new(),
                guide_outlines: BTreeMap::new(),
                panel_frames,
                member_paths,
                sheet_layouts,
                fdm_aids: Ok(vec![]),
                surface_shapes,
            }),
        };
        if full {
            let connection_started = std::time::Instant::now();
            let validate = match backend {
                GeometryBackend::OpenCascade => crate::screw_connections::validate,
                GeometryBackend::Rust => crate::screw_connections::validate_rust,
            };
            Arc::make_mut(&mut model.snapshot).screw_connection_checks =
                validate(document, revision, context.parameters(), &model, interrupt)?;
            model.timings.connection_validation_ms =
                connection_started.elapsed().as_secs_f64() * 1000.;
        }
        if full {
            let envelopes = model.envelope_boxes(document, context.parameters());
            let plants = crate::plant_overlays::evaluated(&model, document, context.parameters())?;
            let guides = model.guide_outlines(document, context.parameters());
            let aids = model::aids(document)
                .next()
                .map(|_| model.fdm_aids(document).map_err(|e| e.to_string()));
            let snapshot = Arc::make_mut(&mut model.snapshot);
            snapshot.envelope_boxes = envelopes;
            snapshot.plant_occurrences = plants.instances;
            snapshot.plant_root_spaces = plants.root_spaces;
            snapshot.guide_outlines = guides;
            if let Some(aids) = aids {
                snapshot.fdm_aids = aids;
            }
        }
        Ok(model)
    }
}

/// Explicit source queries are bounded and preserve identity rather than silently
/// substituting the latest display geometry or guessing sibling producers.
pub fn validate_source_roots(
    document: &Document,
    roots: &[EntityId],
) -> Result<Vec<EntityId>, ModelError> {
    let unique: BTreeSet<_> = roots.iter().copied().collect();
    if roots.is_empty()
        || roots.len() > 128
        || unique.len() != roots.len()
        || unique.iter().any(EntityId::is_nil)
    {
        return Err(error(
            None,
            "Source inspection requires 1..128 unique non-nil roots",
        ));
    }
    for id in &unique {
        if !matches!(
            document.get(*id).map(|e| &e.data),
            Some(
                EntityData::Feature { .. }
                    | EntityData::Part { .. }
                    | EntityData::Instance { .. }
                    | EntityData::Assembly { .. }
                    | EntityData::Plane { .. }
            )
        ) {
            return Err(error(
                Some(*id),
                "Source inspection roots must be Features, Parts, Instances or sketch Planes",
            ));
        }
    }
    Ok(unique.into_iter().collect())
}

fn build_primitive(
    primitive: model::ResolvedPrimitive,
    feature: EntityId,
    policy: GeometryPolicy,
) -> Result<Solid, multicad_kernel::GeometryError> {
    let (frame, outer, height) = match primitive {
        model::ResolvedPrimitive::Box {
            size_mm: [width, depth, height],
            frame,
        } => {
            let points = [[0., 0.], [width, 0.], [width, depth], [0., depth]];
            (
                frame,
                (0..4)
                    .map(|i| CurvedEdge2d::Line {
                        a: points[i],
                        b: points[(i + 1) % 4],
                    })
                    .collect(),
                height,
            )
        }
        model::ResolvedPrimitive::Cylinder {
            radius_mm,
            height_mm,
            frame,
        } => (
            frame,
            vec![CurvedEdge2d::Circle {
                center: [0., 0.],
                radius_mm,
            }],
            height_mm,
        ),
        model::ResolvedPrimitive::Sphere { radius_mm, frame } => {
            let a = [0., -radius_mm];
            let b = [0., radius_mm];
            let profile = CurvedProfile {
                frame: PlaneFrame {
                    origin: frame.origin,
                    u: frame.u,
                    v: frame.n,
                },
                outer: vec![
                    CurvedEdge2d::Arc {
                        center: [0., 0.],
                        a,
                        b,
                        clockwise: false,
                    },
                    CurvedEdge2d::Line { a: b, b: a },
                ],
                holes: vec![],
            };
            return Solid::revolve_curved_profile_named(
                &profile,
                RevolutionAxis {
                    origin_mm: frame.origin,
                    direction: frame.n,
                },
                std::f64::consts::TAU,
                feature,
                &[
                    Origin {
                        source: feature,
                        role: "primitive.edge.0".into(),
                    },
                    Origin {
                        source: feature,
                        role: "primitive.edge.1".into(),
                    },
                ],
                policy,
            );
        }
    };
    let origins: Vec<_> = (0..outer.len())
        .map(|i| Origin {
            source: feature,
            role: format!("primitive.edge.{i}"),
        })
        .collect();
    let profile = CurvedProfile {
        frame: PlaneFrame {
            origin: frame.origin,
            u: frame.u,
            v: frame.v,
        },
        outer,
        holes: vec![],
    };
    Solid::extrude_curved_profile_vector_named(
        &profile,
        frame.n.map(|n| n * height),
        feature,
        &origins,
        policy,
    )
}

#[cfg(test)]
mod owner_cache_scope_tests {
    use super::*;
    use multicad_core::commands::{Actor, Channel, Session};

    fn fixture() -> (Document, EntityId) {
        let mut session = Session::new(Document::new("Owner cache").unwrap()).unwrap();
        let request = model::PrimitiveRequest::new(
            "Box",
            model::PrimitiveParameters::Box {
                size: [model::length(10.), model::length(20.), model::length(5.)],
                frame: Default::default(),
            },
        );
        session
            .commit(
                model::prepare_primitive(&session, 0, Actor::local(Channel::Ui), &request)
                    .unwrap()
                    .prepared,
            )
            .unwrap();
        (session.document().clone(), request.feature)
    }
    fn reused(feature: EntityId) -> bool {
        crate::worker_cache::with_current_cache(|cache| {
            cache.unwrap().last_compile().reused.contains(&feature)
        })
    }
    #[test]
    fn ordinary_and_source_compilers_share_only_the_current_owner_scope() {
        let (document, feature) = fixture();
        crate::worker_cache::with_current_cache(|cache| assert!(cache.is_none()));
        crate::with_evaluation_cache(|| {
            let compiler = Compiler::default();
            compiler.compile(&document, 1).unwrap();
            assert!(!reused(feature));
            compiler.compile(&document, 2).unwrap();
            assert!(reused(feature));
            compiler.compile_sources(&document, 3, &[feature]).unwrap();
            assert!(reused(feature));
            // Holding the ambient mutable borrow makes recursive compilation
            // deliberately uncached rather than panicking on RefCell reentry.
            crate::worker_cache::with_current_cache(|cache| {
                assert!(cache.is_some());
                compiler.compile(&document, 4).unwrap();
            });
            let other_document = document.clone();
            std::thread::spawn(move || {
                crate::worker_cache::with_current_cache(|cache| assert!(cache.is_none()));
                crate::with_evaluation_cache(|| {
                    Compiler::default().compile(&other_document, 1).unwrap();
                    assert!(!reused(feature));
                });
            })
            .join()
            .unwrap();
        });
        crate::worker_cache::with_current_cache(|cache| assert!(cache.is_none()));
        crate::with_evaluation_cache(|| {
            Compiler::default().compile(&document, 1).unwrap();
            assert!(!reused(feature));
        });
    }
}
