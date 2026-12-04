//! Cabinetry: panel solids from stock, and cut records and stack
//! checks measured from the evaluated solids. A panel's final Part solid is
//! measured in its panel frame, so later features that change the Part are
//! reflected in its finished size.
use crate::{GeometryBackend, Model, ModelError, error};
use multicad_core::{
    document::{Document, DocumentError, EntityData, EntityId},
    materials,
    model::{self, CutDimensions, GrainAxis, PanelRole, PanelShape, PanelSource, ResolvedBand},
    parameters::EvaluatedParameters,
    references::{Origin, TopologyKind},
    sketch_regions::RegionIntent,
};
use multicad_kernel::{
    BooleanOperation, CircularPocketTool, CurvedEdge2d, CurvedProfile, GeometryPolicy,
    MAX_CABINET_PANEL_EDGES, MAX_CABINET_PANEL_HOLES, PlaneFrame, RigidTransform, RoundedSlotTool,
    Solid,
};
use multicad_precision::PortableMath as _;
use std::collections::BTreeMap;

/// Face roles of a rectangular panel's edge faces, in profile edge order.
pub const PANEL_EDGE_ROLES: [&str; 4] = [
    "panel.v_start",
    "panel.u_end",
    "panel.v_end",
    "panel.u_start",
];
const TOLERANCE_MM: f64 = 1e-3;

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// Build a panel solid and return it with its panel frame. `profile` supplies
/// solved sketch regions for profile panels.
pub(crate) fn build(
    document: &Document,
    parameters: &EvaluatedParameters,
    id: EntityId,
    policy: GeometryPolicy,
    backend: GeometryBackend,
    profile: impl FnOnce(EntityId, &RegionIntent) -> Result<(CurvedProfile, Vec<Origin>), ModelError>,
) -> Result<(Solid, PlaneFrame), ModelError> {
    let e = |e: DocumentError| error(Some(id), e);
    let source = model::read_panel(document, id).map_err(e)?;
    let panel = model::resolve_panel(document, parameters, &source).map_err(e)?;
    if let PanelSource::WoodBox { recipe, face } = &source.source
        && let PanelShape::Box(stock) = panel.shape
    {
        let definition = model::read_wood_box_definition(document, *recipe).map_err(e)?;
        let layout = model::resolve_wood_box(document, parameters, &definition).map_err(e)?;
        if let Some(cells) = model::wood_box_joined_panel_cells(&definition, &layout, *face) {
            if backend != GeometryBackend::Rust {
                return Err(error(
                    Some(id),
                    "Wood Box mitre and finger panels require the Rust geometry provider",
                ));
            }
            let frame = PlaneFrame {
                origin: stock.origin,
                u: stock.u,
                v: stock.v,
            };
            let solid =
                Solid::rust_joined_panel_cells_named(cells, frame, stock.thickness_mm, id, policy)
                    .map_err(|e| error(Some(id), e))?;
            return Ok((solid, frame));
        }
    }
    let (profile, origins, thickness) = match &panel.shape {
        PanelShape::Box(b) => {
            let (l, w) = (b.length_mm, b.width_mm);
            let corners = [[0., 0.], [l, 0.], [l, w], [0., w]];
            let profile = CurvedProfile {
                frame: PlaneFrame {
                    origin: b.origin,
                    u: b.u,
                    v: b.v,
                },
                outer: (0..4)
                    .map(|i| CurvedEdge2d::Line {
                        a: corners[i],
                        b: corners[(i + 1) % 4],
                    })
                    .collect(),
                holes: vec![],
            };
            let origins = PANEL_EDGE_ROLES
                .iter()
                .map(|role| Origin {
                    source: id,
                    role: (*role).into(),
                })
                .collect();
            (profile, origins, b.thickness_mm)
        }
        PanelShape::Profile {
            profile: source,
            thickness_mm,
        } => {
            let (profile, origins) = profile(source.sketch, &source.region)?;
            (profile, origins, *thickness_mm)
        }
    };
    if thickness <= 0. {
        return Err(error(Some(id), "Panel stock has no thickness"));
    }
    let solid = match backend {
        GeometryBackend::Rust => {
            let edges = profile.outer.len() + profile.holes.iter().map(Vec::len).sum::<usize>();
            if edges > MAX_CABINET_PANEL_EDGES || profile.holes.len() > MAX_CABINET_PANEL_HOLES {
                return Err(error(
                    Some(id),
                    "Panel profile exceeds the 128-edge/32-hole manufacturing budget",
                ));
            }
            crate::rust_backend::stock_profile(id, &profile, &origins, thickness, policy)?
        }
        GeometryBackend::OpenCascade => Solid::extrude_panel_profile_vector_named(
            &profile,
            profile.frame.normal().map(|c| c * thickness),
            id,
            &origins,
            policy,
        )
        .map_err(|e| error(Some(id), e))?,
    };
    Ok((solid, profile.frame))
}

/// Subtract cut prisms from the solid before a cut feature. A cut with no
/// prisms still returns its own copy of the input.
fn subtract(
    base: &Solid,
    prisms: &[model::CutPrism],
    id: EntityId,
    role: &str,
    policy: GeometryPolicy,
    what: &str,
    backend: GeometryBackend,
) -> Result<Solid, ModelError> {
    if backend == GeometryBackend::Rust
        && prisms
            .iter()
            .any(|p| p.circle.is_some() || p.slot.is_some())
    {
        return subtract_analytic(base, prisms, id, role, None, None, policy);
    }
    let batch_circles = prisms.len() > 1 && prisms.iter().all(|p| p.circle.is_some());
    let has_profile = prisms.iter().any(|prism| !prism.profile.is_empty());
    let mut tools = Vec::with_capacity(prisms.len());
    let mut current: Option<Solid> = None;
    for (k, prism) in prisms.iter().enumerate() {
        let outer: Vec<_> = match (prism.circle, prism.slot) {
            (Some((center, radius_mm)), _) => vec![CurvedEdge2d::Circle { center, radius_mm }],
            (None, Some((a, b, r))) => slot_edges(a, b, r),
            (None, None) if !prism.profile.is_empty() => prism
                .profile
                .iter()
                .map(|&edge| match edge {
                    model::CutProfileEdge::Line { a, b } => CurvedEdge2d::Line { a, b },
                    model::CutProfileEdge::Arc { center, a, b } => CurvedEdge2d::Arc {
                        center,
                        a,
                        b,
                        clockwise: false,
                    },
                })
                .collect(),
            (None, None) => {
                let n = prism.polygon.len();
                (0..n)
                    .map(|i| CurvedEdge2d::Line {
                        a: prism.polygon[i],
                        b: prism.polygon[(i + 1) % n],
                    })
                    .collect()
            }
        };
        let origins: Vec<_> = (0..outer.len())
            .map(|i| Origin {
                source: id,
                role: format!("{role}.{k}.{i}"),
            })
            .collect();
        let profile = CurvedProfile {
            frame: PlaneFrame {
                origin: prism.origin,
                u: prism.u,
                v: prism.v,
            },
            outer,
            holes: vec![],
        };
        let tool = match backend {
            GeometryBackend::Rust if !prism.profile.is_empty() => {
                let height = dot(prism.sweep, profile.frame.normal());
                Solid::rust_extrude_normal_profile_named(&profile, height, id, &origins, policy)
                    .map_err(|e| error(Some(id), e))?
            }
            GeometryBackend::Rust => {
                Solid::rust_extrude_linear_named(&profile, prism.sweep, 0., id, &origins, policy)
                    .map_err(|e| error(Some(id), e))?
            }
            GeometryBackend::OpenCascade => Solid::extrude_curved_profile_vector_named(
                &profile,
                prism.sweep,
                id,
                &origins,
                policy,
            )
            .map_err(|e| error(Some(id), e))?,
        };
        tools.push(tool);
    }
    // Circular drilling is bounded by the shared hole budget. Combine at
    // most 128 exact tool solids per native Boolean, preserving each tool's
    // named faces. The profile and removed-volume contracts are unchanged.
    let removed = || error(Some(id), format!("The {what} removed the whole panel"));
    if backend == GeometryBackend::Rust && !has_profile && !tools.is_empty() {
        let cut = match base.rust_subtract_orthogonal_tools(&tools, policy) {
            Err(cause) if cause.kind == multicad_kernel::GeometryErrorKind::Unsupported => {
                base.rust_subtract_planar_tools(&tools.iter().collect::<Vec<_>>(), id, policy)
            }
            result => result,
        };
        current = Some(cut.map_err(|e| error(Some(id), e))?.ok_or_else(removed)?);
    } else {
        for chunk in tools.chunks(if batch_circles { 128 } else { 1 }) {
            let compound;
            let tool = if chunk.len() == 1 {
                &chunk[0]
            } else {
                compound = Solid::compound_named(&chunk.iter().collect::<Vec<_>>(), id, policy)
                    .map_err(|e| error(Some(id), e))?;
                &compound
            };
            let source = current.as_ref().unwrap_or(base);
            current = Some(
                source
                    .boolean(tool, BooleanOperation::Subtract, policy)
                    .map_err(|e| error(Some(id), e))?
                    .ok_or_else(removed)?,
            );
        }
    }
    let solid = match current {
        Some(solid) => solid,
        None => base
            .transformed(RigidTransform::default())
            .map_err(|e| error(Some(id), e))?,
    };
    if solid.solid_count().map_err(|e| error(Some(id), e))? != 1 {
        return Err(error(
            Some(id),
            format!("The {what} splits the panel into pieces"),
        ));
    }
    Ok(solid)
}

fn subtract_analytic(
    base: &Solid,
    prisms: &[model::CutPrism],
    id: EntityId,
    role: &str,
    through: Option<&[bool]>,
    retained_holes: Option<(&[model::ResolvedHole], &[EntityId])>,
    policy: GeometryPolicy,
) -> Result<Solid, ModelError> {
    let mut circles = Vec::new();
    let mut slots = Vec::new();
    for (k, prism) in prisms.iter().enumerate() {
        let frame = PlaneFrame {
            origin: prism.origin,
            u: prism.u,
            v: prism.v,
        };
        let displacement_mm = prism.sweep;
        let origin = Origin {
            source: id,
            role: format!("{role}.{k}.0"),
        };
        let (center_uv, radius_mm) = match (prism.circle, prism.slot) {
            (Some(circle), None) => circle,
            (None, Some((a, b, radius_mm))) if slot_span(a, b) <= 1e-9 => (a, radius_mm),
            (None, Some((a, b, radius_mm))) => {
                slots.push(RoundedSlotTool {
                    frame,
                    centers_uv: [a, b],
                    radius_mm,
                    displacement_mm,
                    origin,
                });
                continue;
            }
            _ => {
                return Err(error(
                    Some(id),
                    "Rust analytic cuts need circular or rounded slot tools",
                ));
            }
        };
        circles.push(CircularPocketTool {
            frame,
            center_uv,
            radius_mm,
            displacement_mm,
            origin,
        });
    }
    // A canonical operation has one cutter profile. A mortise with coincident
    // end centers is the same circular cut as a bore.
    let result = match (circles.is_empty(), slots.is_empty()) {
        (false, true) => match through {
            Some(modes) => base.rust_drill_circular_machining(&circles, modes, policy),
            None => base.rust_drill_circular_pockets(&circles, policy),
        },
        (true, false) => base.rust_drill_rounded_slots(&slots, policy),
        _ => {
            return Err(error(
                Some(id),
                "Rust analytic cuts need a common cutter profile",
            ));
        }
    };
    if let (Err(cause), Some((holes, pocket_cuts))) = (&result, retained_holes)
        && cause.kind == multicad_kernel::GeometryErrorKind::Unsupported
        && base.topology_snapshot(id, 0).is_ok_and(|topology| {
            topology.elements.iter().any(|element| {
                element.key.kind == TopologyKind::Face
                    && element
                        .origins
                        .iter()
                        .any(|origin| pocket_cuts.contains(&origin.source))
            })
        })
    {
        return subtract_retained_drills(base, &circles, holes, id, policy, cause);
    }
    result.map_err(|e| error(Some(id), e))
}

fn subtract_retained_drills(
    base: &Solid,
    tools: &[CircularPocketTool],
    holes: &[model::ResolvedHole],
    id: EntityId,
    policy: GeometryPolicy,
    unsupported: &multicad_kernel::GeometryError,
) -> Result<Solid, ModelError> {
    if tools.len() != holes.len() {
        return Err(error(Some(id), unsupported));
    }
    let e = |cause| error(Some(id), cause);
    let mut current = None;
    for (tool, hole) in tools.iter().zip(holes) {
        let profile = CurvedProfile {
            frame: tool.frame,
            outer: vec![CurvedEdge2d::Circle {
                center: tool.center_uv,
                radius_mm: tool.radius_mm,
            }],
            holes: vec![],
        };
        let height = dot(tool.displacement_mm, tool.frame.normal());
        let cutter = Solid::rust_extrude_normal_profile_named(
            &profile,
            height,
            id,
            std::slice::from_ref(&tool.origin),
            policy,
        )
        .map_err(e)?;
        let source = current.as_ref().unwrap_or(base);
        let cut = source
            .rust_cut_retained_face_tool(&cutter, policy)
            .ok_or_else(|| error(Some(id), unsupported))?
            .map_err(e)?
            .ok_or_else(|| error(Some(id), "The drill removed the whole Part"))?;
        let before = source.volume_mm3().map_err(e)?;
        let after = cut.volume_mm3().map_err(e)?;
        let expected = std::f64::consts::PI * tool.radius_mm.powi(2) * hole.depth_mm;
        let tolerance = 64. * f64::EPSILON * before.abs() + 1e-8 * expected;
        // A column completely inside a recess could reach its floor without
        // crossing the walls. Require the full hole from the nominated face.
        if (before - after - expected).abs() > tolerance {
            return Err(error(
                Some(id),
                format!(
                    "The hole at ({}, {}) overlaps an existing cut or does not reach the requested depth from the selected face",
                    hole.at[0], hole.at[1],
                ),
            ));
        }
        current = Some(cut);
    }
    current.ok_or_else(|| error(Some(id), unsupported))
}

fn positioned_pockets_before(
    document: &Document,
    part: EntityId,
    feature: EntityId,
) -> Vec<EntityId> {
    let Some(EntityData::Part { features, .. }) = document.get(part).map(|part| &part.data) else {
        return vec![];
    };
    features
        .iter()
        .copied()
        .take_while(|&id| id != feature)
        .filter(|&id| {
            let Some(EntityData::Feature {
                definition,
                suppressed: false,
                ..
            }) = document.get(id).map(|feature| &feature.data)
            else {
                return false;
            };
            definition.type_id == model::MACHINING_CUT_TYPE
                && model::read_machining_cut(document, id).is_ok_and(|cut| {
                    model::read_machining(document, cut.operation).is_ok_and(|operation| {
                        !operation.suppressed
                            && matches!(
                                operation.kind,
                                model::MachiningKind::PositionedPocket { .. }
                            )
                    })
                })
        })
        .collect()
}

fn slot_span(a: [f64; 2], b: [f64; 2]) -> f64 {
    (b[0] - a[0]).portable_hypot(b[1] - a[1])
}

/// A rounded slot, counterclockwise: the end-circle centers `a` and `b`
/// with radius `r`. Coincident centers give a circle.
fn slot_edges(a: [f64; 2], b: [f64; 2], r: f64) -> Vec<CurvedEdge2d> {
    let d = [b[0] - a[0], b[1] - a[1]];
    let len = slot_span(a, b);
    if len <= 1e-9 {
        return vec![CurvedEdge2d::Circle {
            center: a,
            radius_mm: r,
        }];
    }
    let n = [-d[1] / len * r, d[0] / len * r];
    let p = |c: [f64; 2], s: f64| [c[0] + n[0] * s, c[1] + n[1] * s];
    vec![
        CurvedEdge2d::Line {
            a: p(a, -1.),
            b: p(b, -1.),
        },
        CurvedEdge2d::Arc {
            center: b,
            a: p(b, -1.),
            b: p(b, 1.),
            clockwise: false,
        },
        CurvedEdge2d::Line {
            a: p(b, 1.),
            b: p(a, 1.),
        },
        CurvedEdge2d::Arc {
            center: a,
            a: p(a, 1.),
            b: p(a, -1.),
            clockwise: false,
        },
    ]
}
/// Build the insert geometry for one loose-tenon joint pair.
pub(crate) fn build_loose_tenon(
    document: &Document,
    parameters: &EvaluatedParameters,
    id: EntityId,
    policy: GeometryPolicy,
    backend: GeometryBackend,
) -> Result<Solid, ModelError> {
    let tenons = model::resolve_loose_tenon_feature(document, parameters, id)
        .map_err(|e| error(Some(id), e))?;
    if backend == GeometryBackend::Rust
        && tenons.windows(2).any(|pair| {
            let [a, b] = [&pair[0], &pair[1]];
            let delta = [0, 1, 2].map(|i| b.center[i] - a.center[i]);
            let reach = (a.width_mm.max(a.thickness_mm) + b.width_mm.max(b.thickness_mm)) / 2.;
            dot(delta, a.long) <= reach + policy.linear_tolerance_mm
        })
    {
        return Err(error(
            Some(id),
            "Rust loose tenon inserts must be separated along the joint",
        ));
    }
    let mut solids = Vec::with_capacity(tenons.len());
    for (k, t) in tenons.iter().enumerate() {
        let v = cross(t.axis, t.long);
        let r = t.thickness_mm / 2.;
        let half = (t.width_mm / 2. - r).max(0.);
        let frame = PlaneFrame {
            origin: [0, 1, 2].map(|i| t.center[i] - t.axis[i] * t.into_face_mm),
            u: t.long,
            v,
        };
        let centers = [[-half, 0.], [half, 0.]];
        let length = t.into_face_mm + t.into_edge_mm;
        let origin = |i| Origin {
            source: id,
            role: format!("tenon.{k}.{i}"),
        };
        if backend == GeometryBackend::Rust && slot_span(centers[0], centers[1]) > 1e-9 {
            solids.push(
                Solid::rust_extrude_rounded_slot(
                    frame,
                    centers,
                    r,
                    length,
                    id,
                    [0, 1, 2, 3].map(origin),
                    policy,
                )
                .map_err(|e| error(Some(id), e))?,
            );
            continue;
        }
        let edges = slot_edges(centers[0], centers[1], r);
        let origins: Vec<_> = (0..edges.len()).map(origin).collect();
        let profile = CurvedProfile {
            frame,
            outer: edges,
            holes: vec![],
        };
        solids.push(match backend {
            GeometryBackend::Rust => {
                crate::rust_backend::stock_profile(id, &profile, &origins, length, policy)?
            }
            GeometryBackend::OpenCascade => Solid::extrude_curved_profile_vector_named(
                &profile,
                t.axis.map(|c| c * length),
                id,
                &origins,
                policy,
            )
            .map_err(|e| error(Some(id), e))?,
        });
    }
    if backend == GeometryBackend::Rust && solids.len() > 1 {
        return Solid::compound_named(&solids.iter().collect::<Vec<_>>(), id, policy)
            .map_err(|e| error(Some(id), e));
    }
    let mut solids = solids.into_iter();
    let first = solids
        .next()
        .ok_or_else(|| error(Some(id), "The joint has no tenons"))?;
    solids.try_fold(first, |prev, solid| {
        prev.boolean(&solid, BooleanOperation::Union, policy)
            .map_err(|e| error(Some(id), e))?
            .ok_or_else(|| error(Some(id), "The tenons could not be combined"))
    })
}
/// Remove the mating Part's share of each joint corner from the receiving solid.
pub(crate) fn build_joint_cut(
    document: &Document,
    parameters: &EvaluatedParameters,
    id: EntityId,
    policy: GeometryPolicy,
    solids: &BTreeMap<EntityId, Solid>,
    backend: GeometryBackend,
) -> Result<Solid, ModelError> {
    let e = |e: DocumentError| error(Some(id), e);
    let cut = model::read_panel_joint_cut(document, id).map_err(e)?;
    // Resolved where both panels are now, in this cut's own Part frame.
    let cut_geometry = model::panel_joint_cut_geometry(document, parameters, id).map_err(e)?;
    let base = solids
        .get(&cut.input.producer)
        .ok_or_else(|| error(Some(id), "The Part before this joint has no solid"))?;
    let solid = subtract(
        base,
        &cut_geometry.prisms,
        id,
        &format!("joint.{}", cut.joint),
        policy,
        "joint",
        backend,
    )?;
    if let Some(expected) = cut_geometry.expected_removed_mm3 {
        let before = base.volume_mm3().map_err(|e| error(Some(id), e))?;
        let after = solid.volume_mm3().map_err(|e| error(Some(id), e))?;
        let tolerance = 32. * f64::EPSILON * before.abs() + 1e-8 * expected;
        if (before - after - expected).abs() > tolerance {
            return Err(error(
                Some(id),
                "The current Part does not fill its half of the miter",
            ));
        }
    }
    Ok(solid)
}
/// Cut one machining operation into one target Part.
pub(crate) fn build_machining_cut(
    document: &Document,
    parameters: &EvaluatedParameters,
    id: EntityId,
    policy: GeometryPolicy,
    solids: &BTreeMap<EntityId, Solid>,
    backend: GeometryBackend,
) -> Result<Solid, ModelError> {
    let e = |e: DocumentError| error(Some(id), e);
    let cut = model::read_machining_cut(document, id).map_err(e)?;
    let op = model::read_machining(document, cut.operation).map_err(e)?;
    let resolved =
        model::resolve_machining_before(document, parameters, &op, cut.output.body, Some(id))
            .map_err(e)?;
    let base = solids
        .get(&cut.input.producer)
        .ok_or_else(|| error(Some(id), "The Part before this operation has no solid"))?;
    let role = format!("machining.{}", cut.operation);
    let can_drill_retained = backend == GeometryBackend::Rust
        && !resolved.holes.is_empty()
        && matches!(
            op.kind,
            model::MachiningKind::Drill { .. } | model::MachiningKind::DrillWithOverrides { .. }
        );
    let pocket_cuts = if can_drill_retained {
        positioned_pockets_before(document, cut.output.body, id)
    } else {
        vec![]
    };
    let retained_drills =
        (!pocket_cuts.is_empty()).then_some((resolved.holes.as_slice(), pocket_cuts.as_slice()));
    if backend == GeometryBackend::Rust
        && (retained_drills.is_some() || resolved.holes.iter().any(|hole| hole.through))
    {
        if resolved.holes.len() != resolved.prisms.len() {
            return Err(error(
                Some(id),
                "Rust through drilling needs circular tools",
            ));
        }
        let through: Vec<_> = resolved.holes.iter().map(|hole| hole.through).collect();
        let through_modes = through
            .iter()
            .any(|&through| through)
            .then_some(through.as_slice());
        return subtract_analytic(
            base,
            &resolved.prisms,
            id,
            &role,
            through_modes,
            retained_drills,
            policy,
        );
    }
    subtract(
        base,
        &resolved.prisms,
        id,
        &role,
        policy,
        op.label(),
        backend,
    )
}

/// The world-to-frame transform: frame u, v and u × v become X, Y and Z.
fn into_frame(frame: &PlaneFrame) -> RigidTransform {
    let n = cross(frame.u, frame.v);
    RigidTransform {
        rotation: [frame.u, frame.v, n],
        translation_mm: [
            -dot(frame.origin, frame.u),
            -dot(frame.origin, frame.v),
            -dot(frame.origin, n),
        ],
    }
}

/// One panel's cut-list record, measured from its current Part solid.
#[derive(Clone, Debug, PartialEq)]
pub struct CutRecord {
    pub part: EntityId,
    pub feature: EntityId,
    pub name: String,
    pub carcass: Option<EntityId>,
    pub role: Option<PanelRole>,
    pub stack: Option<EntityId>,
    /// Cabinetry joints this panel takes part in.
    pub joints: Vec<EntityId>,
    /// Machining operations cut into this panel.
    pub operations: Vec<EntityId>,
    pub material: Option<EntityId>,
    pub stock: EntityId,
    pub stock_name: String,
    pub grain: GrainAxis,
    pub cut: CutDimensions,
    /// Physical blank, installed cover and edge provenance for a layout piece.
    pub paneling: Option<model::PanelingPiece>,
    /// Manufacturing tiles for an attached layout on this modeled panel.
    pub paneling_tiles: Vec<model::PanelingPiece>,
    /// Banded edges by name ("u_start", ...), with thickness and allowance.
    pub bands: Vec<(&'static str, ResolvedBand)>,
    pub oversize_mm: f64,
    pub volume_mm3: f64,
    pub fits_stock: bool,
    /// Review findings: thickness or stock assignment that disagree.
    pub issues: Vec<String>,
}
/// A stack's layers as evaluated, and whether consecutive layers touch face
/// to face.
#[derive(Clone, Debug, PartialEq)]
pub struct StackEvaluation {
    pub stack: EntityId,
    pub name: String,
    pub adhesive: Option<String>,
    pub layers: Vec<StackLayer>,
    pub total_thickness_mm: f64,
    pub face_to_face: bool,
    pub issues: Vec<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct StackLayer {
    pub part: EntityId,
    pub material: Option<EntityId>,
    pub stock: EntityId,
    pub grain: GrainAxis,
    pub thickness_mm: f64,
    /// Range along the first layer's thickness direction.
    pub span_mm: [f64; 2],
}

/// One machining operation as cut into one Part, with the volume it
/// measurably removed.
#[derive(Clone, Debug, PartialEq)]
pub struct MachiningRecord {
    pub part: EntityId,
    pub feature: EntityId,
    pub operation: EntityId,
    pub name: String,
    pub kind: &'static str,
    pub face: model::MachiningFace,
    pub material: Option<EntityId>,
    pub stock: EntityId,
    pub holes: Vec<model::ResolvedHole>,
    pub recesses: Vec<model::ResolvedRecess>,
    pub removed_mm3: f64,
    /// The loose-tenon Part a joint mortise receives.
    pub tenon: Option<EntityId>,
}

impl Model {
    /// Every machining cut, measured from its native solids.
    pub fn machining(&self, document: &Document) -> Result<Vec<MachiningRecord>, ModelError> {
        let parameters =
            multicad_core::parameters::evaluate(document).map_err(|e| error(None, e))?;
        let mut out = vec![];
        for entity in model::machining_cuts(document) {
            let id = entity.id;
            let e = |e: DocumentError| error(Some(id), e);
            let cut = model::read_machining_cut(document, id).map_err(e)?;
            let (Some(before), Some(after)) = (self.solid(cut.input.producer), self.solid(id))
            else {
                continue;
            };
            let op = model::read_machining(document, cut.operation).map_err(e)?;
            let part = cut.output.body;
            let resolved =
                model::resolve_machining_before(document, &parameters, &op, part, Some(id))
                    .map_err(e)?;
            let (stock, material) = if let Some(feature) = model::panel_feature(document, part) {
                let panel = model::resolve_panel(
                    document,
                    &parameters,
                    &model::read_panel(document, feature).map_err(e)?,
                )
                .map_err(e)?;
                (panel.stock, panel.stock_spec.material)
            } else {
                let feature = model::member_feature(document, part).ok_or_else(|| {
                    error(Some(id), "The machined Part has no panel or member source")
                })?;
                let member = model::read_member(document, feature).map_err(e)?;
                let stock = model::read_profile_stock(document, member.stock).map_err(e)?;
                (member.stock, stock.material)
            };
            let volume = |s: &Solid| s.volume_mm3().map_err(|e| error(Some(id), e));
            out.push(MachiningRecord {
                part,
                feature: id,
                operation: cut.operation,
                name: document
                    .get(cut.operation)
                    .map(|e| e.name.clone())
                    .unwrap_or_default(),
                kind: op.label(),
                face: resolved.face,
                material: Some(material),
                stock,
                holes: resolved.holes,
                recesses: resolved.recesses,
                removed_mm3: volume(before)? - volume(after)?,
                tenon: None,
            });
        }
        // Paired face-to-edge joinery: mortises or circular dowel holes.
        for entity in model::panel_joint_cuts(document) {
            let id = entity.id;
            let e = |e: DocumentError| error(Some(id), e);
            let cut = model::read_panel_joint_cut(document, id).map_err(e)?;
            let joint = model::read_panel_joint(document, cut.joint).map_err(e)?;
            let pair = joint.pairs[cut.pair as usize];
            let dowels = matches!(joint.kind, model::PanelJointKind::Dowels(_));
            let (_, layout) = match &joint.kind {
                model::PanelJointKind::LooseTenon(spec) => {
                    model::resolve_loose_tenon(document, &parameters, spec, &pair)
                }
                model::PanelJointKind::Dowels(spec) => {
                    model::resolve_dowels(document, &parameters, spec, &pair)
                }
                _ => continue,
            }
            .map_err(e)?;
            let (Some(before), Some(after)) = (self.solid(cut.input.producer), self.solid(id))
            else {
                continue;
            };
            let face_side = cut.side == layout.face_side;
            let frame = if face_side {
                layout.face_frame
            } else {
                layout.edge_frame
            };
            let recesses = if face_side {
                &layout.face_mortises
            } else {
                &layout.edge_mortises
            };
            let holes = if dowels {
                layout
                    .tenons
                    .iter()
                    .zip(recesses)
                    .map(|(hole, recess)| model::ResolvedHole {
                        at: frame.local(hole.center).0,
                        center: hole.center,
                        axis: frame.inward,
                        diameter_mm: recess.size_mm[0],
                        depth_mm: recess.depth_mm,
                        through: false,
                    })
                    .collect()
            } else {
                vec![]
            };
            let part = cut.output.body;
            let panel = model::resolve_panel(
                document,
                &parameters,
                &model::read_panel(
                    document,
                    model::panel_feature(document, part)
                        .ok_or_else(|| error(Some(id), "The joined Part is not a panel"))?,
                )
                .map_err(e)?,
            )
            .map_err(e)?;
            let volume = |s: &Solid| s.volume_mm3().map_err(|e| error(Some(id), e));
            out.push(MachiningRecord {
                part,
                feature: id,
                operation: cut.joint,
                name: document
                    .get(cut.joint)
                    .map(|e| e.name.clone())
                    .unwrap_or_default(),
                kind: if dowels {
                    "dowel drilling"
                } else {
                    "loose-tenon mortise"
                },
                face: if face_side {
                    layout.face
                } else {
                    model::MachiningFace::Edge { edge: layout.edge }
                },
                material: Some(panel.stock_spec.material),
                stock: panel.stock,
                holes,
                recesses: if dowels {
                    vec![]
                } else if face_side {
                    layout.face_mortises
                } else {
                    layout.edge_mortises
                },
                removed_mm3: volume(before)? - volume(after)?,
                tenon: model::joint_tenons(document, cut.joint)
                    .into_iter()
                    .find(|(p, ..)| *p == cut.pair)
                    .map(|(.., body)| body),
            });
        }
        Ok(out)
    }
    /// The placed panel frame and the Part's final solid.
    fn panel_solid(
        &self,
        document: &Document,
        parameters: &EvaluatedParameters,
        feature: EntityId,
        part: EntityId,
    ) -> Option<(PlaneFrame, &Solid)> {
        let authored = self.snapshot().panel_frames.get(&feature)?;
        // A Part used as a component definition is not a final body itself
        // but is still a panel to cut; a Part consumed by a Boolean is not.
        if self.snapshot().consumed_bodies.contains(&part) {
            return None;
        }
        let head = self
            .snapshot()
            .bodies
            .get(&part)
            .or_else(|| self.snapshot().body_sources.get(&part))?;
        let placed = crate::stock_display::frame_after_features(
            document,
            parameters,
            self.snapshot(),
            part,
            feature,
            materials::StockFrame {
                origin_mm: authored.origin,
                axes: [authored.u, authored.v, cross(authored.u, authored.v)],
                thickness_mm: 0.,
            },
        )?;
        Some((
            PlaneFrame {
                origin: placed.origin_mm,
                u: placed.axes[0],
                v: placed.axes[1],
            },
            self.solid(*head)?,
        ))
    }
    /// Cut records for every evaluated panel Part, in document order. Parts
    /// consumed by a Boolean are not listed.
    pub fn cut_list(&self, document: &Document) -> Result<Vec<CutRecord>, ModelError> {
        let parameters =
            multicad_core::parameters::evaluate(document).map_err(|e| error(None, e))?;
        let mut paneling = model::paneling_pieces(document).map_err(|e| error(None, e))?;
        let mut attachments = model::paneling_attachments(document).map_err(|e| error(None, e))?;
        let mut stacks = std::collections::BTreeMap::new();
        for s in model::stacks(document) {
            for layer in model::read_stack(document, s.id)
                .map_err(|e| error(Some(s.id), e))?
                .layers
            {
                stacks.insert(layer, s.id);
            }
        }
        let mut out = vec![];
        for entity in model::panels(document) {
            let id = entity.id;
            let e = |e: DocumentError| error(Some(id), e);
            let source = model::read_panel(document, id).map_err(e)?;
            let part = source.output.body;
            let Some((frame, solid)) = self.panel_solid(document, &parameters, id, part) else {
                continue;
            };
            let panel = model::resolve_panel(document, &parameters, &source).map_err(e)?;
            let local = solid
                .transformed(into_frame(&frame))
                .map_err(|e| error(Some(id), e))?;
            let b = local.bounds().map_err(|e| error(Some(id), e))?;
            let size = [0, 1, 2].map(|i| b.max[i] - b.min[i]);
            let cut = panel.cut(size[0], size[1], size[2]).map_err(e)?;
            let mut issues = vec![];
            let stock_thickness = model::stock_thickness(&panel.stock_spec);
            if (size[2] - stock_thickness).abs() > TOLERANCE_MM {
                issues.push(format!(
                    "Measured thickness {:.3} mm differs from the {stock_thickness} mm stock",
                    size[2]
                ));
            }
            if let Some((_, properties)) = materials::part_properties(document, part).map_err(e)?
                && properties.stock.as_ref().map(|s| s.id) != Some(panel.stock)
            {
                issues.push("The Part's stock assignment differs from its panel stock".into());
            }
            let paneling_tiles = attachments.remove(&part).map_or_else(Vec::new, |layout| {
                layout.pieces.unwrap_or_else(|| {
                    issues.push("Review the stock layout after changing the panel or stock".into());
                    Vec::new()
                })
            });
            let (carcass, role) = match source.source {
                PanelSource::Carcass { carcass, role } => (Some(carcass), Some(role)),
                _ => (None, None),
            };
            let Some(EntityData::Part { material, .. }) = document.get(part).map(|e| &e.data)
            else {
                continue;
            };
            out.push(CutRecord {
                part,
                feature: id,
                name: document
                    .get(part)
                    .map(|e| e.name.clone())
                    .unwrap_or_default(),
                carcass,
                role,
                stack: stacks.get(&part).copied(),
                joints: model::panel_joints_of(document, part),
                operations: model::machinings_of(document, part),
                material: *material,
                stock: panel.stock,
                stock_name: document
                    .get(panel.stock)
                    .map(|e| e.name.clone())
                    .unwrap_or_default(),
                grain: panel.grain,
                cut,
                paneling: paneling.remove(&part),
                paneling_tiles,
                bands: ["u_start", "u_end", "v_start", "v_end"]
                    .into_iter()
                    .zip(panel.edges)
                    .filter_map(|(name, b)| b.map(|b| (name, b)))
                    .collect(),
                oversize_mm: panel.oversize_mm,
                volume_mm3: solid.volume_mm3().map_err(|e| error(Some(id), e))?,
                fits_stock: model::fits_stock(&panel.stock_spec, &cut),
                issues,
            });
        }
        Ok(out)
    }
    /// Evaluate every stack: layers must have parallel faces, touch in the
    /// listed order and overlap in plan.
    pub fn stacks(&self, document: &Document) -> Result<Vec<StackEvaluation>, ModelError> {
        let parameters =
            multicad_core::parameters::evaluate(document).map_err(|e| error(None, e))?;
        let mut out = vec![];
        for entity in model::stacks(document) {
            let id = entity.id;
            let e = |e: DocumentError| error(Some(id), e);
            let stack = model::read_stack(document, id).map_err(e)?;
            let mut issues = vec![];
            let mut layers = vec![];
            let mut reference: Option<PlaneFrame> = None;
            let mut footprints = vec![];
            for part in &stack.layers {
                let name = document
                    .get(*part)
                    .map_or("A layer".into(), |e| e.name.clone());
                let Some(feature) = model::panel_feature(document, *part) else {
                    issues.push(format!("{name} is no longer a panel"));
                    continue;
                };
                let source = model::read_panel(document, feature).map_err(e)?;
                let panel = model::resolve_panel(document, &parameters, &source).map_err(e)?;
                let Some((frame, solid)) = self.panel_solid(document, &parameters, feature, *part)
                else {
                    issues.push(format!("{name} has no evaluated solid"));
                    continue;
                };
                let frame0 = *reference.get_or_insert(frame);
                let n0 = cross(frame0.u, frame0.v);
                if dot(n0, cross(frame.u, frame.v)).abs() < 1. - 1e-9 {
                    issues.push(format!("{name} is not parallel to the first layer"));
                }
                let b = solid
                    .transformed(into_frame(&frame0))
                    .map_err(|e| error(Some(id), e))?
                    .bounds()
                    .map_err(|e| error(Some(id), e))?;
                footprints.push(b);
                let Some(EntityData::Part { material, .. }) = document.get(*part).map(|e| &e.data)
                else {
                    continue;
                };
                layers.push(StackLayer {
                    part: *part,
                    material: *material,
                    stock: panel.stock,
                    grain: panel.grain,
                    thickness_mm: b.max[2] - b.min[2],
                    span_mm: [b.min[2], b.max[2]],
                });
            }
            let ascending = layers.len() < 2 || layers[1].span_mm[0] >= layers[0].span_mm[0];
            for (i, pair) in layers.windows(2).enumerate() {
                let (a, b) = (&pair[0], &pair[1]);
                let gap = if ascending {
                    b.span_mm[0] - a.span_mm[1]
                } else {
                    a.span_mm[0] - b.span_mm[1]
                };
                if gap.abs() > TOLERANCE_MM {
                    issues.push(format!(
                        "Layers {} and {} are {:.3} mm apart instead of face to face",
                        i + 1,
                        i + 2,
                        gap
                    ));
                }
                let (fa, fb) = (&footprints[i], &footprints[i + 1]);
                let overlap = (0..2)
                    .all(|k| fa.max[k].min(fb.max[k]) - fa.min[k].max(fb.min[k]) > TOLERANCE_MM);
                if !overlap {
                    issues.push(format!(
                        "Layers {} and {} do not overlap in plan",
                        i + 1,
                        i + 2
                    ));
                }
            }
            let total = match (layers.first(), layers.last()) {
                (Some(a), Some(b)) => {
                    a.span_mm[1].max(b.span_mm[1]) - a.span_mm[0].min(b.span_mm[0])
                }
                _ => 0.,
            };
            out.push(StackEvaluation {
                stack: id,
                name: entity.name.clone(),
                adhesive: stack.adhesive,
                face_to_face: issues.is_empty(),
                layers,
                total_thickness_mm: total,
                issues,
            });
        }
        Ok(out)
    }
}
