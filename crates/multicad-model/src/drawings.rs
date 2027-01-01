//! Exact drawing generation consumes owned native model solids. External source
//! producers register against the same view contract rather than a mesh path.
use crate::{Model, ModelError, compiler::error};
use multicad_core::{
    document::{Document, EntityData, EntityId},
    drawings::*,
    materials::{self, HatchPattern},
};
use multicad_kernel::{DrawingHatch, DrawingProjection, DrawingSolid, PlaneFrame, Solid};
use multicad_precision::PortableMath as _;
use std::collections::{BTreeMap, BTreeSet};
mod columns;
mod dimension_edges;
mod dimension_points;
mod grain;
mod ground;
mod holes;
mod pcb;
mod poses;
mod surface_edges;
mod weld_symbols;
pub use grain::{GRAIN_LINE_MM, GRAIN_RGB, GRAIN_SPACING_MM};

pub enum DrawingShape<'a> {
    Borrowed(&'a Solid),
    Owned(Solid),
}
impl DrawingShape<'_> {
    fn solid(&self) -> &Solid {
        match self {
            Self::Borrowed(s) => s,
            Self::Owned(s) => s,
        }
    }
}
pub struct DrawingBody<'a> {
    pub identity: EntityId,
    pub material_part: EntityId,
    pub shape: DrawingShape<'a>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum DrawingSourceKind {
    Model,
    FlatPattern,
    Exploded,
}
#[derive(Clone, Copy, Debug)]
pub struct DrawingBudget {
    pub views: usize,
    pub vectors: usize,
    pub preview_points: usize,
}
impl Default for DrawingBudget {
    fn default() -> Self {
        Self {
            views: 256,
            vectors: 200_000,
            preview_points: 2_000_000,
        }
    }
}
pub trait DrawingSourceProvider {
    fn resolve<'a>(
        &self,
        document: &Document,
        model: &'a Model,
        source: &ViewSource,
    ) -> Result<Vec<DrawingBody<'a>>, ModelError>;
}

/// Exact projections of direct Parts and placed Instances can evaluate their
/// input closures, including the sources of their persistent dimensions.
pub fn drawing_preview_sources(document: &Document, page: EntityId) -> Option<Vec<EntityId>> {
    let page = books(document).find_map(|book| {
        read(document, book)
            .ok()?
            .pages
            .into_iter()
            .find(|p| p.id == page)
    })?;
    let roots = drawing_roots(document, &[page])?;
    crate::validate_source_roots(document, &roots.into_iter().collect::<Vec<_>>()).ok()
}

/// Derive the complete dependency roots from canonical page IDs. An
/// unprovable closure, schedule table or published dimension requires the full model.
/// This is separate from the caller-supplied 128-root inspection API.
pub(crate) fn publication_roots(
    document: &Document,
    pages: &BTreeSet<EntityId>,
) -> Option<Vec<EntityId>> {
    let mut pending = pages.clone();
    let mut selected = Vec::new();
    for book in books(document) {
        for page in read(document, book).ok()?.pages {
            if pending.remove(&page.id) {
                if page.annotations.iter().any(|a| {
                    matches!(
                        a.kind,
                        AnnotationKind::Dimension { .. }
                            | AnnotationKind::Table {
                                schedule: Some(_),
                                ..
                            }
                    )
                }) {
                    return None;
                }
                selected.push(page);
            }
        }
        if pending.is_empty() {
            break;
        }
    }
    if !pending.is_empty() {
        return None;
    }
    let roots = drawing_roots(document, &selected)?;
    (!roots.is_empty() && roots.len() <= multicad_core::model::MAX_ASSEMBLY_LEAVES)
        .then(|| roots.into_iter().collect())
}

fn drawing_roots(document: &Document, pages: &[Page]) -> Option<BTreeSet<EntityId>> {
    let mut roots = BTreeSet::new();
    let mut heads = BTreeSet::new();
    let members = multicad_core::model::assembly_member_instances(document).ok()?;
    let definitions = multicad_core::model::assembly_definition_parts(document).ok()?;
    let mut add_source = |id| {
        match &document.get(id)?.data {
            EntityData::Part { features, .. } if !definitions.contains(&id) => {
                let head = features.iter().rev().find(|feature| {
                    matches!(
                        document.get(**feature).map(|e| &e.data),
                        Some(EntityData::Feature {
                            suppressed: false,
                            ..
                        })
                    )
                })?;
                heads.insert(*head);
            }
            EntityData::Instance { .. } if !members.contains(&id) => {}
            _ => return None,
        }
        roots.insert(id);
        Some(())
    };
    for page in pages {
        // A named pose may drive a joint outside the view's source closure.
        if !page.view_poses.is_empty() {
            return None;
        }
        // Weld steps come from the complete schedule, even if a view shows only
        // a subset of its welds. Use the same model scope as drawing export.
        if !page.weld_symbol_views.is_empty()
            && multicad_core::model::welds(document).next().is_some()
        {
            return None;
        }
        for view in &page.views {
            let ViewSource::Model { entities } = &view.source else {
                return None;
            };
            // Unguided section and detail regions clip the listed geometry
            // in the saved frame. They have the same source closure as a projection.
            if view.guide.is_some() || entities.is_empty() {
                return None;
            }
            for &id in entities {
                add_source(id)?;
            }
        }
        for annotation in &page.annotations {
            if let AnnotationKind::Dimension { measure, .. } = &annotation.kind {
                for reference in measure.references() {
                    add_source(reference.source)?;
                }
            }
        }
    }
    // Boolean and Split can consume the selected version from outside its
    // input closure. A downstream producer requires the full membership check.
    if document.entities().any(|entity| {
        matches!(&entity.data,
        EntityData::Feature { inputs, suppressed: false, .. }
            if inputs.iter().any(|input| heads.contains(&input.target)))
    }) {
        return None;
    }
    Some(roots)
}
pub struct DrawingProviders {
    measuring: BTreeSet<EntityId>,
    providers: BTreeMap<DrawingSourceKind, Box<dyn DrawingSourceProvider>>,
}
impl Default for DrawingProviders {
    fn default() -> Self {
        Self {
            measuring: BTreeSet::new(),
            providers: BTreeMap::from([(
                DrawingSourceKind::Model,
                Box::new(ModelDrawingSource) as Box<dyn DrawingSourceProvider>,
            )]),
        }
    }
}
impl DrawingProviders {
    /// Only for preliminary, automatic placement. The final drawing is
    /// always regenerated at the user's chosen or fitted scale.
    pub fn measuring_views(mut self, ids: impl IntoIterator<Item = EntityId>) -> Self {
        self.measuring.extend(ids);
        self
    }

    /// Avoid spending the entire preview budget on sub-pixel samples at
    /// the provisional page scale (often 1:1). The projected bounds only
    /// seed chord precision. The actual vectors still determine placement.
    fn measurement_tolerance(
        &self,
        view: &DrawingView,
        page: Option<&Page>,
        bodies: &[DrawingBody<'_>],
    ) -> Option<f64> {
        if !self.measuring.contains(&view.id)
            || view.kind != ViewKind::Projection
            || view.guide.is_some()
        {
            return None;
        }
        let dimensions = page?.settings.dimensions();
        let mut min = [f64::INFINITY; 2];
        let mut max = [f64::NEG_INFINITY; 2];
        for body in bodies {
            let b = body.shape.solid().bounds().ok()?;
            for (i, axis) in [view.frame.u, view.frame.v].iter().enumerate() {
                let (mut lo, mut hi) = (0., 0.);
                for (j, &component) in axis.iter().enumerate() {
                    let [a, b] =
                        [b.min[j], b.max[j]].map(|x| (x - view.frame.origin_mm[j]) * component);
                    lo += a.min(b);
                    hi += a.max(b);
                }
                min[i] = min[i].min(lo);
                max[i] = max[i].max(hi);
            }
        }
        // Use the entire sheet so the estimate errs on the finer side.
        let extent = [0, 1].map(|i| max[i] - min[i]);
        let estimate = fit_scale(extent, dimensions, FitMode::Exact).ok()?;
        let scale = scale_factor(estimate).min(scale_factor(view.scale));
        Some((view.paper_chord_tolerance_mm / scale).min(1e4))
    }

    pub fn register(
        &mut self,
        kind: DrawingSourceKind,
        provider: Box<dyn DrawingSourceProvider>,
    ) -> Result<(), String> {
        if self.providers.contains_key(&kind) {
            return Err("A drawing source provider is already registered".into());
        }
        self.providers.insert(kind, provider);
        Ok(())
    }
    /// The view's bodies without the parts its page filter hides (CAD-438).
    fn resolve_shown<'a>(
        &self,
        document: &Document,
        model: &'a Model,
        view: &DrawingView,
        filter: Option<&ViewPartFilter>,
    ) -> Result<Vec<DrawingBody<'a>>, ModelError> {
        let bodies = self.resolve(document, model, &view.source)?;
        let Some(filter) = filter else {
            return Ok(bodies);
        };
        let shown: Vec<_> = bodies
            .into_iter()
            .filter(|body| filter.shows(document, body.material_part))
            .collect();
        if shown.is_empty() {
            return Err(error(
                Some(view.id),
                "The view's part filter hides every part; show a part or change the tag filter",
            ));
        }
        Ok(shown)
    }
    fn resolve<'a>(
        &self,
        document: &Document,
        model: &'a Model,
        source: &ViewSource,
    ) -> Result<Vec<DrawingBody<'a>>, ModelError> {
        let kind = match source {
            ViewSource::Model { .. } => DrawingSourceKind::Model,
            ViewSource::FlatPattern { .. } => DrawingSourceKind::FlatPattern,
            ViewSource::Exploded { .. } => DrawingSourceKind::Exploded,
        };
        self.providers
            .get(&kind)
            .ok_or_else(|| {
                error(
                    None,
                    format!("{kind:?} drawing source provider is unavailable"),
                )
            })?
            .resolve(document, model, source)
    }
}
struct ModelDrawingSource;
impl DrawingSourceProvider for ModelDrawingSource {
    fn resolve<'a>(
        &self,
        document: &Document,
        model: &'a Model,
        source: &ViewSource,
    ) -> Result<Vec<DrawingBody<'a>>, ModelError> {
        let ViewSource::Model { entities } = source else {
            return Err(error(None, "Expected model drawing source"));
        };
        let hierarchy =
            multicad_core::hierarchy::Index::new(document).map_err(|e| error(None, e))?;
        let mut selected = BTreeSet::new();
        let mut pending: Vec<_> = entities.iter().map(|id| (*id, true)).collect();
        let mut containers = BTreeSet::new();
        while let Some((id, explicit)) = pending.pop() {
            let entity = document.get(id).ok_or_else(|| {
                error(
                    Some(id),
                    "Drawing source is missing; repair the source selection",
                )
            })?;
            match entity.data {
                EntityData::Part { .. } => {
                    if model.snapshot().consumed_bodies.contains(&id) {
                        if explicit {
                            return Err(error(
                                Some(id),
                                "Selected Part is consumed by a later operation",
                            ));
                        }
                    } else {
                        selected.insert(id);
                    }
                }
                EntityData::Instance { .. } => {
                    selected.insert(id);
                }
                EntityData::Assembly { .. } | EntityData::Group { .. } => {
                    if containers.insert(id) {
                        pending.extend(
                            hierarchy
                                .children(Some(id))
                                .map_err(|e| error(Some(id), e))?
                                .into_iter()
                                .map(|id| (id, false)),
                        );
                    }
                }
                _ if explicit => {
                    return Err(error(
                        Some(id),
                        "Choose Parts, placed Parts, components or groups as drawing sources",
                    ));
                }
                _ => {}
            }
        }
        if selected.is_empty() {
            return Err(error(None, "Drawing source contains no final solid Parts"));
        }
        let mut bodies = vec![];
        let local = multicad_core::model::included_project_members(document);
        for id in selected {
            // A placed Assembly, such as a symbol, projects its world-placed
            // leaf Parts so each keeps its own material and section hatch.
            // Drawing the outer placement uses world coordinates. Copied
            // sheets still reference the member in its original frame.
            if local.contains(&id)
                || model
                    .snapshot()
                    .occurrences
                    .get(&id)
                    .is_some_and(|occurrence| {
                        !matches!(
                            document.get(occurrence.component).map(|e| &e.data),
                            Some(EntityData::Part { .. })
                        )
                    })
            {
                // Paths are ordered by root, then member sequence. A view of
                // hundreds of instances must not scan the ship for each one.
                let mut leaves = model.component_leaves(id).peekable();
                if leaves.peek().is_none() {
                    return Err(error(Some(id), "Placed component has no leaf Parts"));
                }
                for leaf in leaves {
                    bodies.push(DrawingBody {
                        identity: id,
                        material_part: leaf.component,
                        shape: DrawingShape::Borrowed(
                            model.leaf_solid(&leaf.path).ok_or_else(|| {
                                error(Some(id), "Placed leaf solid is unavailable")
                            })?,
                        ),
                    });
                }
                continue;
            }
            if !model.snapshot().occurrences.contains_key(&id)
                && !model.snapshot().bodies.contains_key(&id)
            {
                bodies.extend(Self::assembly_source(model, id, &local)?);
                continue;
            }
            bodies.push(Self::body(model, id)?);
        }
        Ok(bodies)
    }
}
impl ModelDrawingSource {
    /// An Instance inside an Assembly projects its world-placed leaves when
    /// exactly one placed path contains it; a definition-only Part of an
    /// Assembly projects its own definition in component coordinates (a
    /// detail view of the component).
    fn assembly_source<'a>(
        model: &'a Model,
        id: EntityId,
        local: &BTreeSet<EntityId>,
    ) -> Result<Vec<DrawingBody<'a>>, ModelError> {
        let snapshot = model.snapshot();
        let mut prefixes = BTreeSet::new();
        let mut leaves = vec![];
        for leaf in snapshot.leaf_occurrences.values() {
            if let Some(at) = leaf.path.members.iter().position(|m| *m == id) {
                // A nested member may already have been placed inside the
                // source file. Drop only the outer Include transforms.
                let path = &leaf.path;
                let local_leaf = if let Some(i) = path.members[..at]
                    .iter()
                    .rposition(|member| local.contains(member))
                {
                    model
                        .leaf_snapshot(&multicad_core::model::OccurrencePath {
                            root: path.members[i],
                            members: path.members[i + 1..].to_vec(),
                        })
                        .ok_or_else(|| error(Some(id), "Local drawing member is unavailable"))?
                } else {
                    leaf.as_ref()
                };
                prefixes.insert((path.root, path.members[..=at].to_vec()));
                leaves.push(local_leaf);
            }
        }
        match prefixes.len() {
            0 => {}
            1 => {
                return leaves
                    .into_iter()
                    .map(|leaf| {
                        Ok(DrawingBody {
                            identity: id,
                            material_part: leaf.component,
                            shape: DrawingShape::Borrowed(
                                model.leaf_solid(&leaf.path).ok_or_else(|| {
                                    error(Some(id), "Placed leaf solid is unavailable")
                                })?,
                            ),
                        })
                    })
                    .collect();
            }
            n => {
                return Err(error(
                    Some(id),
                    format!(
                        "The member appears in {n} placed copies; choose the placed copy instead"
                    ),
                ));
            }
        }
        let producer = snapshot
            .body_sources
            .get(&id)
            .ok_or_else(|| error(Some(id), "Drawing Part has no current native solid"))?;
        Ok(vec![DrawingBody {
            identity: id,
            material_part: id,
            shape: DrawingShape::Borrowed(
                model
                    .solid(*producer)
                    .ok_or_else(|| error(Some(id), "Drawing source solid is unavailable"))?,
            ),
        }])
    }
    fn body(model: &Model, id: EntityId) -> Result<DrawingBody<'_>, ModelError> {
        let (producer, part) =
            if let Some(occurrence) = model.snapshot().occurrences.get(&id) {
                (id, occurrence.component)
            } else {
                (
                    *model.snapshot().bodies.get(&id).ok_or_else(|| {
                        error(Some(id), "Drawing Part has no current native solid")
                    })?,
                    id,
                )
            };
        Ok(DrawingBody {
            identity: id,
            material_part: part,
            shape: DrawingShape::Borrowed(
                model
                    .solid(producer)
                    .ok_or_else(|| error(Some(producer), "Drawing source solid is unavailable"))?,
            ),
        })
    }
}
impl Model {
    pub fn drawing_view(
        &self,
        document: &Document,
        revision: u64,
        view: &DrawingView,
        providers: &DrawingProviders,
    ) -> Result<ViewEvaluation, ModelError> {
        if self.snapshot().scope != crate::EvaluationScope::Full {
            return Err(error(
                Some(view.id),
                "A source-only inspection model cannot generate drawings",
            ));
        }
        self.project_drawing_view(
            document,
            revision,
            view,
            providers,
            None,
            Default::default(),
        )
        .map(|(evaluation, _)| evaluation)
    }
    fn project_drawing_view(
        &self,
        document: &Document,
        revision: u64,
        view: &DrawingView,
        providers: &DrawingProviders,
        page: Option<&Page>,
        welds: weld_symbols::Projection<'_>,
    ) -> Result<(ViewEvaluation, Vec<Annotation>), ModelError> {
        let filter = page.and_then(|p| p.part_filter(view.id));
        // A guided view takes its frame, cut and sources from the current
        // guide and levels; a deleted guide or level is reported here.
        let guided;
        let view = if view.guide.is_some() {
            let parameters = multicad_core::parameters::evaluate(document)
                .map_err(|e| error(Some(view.id), e))?;
            guided = multicad_core::drawings::resolve_guided(document, &parameters, view)
                .map_err(|e| error(Some(view.id), e))?;
            &guided
        } else {
            view
        };
        view.validate().map_err(|e| error(Some(view.id), e))?;
        let stamp = self.snapshot().stamp;
        if stamp.document != document.id()
            || stamp.revision != revision
            || stamp.source_hash
                != multicad_core::project_file::ContentHash::document(document)
                    .map_err(|e| error(Some(view.id), e))?
        {
            return Err(error(
                Some(view.id),
                "Native model is stale for drawing generation",
            ));
        }
        // Surface bodies are drawn by their edges alone; the solid sources
        // resolve without them, and a view of surfaces alone has no solids.
        let surfaces: Vec<EntityId> = match &view.source {
            ViewSource::Model { entities } => entities
                .iter()
                .copied()
                .filter(|id| self.snapshot().surface_shapes.contains_key(id))
                .collect(),
            _ => vec![],
        };
        let solid_sources = (!surfaces.is_empty()).then(|| {
            let mut solids = view.clone();
            if let ViewSource::Model { entities } = &mut solids.source {
                entities.retain(|id| !surfaces.contains(id));
            }
            solids
        });
        let bodies = match &solid_sources {
            None => providers.resolve_shown(document, self, view, filter)?,
            Some(solids) if solids.source.entities().is_empty() => vec![],
            Some(solids) => providers.resolve_shown(document, self, solids, filter)?,
        };
        let mut planting = crate::plant_plans::plans(document, self, revision, view, &bodies)?;
        planting.extend(crate::equipment_plans::plans(
            document, self, revision, view, &bodies,
        )?);
        let handled = planting.keys().copied().collect();
        planting.extend(crate::symbol_plans::plans(
            document, self, revision, view, &bodies, &handled,
        )?);
        let bodies: Vec<_> = bodies
            .into_iter()
            .filter(|body| !planting.contains_key(&body.identity))
            .collect();
        // Exact components retain source-owned material identities through
        // native cuts. Split only for projection metadata, never union/mesh them.
        let mut expanded = Vec::new();
        let mut material_overrides = Vec::new();
        let mut layer_widths = Vec::new();
        let scale = view.scale.numerator as f64 / view.scale.denominator as f64;
        let has_layered_walls = document.entities().any(|entity| matches!(&entity.data,
            EntityData::Feature { definition, .. } if definition.type_id == multicad_core::model::WALL_TYPE
                && definition.schema_version == multicad_core::model::LAYERED_WALL_SCHEMA));
        let parameters = has_layered_walls
            .then(|| multicad_core::parameters::evaluate(document))
            .transpose()
            .map_err(|e| error(Some(view.id), e))?;
        for body in bodies {
            // Ordinary Parts keep the existing drawing path. Consult immutable
            // evaluated topology before asking the kernel for owned layer copies.
            let snapshot = self.snapshot();
            let producer = snapshot
                .occurrences
                .get(&body.identity)
                .map(|o| o.producer)
                .or_else(|| snapshot.body_sources.get(&body.material_part).copied());
            let layered = if !has_layered_walls {
                Some(false)
            } else if let Some(shape) = producer.and_then(|id| snapshot.shapes.get(&id)) {
                Some(
                    !multicad_core::model::wall_face_materials(document, &shape.topology)
                        .map_err(|e| error(Some(body.identity), e))?
                        .is_empty(),
                )
            } else {
                None
            };
            if layered == Some(false) {
                material_overrides.push(None);
                layer_widths.push(None);
                expanded.push(body);
                continue;
            }
            let topology = body
                .shape
                .solid()
                .topology_snapshot(body.identity, revision)
                .map_err(|e| error(Some(body.identity), e))?;
            let assignments = multicad_core::model::wall_face_materials(document, &topology)
                .map_err(|e| error(Some(body.identity), e))?;
            if assignments.is_empty() {
                if layered == Some(true) {
                    return Err(error(
                        Some(body.identity),
                        "Layered drawing source lost its exact material provenance",
                    ));
                }
                material_overrides.push(None);
                layer_widths.push(None);
                expanded.push(body);
                continue;
            }
            for component in body
                .shape
                .solid()
                .solid_components(self.policy)
                .map_err(|e| error(Some(body.identity), e))?
            {
                let topology = component
                    .topology_snapshot(body.identity, revision)
                    .map_err(|e| error(Some(body.identity), e))?;
                let assignments = multicad_core::model::wall_face_materials(document, &topology)
                    .map_err(|e| error(Some(body.identity), e))?;
                let materials: BTreeSet<_> = assignments.values().map(|a| a.material).collect();
                if materials.len() != 1 {
                    return Err(error(
                        Some(body.identity),
                        "Exact wall component needs one unambiguous source material",
                    ));
                }
                let width = assignments
                    .values()
                    .map(|a| {
                        a.thickness.value_in(
                            multicad_core::parameters::Unit::Millimeter,
                            parameters.as_ref(),
                        )
                    })
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|e| error(Some(body.identity), e))?
                    .into_iter()
                    .fold(f64::INFINITY, f64::min);
                layer_widths.push(Some(width * scale));
                material_overrides.push(materials.first().copied());
                expanded.push(DrawingBody {
                    identity: body.identity,
                    material_part: body.material_part,
                    shape: DrawingShape::Owned(component),
                });
            }
        }
        let bodies = expanded;
        let resolver = materials::Resolver::new(document).map_err(|e| error(Some(view.id), e))?;
        let mut properties: Vec<_> = bodies
            .iter()
            .zip(&material_overrides)
            .map(|(body, material)| {
                match material {
                    Some(material) => resolver.resolve_material(*material),
                    None => resolver.resolve(body.material_part),
                }
                .map_err(|e| error(Some(body.material_part), e))
            })
            .collect::<Result<_, _>>()?;
        // Walls in a downward view are drawn as an architectural plan cut.
        let mut wall_cuts = crate::walls::wall_cuts(document, view, &bodies)?;
        let columns = columns::configure(document, view, &bodies, &mut properties, &mut wall_cuts)?;
        let drawing_hatch = |h: &materials::HatchStyle| {
            (h.pattern != HatchPattern::None).then(|| DrawingHatch {
                angle_rad: h.angle_deg.to_radians(),
                spacing_mm: h.spacing_mm / scale,
                line_width_mm: h.line_width_mm / scale,
                pattern: h.pattern,
            })
        };
        let plan_wall = |i: usize| wall_cuts.iter().any(|c| c.index == i);
        let inputs: Vec<_> = bodies
            .iter()
            .zip(&properties)
            .enumerate()
            .map(|(i, (body, props))| DrawingSolid {
                solid: body.shape.solid(),
                // A layer narrower than 0.5 mm on paper keeps true boundaries
                // but omits hatching that would obscure them. Use a larger detail.
                hatch: if layer_widths[i].is_some_and(|width| width < 0.5) {
                    None
                } else {
                    match props.hatch.as_ref() {
                        Some(h) => drawing_hatch(h),
                        None => plan_wall(i).then(|| DrawingHatch {
                            angle_rad: crate::walls::WALL_HATCH_ANGLE_DEG.to_radians(),
                            spacing_mm: crate::walls::WALL_HATCH_SPACING_MM / scale,
                            line_width_mm: crate::walls::WALL_HATCH_LINE_MM / scale,
                            pattern: HatchPattern::Lines,
                        }),
                    }
                },
            })
            .collect();
        let chord_tolerance_mm = providers
            .measurement_tolerance(view, page, &bodies)
            .unwrap_or(view.paper_chord_tolerance_mm / scale);
        let options = DrawingProjection {
            frame: PlaneFrame {
                origin: view.frame.origin_mm,
                u: view.frame.u,
                v: view.frame.v,
            },
            section_offset_mm: match view.kind {
                ViewKind::Section { offset_mm, .. } => Some(offset_mm),
                _ => None,
            },
            section_only: matches!(
                view.kind,
                ViewKind::Section {
                    range: SectionRange::SectionOnly,
                    ..
                }
            ),
            section_depth_mm: match view.kind {
                ViewKind::Section {
                    range: SectionRange::Depth { depth_mm },
                    ..
                } => Some(depth_mm),
                _ => None,
            },
            section_u_mm: match view.kind {
                ViewKind::Section { window, .. } => window.u_mm,
                _ => None,
            },
            section_v_mm: match view.kind {
                ViewKind::Section { window, .. } => window.v_mm,
                _ => None,
            },
            detail: match view.kind {
                ViewKind::Detail {
                    radius_mm, window, ..
                } if window.is_none_or(|w| w.half_height_mm.is_none()) => {
                    Some((view.detail_center(), radius_mm))
                }
                _ => None,
            },
            hidden_lines: view.hidden_lines,
            tangent_edges: view.tangent_edges,
            chord_tolerance_mm,
            ..Default::default()
        };
        // The kernel validates its own approximation interval. A scale demanding
        // more precision than the native contract supports fails explicitly.
        let output = if inputs.is_empty() {
            Ok(vec![])
        } else if let ViewKind::Detail {
            window: Some(w), ..
        } = view.kind
            && (w.half_height_mm.is_some()
                || w.frame.u != view.frame.u
                || w.frame.v != view.frame.v)
        {
            multicad_kernel::project_detail_window(&inputs, options, view)
        } else if view.kind == ViewKind::Projection && !wall_cuts.is_empty() {
            crate::walls::project_plan(&inputs, options, view.frame.origin_mm[2], &wall_cuts)
        } else {
            multicad_kernel::project_drawing(&inputs, options)
        }
        .map_err(|e| error(Some(view.id), e))?;
        let surface_vectors =
            if !options.section_only && properties.iter().any(|p| p.drawing_surface.is_some()) {
                let styles: Vec<_> = properties
                    .iter()
                    .map(|p| p.drawing_surface.as_ref().and_then(drawing_hatch))
                    .collect();
                let mut cuts = vec![options.section_offset_mm; inputs.len()];
                if view.kind == ViewKind::Projection {
                    for wall in &wall_cuts {
                        cuts[wall.index] = Some(wall.cut_z - view.frame.origin_mm[2]);
                    }
                }
                multicad_kernel::project_surface_hatches(
                    &inputs, options, view, &output, &styles, &cuts,
                )
                .map_err(|e| error(Some(view.id), e))?
            } else {
                vec![]
            };
        let mut vectors: Vec<_> = surface_vectors
            .into_iter()
            .map(|v| (v, true))
            .chain(output.into_iter().map(|v| (v, false)))
            .map(|(v, surface)| {
                let body = &bodies[v.source_index];
                let props = &properties[v.source_index];
                let design = if surface {
                    props.drawing_surface.as_ref()
                } else {
                    props.hatch.as_ref()
                };
                DrawingVector {
                    color_rgb: (v.role == VectorRole::Hatch)
                        .then(|| design?.color_rgb)
                        .flatten(),
                    source: body.identity,
                    material_part: body.material_part,
                    role: v.role,
                    line_width_mm: if v.role == VectorRole::Hatch {
                        design
                            .map(|h| h.line_width_mm)
                            .unwrap_or(if plan_wall(v.source_index) {
                                crate::walls::WALL_HATCH_LINE_MM
                            } else {
                                0.18
                            })
                    } else if v.role == VectorRole::Section {
                        layer_widths[v.source_index]
                            .map_or(0.5, |width| (width / 3.).clamp(0.05, 0.18))
                    } else if plan_wall(v.source_index) {
                        crate::walls::PLAN_PROJECTED_MM
                    } else {
                        0.25
                    },
                    curve: v.curve,
                    preview_mm: v.preview_mm,
                }
            })
            .collect();
        columns::clip(document, &bodies, &columns, &wall_cuts, &mut vectors);
        crate::walls::plan_vectors(document, view, &bodies, &mut vectors)?;
        let identities = bodies
            .iter()
            .map(|body| body.identity)
            .chain(
                planting
                    .iter()
                    .filter(|(_, plan)| !plan.vectors.is_empty())
                    .map(|(id, _)| *id),
            )
            .collect();
        crate::levels::plan_vectors(document, self, view, &identities, &mut vectors)?;
        vectors.extend(surface_edges::vectors(
            self,
            view,
            &surfaces,
            chord_tolerance_mm,
        )?);
        let mut labels = vec![];
        crate::levels::ramp_vectors(document, view, &identities, &mut vectors, &mut labels)?;
        for plan in planting.into_values() {
            vectors.extend(plan.vectors);
            labels.extend(plan.labels);
        }
        ground::append(document, view, page, &mut vectors)?;
        if vectors.is_empty() {
            return Err(error(
                Some(view.id),
                "View has no projected edges in its section/detail region",
            ));
        }
        let mut warnings: Vec<_> = properties
            .iter()
            .flat_map(|p| p.diagnostics.iter().map(|d| d.message.clone()))
            .collect();
        pcb::warnings(document, &vectors, &mut warnings)?;
        if layer_widths.iter().flatten().any(|width| *width < 0.5) {
            warnings.push("Wall layers under 0.5 mm on paper retain true boundaries with fine lines and no hatch; use a larger-scale construction detail to inspect their material.".into());
        }
        Ok((
            ViewEvaluation::Ready {
                vectors,
                labels,
                warnings,
            },
            weld_symbols::project(self, view, &bodies, welds)?,
        ))
    }
    pub fn drawings(
        &self,
        document: &Document,
        revision: u64,
        providers: &DrawingProviders,
    ) -> Result<DrawingEvaluation, ModelError> {
        self.drawings_with_budget(document, revision, providers, DrawingBudget::default())
    }
    pub fn drawings_with_budget(
        &self,
        document: &Document,
        revision: u64,
        providers: &DrawingProviders,
        budget: DrawingBudget,
    ) -> Result<DrawingEvaluation, ModelError> {
        self.drawings_selected(document, revision, providers, budget, None, false)
    }
    /// Evaluate only the requested sheets. Other books never consume the
    /// selection's vector, point and view budgets.
    pub fn drawing_pages(
        &self,
        document: &Document,
        revision: u64,
        providers: &DrawingProviders,
        pages: &BTreeSet<EntityId>,
    ) -> Result<DrawingEvaluation, ModelError> {
        self.drawings_selected(
            document,
            revision,
            providers,
            DrawingBudget::default(),
            Some(pages),
            false,
        )
    }
    /// Publish only the page currently being inspected. Other pages do not
    /// delay its dimensions or consume its preview budget.
    pub fn drawing_page(
        &self,
        document: &Document,
        revision: u64,
        providers: &DrawingProviders,
        page: EntityId,
    ) -> Result<DrawingEvaluation, ModelError> {
        self.drawing_pages(document, revision, providers, &BTreeSet::from([page]))
    }
    /// Preview one page using exact native solids. A scoped model must cover
    /// the page's complete eligible source selection.
    pub fn drawing_page_preview(
        &self,
        document: &Document,
        revision: u64,
        providers: &DrawingProviders,
        page: EntityId,
    ) -> Result<DrawingEvaluation, ModelError> {
        self.drawings_selected(
            document,
            revision,
            providers,
            DrawingBudget::default(),
            Some(&BTreeSet::from([page])),
            true,
        )
    }
    fn drawings_selected(
        &self,
        document: &Document,
        revision: u64,
        providers: &DrawingProviders,
        budget: DrawingBudget,
        selected_pages: Option<&BTreeSet<EntityId>>,
        preview: bool,
    ) -> Result<DrawingEvaluation, ModelError> {
        let permitted = match &self.snapshot().scope {
            crate::EvaluationScope::Full => true,
            crate::EvaluationScope::Submodel(_) => false,
            crate::EvaluationScope::Sources(roots) if preview => {
                selected_pages
                    .and_then(|pages| drawing_preview_sources(document, *pages.first()?))
                    .as_ref()
                    == Some(roots)
            }
            crate::EvaluationScope::Sources(roots) => selected_pages.is_some_and(|pages| {
                self.publication_pages.as_ref() == Some(pages)
                    && publication_roots(document, pages).as_ref() == Some(roots)
            }),
        };
        if !permitted {
            return Err(error(
                None,
                "A source-only inspection model cannot generate drawings",
            ));
        }
        let maximum = DrawingBudget::default();
        if budget.views == 0
            || budget.views > maximum.views
            || budget.vectors == 0
            || budget.vectors > maximum.vectors
            || budget.preview_points == 0
            || budget.preview_points > maximum.preview_points
        {
            return Err(error(None, "Invalid drawing publication budget"));
        }
        if let Some(selected) = selected_pages {
            if selected.is_empty() {
                return Err(error(None, "Select a drawing page"));
            }
            let mut missing = selected.clone();
            for id in books(document) {
                for page in read(document, id).map_err(|e| error(Some(id), e))?.pages {
                    missing.remove(&page.id);
                }
            }
            if let Some(id) = missing.first() {
                return Err(error(Some(*id), "The selected drawing page is missing"));
            }
        }
        let mut views = BTreeMap::new();
        let mut dimension_points = BTreeMap::new();
        let mut remaining_dimension_points = MODEL_DIMENSION_POINT_BUDGET;
        let mut dimension_edges = BTreeMap::new();
        let mut edge_budget = dimension_edges::Budget::default();
        let holes = holes::Catalog::new(document);
        let mut model_weld_symbols = BTreeMap::new();
        let mut schedule = None;
        let mut schedule_pose = None;
        let mut poses = poses::PoseCache::default();
        let mut annotations = BTreeMap::new();
        let (mut vectors_used, mut points_used) = (0usize, 0usize);
        let mut exhausted = false;
        for id in books(document) {
            let book = read(document, id).map_err(|e| error(Some(id), e))?;
            for (page, view) in book
                .pages
                .iter()
                .filter(|p| selected_pages.is_none_or(|ids| ids.contains(&p.id)))
                .flat_map(|p| p.views.iter().map(move |v| (p, v)))
            {
                let pose = page.view_poses.get(&view.id).copied();
                let (document, model) = if let Some(id) = pose
                    && !exhausted
                    && views.len() < budget.views
                {
                    match poses.resolve(self, document, revision, id) {
                        Ok(pair) => pair,
                        Err(e) => {
                            views.insert(
                                view.id,
                                ViewEvaluation::Unresolved {
                                    message: e.to_string(),
                                },
                            );
                            continue;
                        }
                    }
                } else {
                    (document, self)
                };
                let (mut evaluation, symbols) = if exhausted || views.len() >= budget.views {
                    (
                        ViewEvaluation::Unresolved {
                            message: "Drawing publication budget exceeded; reduce the number or complexity of views".into(),
                        },
                        vec![],
                    )
                } else {
                    let filter = page.part_filter(view.id);
                    let welds = if page.weld_symbol_views.contains(&view.id)
                        && matches!(view.source, ViewSource::Model { .. })
                    {
                        if schedule.is_none() || schedule_pose != pose {
                            schedule = Some(model.weld_schedule(document)?);
                            schedule_pose = pose;
                        }
                        schedule.as_deref().unwrap_or_default()
                    } else {
                        &[]
                    };
                    let welds = weld_symbols::Projection {
                        records: welds,
                        max_symbols: ((budget.vectors - vectors_used) / MODEL_WELD_VECTOR_UNITS)
                            .min((budget.preview_points - points_used) / MODEL_WELD_POINT_UNITS),
                    };
                    model
                        .project_drawing_view(
                            document,
                            revision,
                            view,
                            providers,
                            Some(page),
                            welds,
                        )
                        .and_then(|(mut evaluation, symbols)| {
                            // Display-only grain draws first, beneath outlines.
                            if page.settings.panel_grain
                                && let ViewEvaluation::Ready { vectors, .. } = &mut evaluation
                            {
                                let mut grain =
                                    model.grain_vectors(document, view, providers, filter)?;
                                grain.append(vectors);
                                *vectors = grain;
                            }
                            Ok((evaluation, symbols))
                        })
                        .unwrap_or_else(|e| {
                            (
                                ViewEvaluation::Unresolved {
                                    message: e.to_string(),
                                },
                                vec![],
                            )
                        })
                };
                if let ViewEvaluation::Ready { vectors, .. } = &evaluation {
                    // Bound the publication of generated callouts as well as native
                    // edges. A weld has at most 16 lines/arrows/arcs and two labels.
                    let lines = vectors
                        .len()
                        .saturating_add(symbols.len().saturating_mul(MODEL_WELD_VECTOR_UNITS));
                    let points = vectors
                        .iter()
                        .map(|vector| vector.preview_mm.len())
                        .sum::<usize>()
                        .saturating_add(symbols.len().saturating_mul(MODEL_WELD_POINT_UNITS));
                    if lines > budget.vectors - vectors_used
                        || points > budget.preview_points - points_used
                    {
                        exhausted = true;
                        evaluation=ViewEvaluation::Unresolved{message:"Drawing vector/point publication budget exceeded; simplify the page".into()};
                    } else {
                        vectors_used += lines;
                        points_used += points;
                        if preview && remaining_dimension_points > 0 {
                            let targets = dimension_points::visible(
                                model.snapshot(),
                                document,
                                view,
                                vectors,
                                remaining_dimension_points,
                            );
                            if !targets.is_empty() {
                                remaining_dimension_points -= targets.len();
                                dimension_points.insert(view.id, targets);
                            }
                        }
                        if preview && edge_budget.available() {
                            let mut targets = dimension_edges::visible(
                                model.snapshot(),
                                document,
                                view,
                                vectors,
                                &mut edge_budget,
                            );
                            if !targets.is_empty() {
                                for target in &mut targets {
                                    target.hole =
                                        holes.lookup(model, &target.reference, target.geometry);
                                }
                                dimension_edges.insert(view.id, targets);
                            }
                        }
                        if !symbols.is_empty() {
                            model_weld_symbols.insert(view.id, symbols);
                        }
                        if pose.is_some() {
                            for a in &page.annotations {
                                if matches!(a.kind, AnnotationKind::Dimension { view: target, .. } if target == view.id)
                                {
                                    annotations.insert(
                                        a.id,
                                        model.evaluate_dimension(page, a, preview, Some(&holes)),
                                    );
                                }
                            }
                        }
                    }
                }
                views.insert(view.id, evaluation);
            }
        }
        for id in books(document) {
            let book = read(document, id).map_err(|e| error(Some(id), e))?;
            for page in book
                .pages
                .iter()
                .filter(|p| selected_pages.is_none_or(|ids| ids.contains(&p.id)))
            {
                for annotation in &page.annotations {
                    if let AnnotationKind::Dimension { view, .. } = annotation.kind {
                        annotations.entry(annotation.id).or_insert_with(|| {
                            if page.view_poses.contains_key(&view) {
                                AnnotationEvaluation::Detached {
                                    message:
                                        "Resolve the drawing view’s saved pose before measuring it"
                                            .into(),
                                }
                            } else {
                                self.evaluate_dimension(page, annotation, preview, Some(&holes))
                            }
                        });
                    }
                }
            }
        }
        Ok(DrawingEvaluation {
            stamp: DrawingStamp {
                document: document.id(),
                revision,
                source_hash: multicad_core::project_file::ContentHash::document(document)
                    .map_err(|e| error(None, e))?,
            },
            views,
            dimension_points,
            dimension_edges,
            annotations,
            model_weld_symbols,
        })
    }
    /// Evaluate a model dimension from its current persistent references.
    /// Unresolvable references detach it; the previous value is never kept.
    pub fn dimension(&self, page: &Page, annotation: &Annotation) -> AnnotationEvaluation {
        if let AnnotationKind::Dimension { view, .. } = annotation.kind
            && page.view_poses.contains_key(&view)
        {
            return AnnotationEvaluation::Detached {
                message: "Evaluate this saved pose with its drawing page".into(),
            };
        }
        self.evaluate_dimension(page, annotation, false, None)
    }
    fn evaluate_dimension(
        &self,
        page: &Page,
        annotation: &Annotation,
        preview: bool,
        holes: Option<&holes::Catalog>,
    ) -> AnnotationEvaluation {
        use multicad_core::{
            inspection::{GeometryReference, MeasurementQuery, ScalarMetric, analytic_metrics},
            references::AnalyticGeometry::{CircularArc, Line, Point},
        };
        let AnnotationKind::Dimension {
            view,
            measure,
            offset_mm,
            precision,
            reference,
        } = &annotation.kind
        else {
            return AnnotationEvaluation::Detached {
                message: "Not a model dimension".into(),
            };
        };
        let detached = |message: String| AnnotationEvaluation::Detached { message };
        let Some(view) = page.views.iter().find(|v| v.id == *view) else {
            return detached("The dimension's view is no longer on this page".into());
        };
        let resolve = |r: &GeometryReference| {
            crate::inspection::resolved(self, r)
                .map(|(_, _, geometry)| geometry)
                .map_err(|f| f.message)
        };
        let point = |point: &DimensionPoint| -> Result<[f64; 3], String> {
            match (point, resolve(point.reference())?) {
                (DimensionPoint::Vertex { .. }, Some(Point { position_mm })) => Ok(position_mm),
                (DimensionPoint::Center { .. }, Some(CircularArc { frame, .. })) => {
                    Ok(frame.origin_mm)
                }
                (DimensionPoint::Vertex { .. }, _) => Err("The reference is not a point".into()),
                (DimensionPoint::Center { .. }, _) => {
                    Err("The reference is not a circular edge".into())
                }
            }
        };
        let visible_span = |a, b| {
            let [a, b] = [a, b].map(|point| view_coordinates(view, point));
            (a[0] - b[0]).portable_hypot(a[1] - b[1]) > 1e-8
        };
        let linear = |a, b, direction| {
            if direction == LinearDirection::TrueLength && !visible_span(a, b) {
                return Err("The model points coincide in this view".into());
            }
            Ok(linear_dimension(
                view, a, b, direction, *offset_mm, *precision, *reference,
            ))
        };
        let evaluated = (|| -> Result<AnnotationGraphic, String> {
            match measure.as_ref() {
                DimensionMeasure::Linear { a, b, direction } => {
                    let query = MeasurementQuery {
                        a: a.clone(),
                        b: b.clone(),
                    };
                    let values = crate::inspection::measure_geometry(self, &query, preview)
                        .result
                        .map_err(|failure| failure.message)?;
                    let witness = values.witnesses[0];
                    linear(witness.a_mm, witness.b_mm, *direction)
                }
                DimensionMeasure::PointDistance { a, b } => {
                    linear(point(a)?, point(b)?, LinearDirection::TrueLength)
                }
                DimensionMeasure::Perpendicular {
                    point: witness,
                    line,
                } => {
                    let Some(Line { a_mm, b_mm }) = resolve(line)? else {
                        return Err("Perpendicular dimensions need a straight edge".into());
                    };
                    let witness = point(witness)?;
                    let foot = perpendicular_foot(witness, a_mm, b_mm)
                        .ok_or("The perpendicular line is degenerate")?;
                    linear(witness, foot, LinearDirection::TrueLength)
                }
                DimensionMeasure::ThreePointAngle { a, vertex, b } => three_point_angle_dimension(
                    view,
                    point(a)?,
                    point(vertex)?,
                    point(b)?,
                    *offset_mm,
                    *precision,
                    *reference,
                )
                .ok_or_else(|| "The three points do not form a visible angle".into()),
                DimensionMeasure::HoleCallout {
                    edge,
                    feature,
                    parameter_rad,
                } => {
                    let Some(
                        geometry @ CircularArc {
                            frame,
                            radius_mm,
                            start_rad,
                            sweep_rad,
                        },
                    ) = resolve(edge)?
                    else {
                        return Err("Select the circular rim of the hole again".into());
                    };
                    let catalog = holes.ok_or("Evaluate this hole with its drawing page")?;
                    if !catalog.included(self, page, view, edge.source) {
                        return Err(
                            "Show the hole's part in this projection or reattach the callout"
                                .into(),
                        );
                    }
                    let details = catalog
                        .lookup(self, edge, geometry)
                        .filter(|d| d.feature == *feature)
                        .ok_or("Hole or thread detached. Select the source rim again.")?;
                    let rim = circular_rim(frame, radius_mm, start_rad, sweep_rad, *parameter_rad);
                    if !visible_span(frame.origin_mm, rim) {
                        return Err("The hole callout has no visible ray in this view".into());
                    }
                    Ok(details.graphic(view, frame.origin_mm, rim, *offset_mm, *reference))
                }
                DimensionMeasure::Radius { edge }
                | DimensionMeasure::Diameter { edge }
                | DimensionMeasure::RadialAt { edge, .. } => {
                    let Some(CircularArc {
                        frame,
                        radius_mm,
                        start_rad,
                        sweep_rad,
                    }) = resolve(edge)?
                    else {
                        return Err("The reference is not a circular edge".into());
                    };
                    let (parameter, diameter) = if let DimensionMeasure::RadialAt {
                        parameter_rad,
                        diameter,
                        ..
                    } = measure.as_ref()
                    {
                        (*parameter_rad, *diameter)
                    } else {
                        let parameter = if sweep_rad.abs() >= std::f64::consts::TAU - 1e-9 {
                            std::f64::consts::FRAC_PI_4
                        } else {
                            start_rad + sweep_rad / 2.
                        };
                        (
                            parameter,
                            matches!(measure.as_ref(), DimensionMeasure::Diameter { .. }),
                        )
                    };
                    let rim = circular_rim(frame, radius_mm, start_rad, sweep_rad, parameter);
                    if matches!(measure.as_ref(), DimensionMeasure::RadialAt { .. })
                        && !visible_span(frame.origin_mm, rim)
                    {
                        return Err("The circular callout has no visible ray in this view".into());
                    }
                    Ok(radial_dimension(
                        view,
                        frame.origin_mm,
                        rim,
                        radius_mm,
                        diameter,
                        *offset_mm,
                        *precision,
                        *reference,
                    ))
                }
                DimensionMeasure::Angle { a, b } => {
                    let (a, b) = (resolve(a)?, resolve(b)?);
                    let (Some(Line { a_mm: a0, b_mm: a1 }), Some(Line { a_mm: b0, b_mm: b1 })) =
                        (a, b)
                    else {
                        return Err("Angle dimensions need two straight edges".into());
                    };
                    let (ScalarMetric::Radians { value }, _) = analytic_metrics(a, b)? else {
                        return Err("The straight edges do not form an angle".into());
                    };
                    Ok(angle_dimension(
                        view,
                        (a0, a1),
                        (b0, b1),
                        value.to_degrees(),
                        *offset_mm,
                        *precision,
                        *reference,
                    ))
                }
            }
        })();
        match evaluated {
            Ok(graphic) => AnnotationEvaluation::Ready { graphic },
            Err(message) => detached(message),
        }
    }
}
