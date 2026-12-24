//! Native slabs, pedestals and stairs, service envelopes around placed
//! equipment with model clearance checks, and their plan graphics.
use crate::{GeometryBackend, Model, ModelError, error};
use multicad_core::{
    document::{Document, EntityData, EntityId},
    drawings::{DrawingVector, VectorCurve, VectorRole, ViewKind},
    model::{self, RigidPose},
    parameters::EvaluatedParameters,
    references::Origin,
};
use multicad_kernel::{
    BooleanOperation, Bounds, CurvedEdge2d, CurvedProfile, GeometryPolicy, PlaneFrame,
    RigidTransform, Solid,
};
use multicad_precision::PortableMath as _;

mod paving;
pub(crate) use paving::build_paving;
pub(crate) use paving::ramp_vectors;
mod ceiling;
pub(crate) use ceiling::build_ceiling;
mod pedestal;
mod stairwell;
pub(crate) mod vertical;

/// Keep each operation below the kernel's 128-input limit while preserving
/// the provenance of each piece in the final compound.
fn compound(
    mut solids: Vec<Solid>,
    id: EntityId,
    policy: GeometryPolicy,
    interrupt: Option<&dyn Fn() -> bool>,
) -> Result<Solid, ModelError> {
    let batch = |members: &[Solid]| {
        Solid::compound_named_interruptible(
            &members.iter().collect::<Vec<_>>(),
            id,
            policy,
            interrupt,
        )
        .map_err(|e| error(Some(id), e))
    };
    if solids.len() > 128 {
        solids = solids.chunks(128).map(batch).collect::<Result<_, _>>()?;
    }
    if solids.len() == 1 {
        Ok(solids.remove(0))
    } else {
        batch(&solids)
    }
}

fn closed(points: &[[f64; 2]]) -> Vec<CurvedEdge2d> {
    let n = points.len();
    (0..n)
        .map(|i| CurvedEdge2d::Line {
            a: points[i],
            b: points[(i + 1) % n],
        })
        .collect()
}
fn named(id: EntityId, prefix: &str, n: usize) -> Vec<Origin> {
    (0..n)
        .map(|i| Origin {
            source: id,
            role: format!("{prefix}.{i}"),
        })
        .collect()
}

pub(crate) fn build_slab(
    document: &Document,
    parameters: &EvaluatedParameters,
    id: EntityId,
    linked_outline: Option<&model::ResolvedWallRoute>,
    policy: GeometryPolicy,
    backend: GeometryBackend,
    interrupt: Option<&dyn Fn() -> bool>,
) -> Result<Solid, ModelError> {
    let geometry = slab_geometry(document, parameters, id, linked_outline, policy, interrupt)?;
    let height = geometry.slab.top_mm - geometry.slab.bottom_mm;
    let solid = slab_stock(
        &geometry.profile,
        &geometry.roles,
        height,
        id,
        policy,
        backend,
        interrupt,
    )?;
    pedestal::apply_clearances(solid, &geometry, id, policy, backend, interrupt)
}

pub(crate) fn resolved_slab_profile(
    document: &Document,
    parameters: &EvaluatedParameters,
    id: EntityId,
    policy: GeometryPolicy,
    interrupt: Option<&dyn Fn() -> bool>,
) -> Result<(model::ResolvedSlab, CurvedProfile, Vec<Origin>), ModelError> {
    let geometry = slab_geometry(document, parameters, id, None, policy, interrupt)?;
    if !geometry.pending_clearances.is_empty() {
        return Err(error(
            Some(id),
            "The pedestal has a partial-depth stair clearance and cannot be rebuilt from a single profile",
        ));
    }
    Ok((geometry.slab, geometry.profile, geometry.roles))
}

fn slab_stock(
    profile: &CurvedProfile,
    roles: &[Origin],
    height: f64,
    id: EntityId,
    policy: GeometryPolicy,
    backend: GeometryBackend,
    interrupt: Option<&dyn Fn() -> bool>,
) -> Result<Solid, ModelError> {
    let fail = |cause| error(Some(id), cause);
    if backend == GeometryBackend::OpenCascade {
        return Solid::extrude_curved_profile_vector_named(
            profile,
            [0., 0., height],
            id,
            roles,
            policy,
        )
        .map_err(fail);
    }
    let edges = || profile.outer.iter().chain(profile.holes.iter().flatten());
    if edges().any(|edge| matches!(edge, CurvedEdge2d::BSpline(_))) {
        return Solid::rust_extrude_spline_profile_with_interrupt(
            profile, height, id, roles, policy, interrupt,
        )
        .map_err(fail);
    }
    if edges().all(|edge| matches!(edge, CurvedEdge2d::Line { .. }))
        && edges()
            .any(|edge| matches!(edge, CurvedEdge2d::Line { a, b } if a[0] != b[0] && a[1] != b[1]))
    {
        // A rotated outline has derived floating-point coordinates.
        // Preserve its straight edges without rationalizing the intersections.
        return Solid::rust_extrude_linear_named(profile, [0., 0., height], 0., id, roles, policy)
            .map_err(fail);
    }
    crate::rust_backend::stock_profile(id, profile, roles, height, policy)
}

struct SlabGeometry {
    slab: model::ResolvedSlab,
    profile: CurvedProfile,
    roles: Vec<Origin>,
    pending_clearances: Vec<stairwell::Footprint>,
}

fn slab_geometry(
    document: &Document,
    parameters: &EvaluatedParameters,
    id: EntityId,
    linked_outline: Option<&model::ResolvedWallRoute>,
    policy: GeometryPolicy,
    interrupt: Option<&dyn Fn() -> bool>,
) -> Result<SlabGeometry, ModelError> {
    let e = |e: multicad_core::document::DocumentError| error(Some(id), e);
    let source = model::read_slab(document, id).map_err(e)?;
    let slab = model::resolve_slab(document, parameters, &source).map_err(e)?;
    if slab.outline.is_empty() && linked_outline.is_none() {
        return Err(error(
            Some(id),
            "Evaluate the linked pedestal sketch before rebuilding its outline",
        ));
    }
    let (mut profile, mut roles) = match linked_outline {
        Some(outline) => pedestal::linked_profile(&slab, outline, id)?,
        None => slab_profile(&slab, id),
    };
    let floor = source.kind == model::SlabKind::Slab;
    let stairs = if floor {
        model::stairwells_for_level(document, source.level).map_err(e)?
    } else {
        model::stairs_for_pedestal(document, id).map_err(e)?
    };
    let mut footprints = stairwell::footprints(document, parameters, id, stairs)?;
    if floor {
        // Resolve hatches in world XY every evaluation, including a moved
        // shaft, newly served level or a floor drawn after the shaft.
        let hatches =
            multicad_core::equipment::floor_hatch_openings(document, parameters, source.level)
                .map_err(e)?;
        footprints.extend(
            hatches
                .into_iter()
                .map(|(shaft, corners)| stairwell::Footprint {
                    id: shaft,
                    role: "floor_hatch".into(),
                    corners,
                    base_mm: slab.bottom_mm,
                }),
        );
    }
    let mut pending_clearances = Vec::new();
    if !footprints.is_empty() {
        let (through, partial): (Vec<_>, Vec<_>) = footprints.into_iter().partition(|footprint| {
            floor || footprint.base_mm <= slab.bottom_mm + policy.linear_tolerance_mm
        });
        if profile
            .outer
            .iter()
            .all(|edge| matches!(edge, CurvedEdge2d::Line { .. }))
        {
            if let Some(changed) = stairwell::cut_profile(
                &profile,
                &roles,
                through.into_iter(),
                id,
                policy,
                interrupt,
            )? {
                (profile, roles) = changed;
            }
        } else {
            pending_clearances.extend(through);
        }
        pending_clearances.extend(partial);
    }
    Ok(SlabGeometry {
        slab,
        profile,
        roles,
        pending_clearances,
    })
}

fn slab_profile(slab: &model::ResolvedSlab, id: EntityId) -> (CurvedProfile, Vec<Origin>) {
    let profile = CurvedProfile {
        frame: PlaneFrame {
            origin: [0., 0., slab.bottom_mm],
            u: [1., 0., 0.],
            v: [0., 1., 0.],
        },
        outer: closed(&slab.outline),
        holes: slab.holes.iter().map(|h| closed(&h.corners)).collect(),
    };
    // Hole sides carry the cutout identity so shafts are traceable per slab.
    let mut roles = named(id, "slab.edge", slab.outline.len());
    for hole in &slab.holes {
        roles.extend(named(id, &format!("cutout.{}.side", hole.id), 4));
    }
    (profile, roles)
}

pub(crate) fn sweep_flight(
    piece: &model::StairPiece,
    section: &[[f64; 2]],
    id: EntityId,
    policy: GeometryPolicy,
    backend: GeometryBackend,
) -> Result<Solid, ModelError> {
    let profile = CurvedProfile {
        frame: PlaneFrame {
            origin: [piece.origin[0], piece.origin[1], piece.base_z_mm],
            u: [piece.along[0], piece.along[1], 0.],
            v: [0., 0., 1.],
        },
        outer: closed(section),
        holes: vec![],
    };
    let left = [
        -piece.along[1] * piece.width_mm,
        piece.along[0] * piece.width_mm,
        0.,
    ];
    let roles = named(id, &format!("{}.edge", piece.role), section.len());
    match backend {
        GeometryBackend::OpenCascade => {
            Solid::extrude_curved_profile_vector_named(&profile, left, id, &roles, policy)
        }
        GeometryBackend::Rust => {
            Solid::rust_extrude_linear_named(&profile, left, 0., id, &roles, policy)
        }
    }
    .map_err(|e| error(Some(id), e))
}

pub(crate) fn build_stair(
    document: &Document,
    parameters: &EvaluatedParameters,
    id: EntityId,
    policy: GeometryPolicy,
    backend: GeometryBackend,
) -> Result<Solid, ModelError> {
    let e = |e: multicad_core::document::DocumentError| error(Some(id), e);
    let stair = model::resolve_stair(
        document,
        parameters,
        &model::read_stair(document, id).map_err(e)?,
    )
    .map_err(e)?;
    let pieces = stair
        .pieces
        .iter()
        .map(|piece| sweep_flight(piece, &piece.profile, id, policy, backend));
    let solid = if backend == GeometryBackend::Rust && stair.pieces.len() > 1 {
        let solids = pieces.collect::<Result<Vec<_>, _>>()?;
        let operands = solids.iter().collect::<Vec<_>>();
        Solid::union_planar_pieces(&operands, id, policy)
            .ok_or_else(|| error(Some(id), "Stair flights have unsupported planar geometry"))?
            .map_err(|e| error(Some(id), e))?
    } else {
        let mut pieces = pieces;
        let first = pieces
            .next()
            .ok_or_else(|| error(Some(id), "Stair has no flights"))??;
        pieces.try_fold(first, |stock, piece| {
            stock
                .boolean(&piece?, BooleanOperation::Union, policy)
                .map_err(|e| error(Some(id), e))?
                .ok_or_else(|| error(Some(id), "Stair pieces produced no material"))
        })?
    };
    if solid.solid_count().map_err(|e| error(Some(id), e))? != 1 {
        return Err(error(
            Some(id),
            "Stair flights and landing do not connect into one solid",
        ));
    }
    Ok(solid)
}

/// A service envelope: its box corners in world millimeters (bottom four
/// then top four) and the final solids it intersects.
#[derive(Clone, Debug, PartialEq)]
pub struct EnvelopeEvaluation {
    pub envelope: EntityId,
    pub target: EntityId,
    pub corners: [[f64; 3]; 8],
    pub volume_mm3: f64,
    /// Final Parts or Instances inside the envelope, with overlap volume.
    pub conflicts: Vec<(EntityId, f64)>,
}
fn transform(pose: RigidPose) -> RigidTransform {
    RigidTransform {
        rotation: pose.rotation,
        translation_mm: pose.translation_mm,
    }
}

struct EnvelopeBox {
    source: model::EnvelopeDefinition,
    pose: RigidPose,
    bounds: Bounds,
    rust: bool,
}

impl EnvelopeBox {
    fn corners(&self) -> [[f64; 3]; 8] {
        let Bounds { min, max } = self.bounds;
        std::array::from_fn(|i| {
            self.pose.point([
                if matches!(i % 4, 1 | 2) {
                    max[0]
                } else {
                    min[0]
                },
                if matches!(i % 4, 2 | 3) {
                    max[1]
                } else {
                    min[1]
                },
                if i < 4 { min[2] } else { max[2] },
            ])
        })
    }

    fn solid(&self, id: EntityId, policy: GeometryPolicy) -> Result<Solid, ModelError> {
        let Bounds { min, max } = self.bounds;
        let height = max[2] - min[2];
        let profile = CurvedProfile {
            frame: PlaneFrame {
                origin: [0., 0., min[2]],
                ..Default::default()
            },
            outer: closed(&[
                [min[0], min[1]],
                [max[0], min[1]],
                [max[0], max[1]],
                [min[0], max[1]],
            ]),
            holes: vec![],
        };
        let result = if self.rust {
            Solid::rust_extrude_linear_named(
                &profile,
                [0., 0., height],
                0.,
                id,
                &named(id, "envelope.edge", 4),
                policy,
            )
        } else {
            Solid::extrude_curved_profile(&profile, height, policy)
                .and_then(|solid| solid.transformed(transform(self.pose)))
        };
        result.map_err(|cause| error(Some(id), cause))
    }
}

impl Model {
    fn target_pose_and_solid(&self, target: EntityId) -> Option<(RigidPose, &Solid)> {
        if let Some(o) = self.snapshot().occurrences.get(&target) {
            return Some((o.pose, self.solid(target)?));
        }
        let producer = *self.snapshot().bodies.get(&target)?;
        Some((RigidPose::default(), self.solid(producer)?))
    }
    /// Expand the target's own local bounds by its declared clearances.
    fn envelope_box(
        &self,
        document: &Document,
        parameters: &EvaluatedParameters,
        id: EntityId,
    ) -> Result<EnvelopeBox, ModelError> {
        let mm = |d: &multicad_core::constraint_sketch::Dimension| {
            d.value_in(
                multicad_core::parameters::Unit::Millimeter,
                Some(parameters),
            )
            .map_err(|e| error(Some(id), e))
        };
        let env = model::read_envelope(document, id).map_err(|e| error(Some(id), e))?;
        let (pose, solid) = self
            .target_pose_and_solid(env.target)
            .ok_or_else(|| error(Some(id), "The envelope's target has no current solid"))?;
        let inverse = pose.inverse().map_err(|e| error(Some(id), e))?;
        let local = solid
            .transformed(transform(inverse))
            .map_err(|e| error(Some(id), e))?;
        let b = local.bounds().map_err(|e| error(Some(id), e))?;
        let min = [
            b.min[0] - mm(&env.left)?,
            b.min[1] - mm(&env.front)?,
            b.min[2],
        ];
        let max = [
            b.max[0] + mm(&env.right)?,
            b.max[1] + mm(&env.back)?,
            b.max[2] + mm(&env.top)?,
        ];
        if (0..3).any(|i| max[i] - min[i] <= 1e-3) {
            return Err(error(Some(id), "Service envelope has no volume"));
        }
        Ok(EnvelopeBox {
            source: env,
            pose,
            bounds: Bounds { min, max },
            rust: solid.uses_rust_geometry(),
        })
    }
    /// Viewport outlines of every drawing guide, sized to the final model.
    pub(crate) fn guide_outlines(
        &self,
        document: &Document,
        parameters: &EvaluatedParameters,
    ) -> std::collections::BTreeMap<EntityId, Vec<[[f64; 3]; 4]>> {
        let mut guides = multicad_core::drawings::guides(document).peekable();
        if guides.peek().is_none() {
            return Default::default();
        }
        let snapshot = self.snapshot();
        let mut bounds: Option<[[f64; 3]; 2]> = None;
        let finals = snapshot
            .bodies
            .iter()
            .filter(|(part, _)| !snapshot.consumed_bodies.contains(part))
            .filter_map(|(_, producer)| snapshot.shapes.get(producer).map(|s| s.bounds))
            .chain(snapshot.occurrences.values().map(|o| o.bounds));
        for b in finals {
            let [lo, hi] = bounds.unwrap_or([[f64::INFINITY; 3], [f64::NEG_INFINITY; 3]]);
            bounds = Some([
                std::array::from_fn(|i| lo[i].min(b.min[i])),
                std::array::from_fn(|i| hi[i].max(b.max[i])),
            ]);
        }
        let Some(bounds) = bounds else {
            return Default::default();
        };
        guides
            .filter_map(|e| {
                let guide = multicad_core::drawings::read_guide(document, e.id).ok()?;
                let loops =
                    multicad_core::drawings::guide_outlines(document, parameters, &guide, bounds);
                (!loops.is_empty()).then_some((e.id, loops))
            })
            .collect()
    }
    /// Display boxes of every envelope whose target currently has a solid.
    pub(crate) fn envelope_boxes(
        &self,
        document: &Document,
        parameters: &EvaluatedParameters,
    ) -> std::collections::BTreeMap<EntityId, [[f64; 3]; 8]> {
        let hidden = multicad_core::equipment::hidden_envelopes(document).unwrap_or_default();
        model::envelopes(document)
            .filter(|e| !hidden.contains(&e.id))
            .filter_map(|e| {
                self.envelope_box(document, parameters, e.id)
                    .ok()
                    .map(|envelope| (e.id, envelope.corners()))
            })
            .collect()
    }
    /// Evaluate every service envelope against the current model. Overlaps
    /// below 1 mm³ are ignored.
    pub fn envelopes(&self, document: &Document) -> Result<Vec<EnvelopeEvaluation>, ModelError> {
        let parameters =
            multicad_core::parameters::evaluate(document).map_err(|e| error(None, e))?;
        let mut out = vec![];
        for entity in model::envelopes(document) {
            let id = entity.id;
            let env = self.envelope_box(document, &parameters, id)?;
            let boxed = env.solid(id, self.policy)?;
            let inverse = env
                .rust
                .then(|| env.pose.inverse())
                .transpose()
                .map_err(|cause| error(Some(id), cause))?
                .map(transform);
            let mut conflicts = vec![];
            let others = self
                .snapshot()
                .bodies
                .iter()
                .filter(|(part, _)| !self.snapshot().consumed_bodies.contains(part))
                .map(|(part, producer)| (*part, *producer))
                .chain(self.snapshot().occurrences.keys().map(|i| (*i, *i)));
            for (subject, producer) in others {
                if subject == env.source.target {
                    continue;
                }
                let Some(other) = self.solid(producer) else {
                    continue;
                };
                let overlap = match inverse {
                    Some(inverse) => other
                        .transformed(inverse)
                        .and_then(|other| boxed.rust_occupied_overlap_volume(&other, self.policy)),
                    None => boxed
                        .boolean(other, BooleanOperation::Intersect, self.policy)
                        .and_then(|common| common.map(|solid| solid.volume_mm3()).transpose())
                        .map(|volume| volume.unwrap_or(0.)),
                }
                .map_err(|cause| error(Some(id), cause))?;
                if overlap > 1. {
                    conflicts.push((subject, overlap));
                }
            }
            out.push(EnvelopeEvaluation {
                envelope: id,
                target: env.source.target,
                corners: env.corners(),
                volume_mm3: boxed.volume_mm3().map_err(|e| error(Some(id), e))?,
                conflicts,
            });
        }
        Ok(out)
    }
}

fn feature_of(document: &Document, part: EntityId, type_id: &str) -> Option<EntityId> {
    let Some(EntityData::Part { features, .. }) = document.get(part).map(|e| &e.data) else {
        return None;
    };
    features.iter().copied().find(|f| {
        matches!(document.get(*f).map(|e| &e.data), Some(EntityData::Feature { definition, .. }) if definition.type_id == type_id)
    })
}
/// Stair walking lines with arrows and dashed service envelopes in views
/// looking straight down or up.
pub(crate) fn plan_vectors(
    document: &Document,
    model: &Model,
    view: &multicad_core::drawings::DrawingView,
    identities: &std::collections::BTreeSet<EntityId>,
    vectors: &mut Vec<DrawingVector>,
) -> Result<(), ModelError> {
    let f = &view.frame;
    let n = [
        f.u[1] * f.v[2] - f.u[2] * f.v[1],
        f.u[2] * f.v[0] - f.u[0] * f.v[2],
        f.u[0] * f.v[1] - f.u[1] * f.v[0],
    ];
    if matches!(view.kind, ViewKind::Detail { .. }) || n[2].abs() < 1. - 1e-9 {
        return Ok(());
    }
    let project = |p: [f64; 2]| {
        let d = [
            p[0] - f.origin_mm[0],
            p[1] - f.origin_mm[1],
            -f.origin_mm[2],
        ];
        [
            d[0] * f.u[0] + d[1] * f.u[1] + d[2] * f.u[2],
            d[0] * f.v[0] + d[1] * f.v[1] + d[2] * f.v[2],
        ]
    };
    let mut line = |source: EntityId, a: [f64; 2], b: [f64; 2], role: VectorRole| {
        let (a, b) = (project(a), project(b));
        vectors.push(DrawingVector {
            color_rgb: None,
            source,
            material_part: source,
            role,
            curve: VectorCurve::Line { a, b },
            preview_mm: vec![a, b],
            line_width_mm: 0.18,
        });
    };
    let parameters = multicad_core::parameters::evaluate(document).map_err(|e| error(None, e))?;
    for part in identities {
        let Some(feature) = feature_of(document, *part, model::STAIR_TYPE) else {
            continue;
        };
        let e = |e: multicad_core::document::DocumentError| error(Some(feature), e);
        let stair = model::resolve_stair(
            document,
            &parameters,
            &model::read_stair(document, feature).map_err(e)?,
        )
        .map_err(e)?;
        let w = &stair.walking_line;
        for pair in w.windows(2) {
            line(*part, pair[0], pair[1], VectorRole::Visible);
        }
        if let [.., a, b] = w.as_slice() {
            let d = [b[0] - a[0], b[1] - a[1]];
            let l = d[0].portable_hypot(d[1]).max(1e-9);
            let (u, v) = ([d[0] / l, d[1] / l], [-d[1] / l, d[0] / l]);
            let size = 150.;
            for side in [1., -1.] {
                let tip = [
                    b[0] - u[0] * size + v[0] * side * size * 0.5,
                    b[1] - u[1] * size + v[1] * side * size * 0.5,
                ];
                line(*part, *b, tip, VectorRole::Visible);
            }
        }
    }
    let hidden =
        multicad_core::equipment::hidden_envelopes(document).map_err(|e| error(None, e))?;
    for entity in model::envelopes(document).filter(|e| !hidden.contains(&e.id)) {
        let source =
            model::read_envelope(document, entity.id).map_err(|e| error(Some(entity.id), e))?;
        if !identities.contains(&source.target) {
            continue;
        }
        // Rendering needs the box, not every clearance boolean intersection.
        let envelope = model.envelope_box(document, &parameters, entity.id)?;
        let corners = envelope.corners();
        for k in 0..4 {
            let (a, b) = (corners[k], corners[(k + 1) % 4]);
            line(
                envelope.source.target,
                [a[0], a[1]],
                [b[0], b[1]],
                VectorRole::Hidden,
            );
        }
    }
    Ok(())
}

pub(crate) fn build_roof(
    document: &Document,
    params: &EvaluatedParameters,
    id: EntityId,
    policy: GeometryPolicy,
    backend: GeometryBackend,
) -> Result<Solid, ModelError> {
    let roof = model::read_roof(document, id)
        .and_then(|r| r.resolve(document, params))
        .map_err(|e| error(Some(id), e))?;
    let (s, c) = roof.pitch_rad.portable_sin_cos();
    let (dy, dx) = if s == 0. {
        (0., 1.)
    } else {
        roof.direction_rad.portable_sin_cos()
    };
    let run = |p: &[f64; 2]| p[0] * dx + p[1] * dy;
    let &[x, y] = roof
        .outline
        .iter()
        .min_by(|a, b| run(a).total_cmp(&run(b)))
        .ok_or_else(|| error(Some(id), "Empty roof outline"))?;
    // Stretch only the uphill coordinate on the inclined plane. Its plan
    // projection then coincides with the source, including reentrant corners.
    let points = roof
        .outline
        .iter()
        .map(|p| {
            let (a, b) = (p[0] - x, p[1] - y);
            [(a * dx + b * dy) / c, b * dx - a * dy]
        })
        .collect::<Vec<_>>();
    let profile = CurvedProfile {
        frame: PlaneFrame {
            origin: [x, y, roof.low_mm],
            u: [dx * c, dy * c, s],
            v: [-dy, dx, 0.],
        },
        outer: closed(&points),
        holes: vec![],
    };
    let roles = named(id, "roof.edge", points.len());
    let rise = [0., 0., roof.thickness_mm];
    match backend {
        GeometryBackend::Rust => {
            Solid::rust_extrude_linear_named(&profile, rise, 0., id, &roles, policy)
        }
        GeometryBackend::OpenCascade => {
            Solid::extrude_curved_profile_vector_named(&profile, rise, id, &roles, policy)
        }
    }
    .map_err(|e| error(Some(id), e))
}

pub(crate) fn build_curtain(
    document: &Document,
    params: &EvaluatedParameters,
    id: EntityId,
    policy: GeometryPolicy,
    backend: GeometryBackend,
    interrupt: Option<&dyn Fn() -> bool>,
) -> Result<Solid, ModelError> {
    let source = model::read_curtain_wall(document, id).map_err(|e| error(Some(id), e))?;
    let wall = source
        .resolve(document, params)
        .map_err(|e| error(Some(id), e))?;
    let mut solids = Vec::with_capacity(wall.pieces.len());
    for (index, piece) in wall.pieces.iter().enumerate() {
        if interrupt.is_some_and(|stop| stop()) {
            return Err(error(Some(id), "Curtain wall evaluation superseded"));
        }
        let frame = PlaneFrame {
            origin: piece.origin,
            u: wall.along,
            v: wall.across,
        };
        let [x, y, z] = piece.size;
        let profile = CurvedProfile {
            frame,
            outer: closed(&[[0., 0.], [x, 0.], [x, y], [0., y]]),
            holes: vec![],
        };
        let roles = named(id, "curtain.edge", 4);
        let rise = [0., 0., z];
        let solid = match backend {
            GeometryBackend::Rust => {
                Solid::rust_extrude_linear_named(&profile, rise, 0., id, &roles, policy)
            }
            GeometryBackend::OpenCascade => {
                Solid::extrude_curved_profile_vector_named(&profile, rise, id, &roles, policy)
            }
        }
        .and_then(|s| s.with_member_origin(id, index as u32))
        .map_err(|e| error(Some(id), e))?;
        // The output Part tags glazing independently of tessellation order.
        solids.push(if piece.glazing {
            solid
                .with_component_origin(id, source.output.body)
                .map_err(|e| error(Some(id), e))?
        } else {
            solid
        });
    }
    Solid::compound_named_interruptible(&solids.iter().collect::<Vec<_>>(), id, policy, interrupt)
        .map_err(|e| error(Some(id), e))
}
