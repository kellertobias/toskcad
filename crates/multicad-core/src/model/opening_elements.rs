//! The 3D door and window elements shown inside wall openings (CAD-429).
//! They are derived from the same resolved openings as the plan symbols
//! (`ResolvedWall::plan_symbols_at`): a door's frame and its leaf standing
//! open on the swing face at the hinge jamb, and window sashes follow the
//! same panel spans, hinge pivots and travel guides as their plan symbols.
//! These are display elements, not manufacturing
//! geometry: the wall solid and its opening cut are unchanged.
use super::wall::{
    Hinge, OpeningKind, PlanSymbols, ResolvedOpening, ResolvedWall, Swing, WallPlan, WindowPanel,
    WindowPanelMotion,
};
use crate::document::EntityId;
use multicad_precision::PortableMath as _;
use std::f64::consts::{FRAC_PI_2, PI};

mod track;
pub use track::{track_door_plan_at_height, track_door_plan_symbols};

/// The largest frame member width and the door leaf thickness, in mm.
pub const OPENING_FRAME_MM: f64 = 50.;
pub const DOOR_LEAF_MM: f64 = 40.;
/// Glazing thickness in mm.
pub const GLAZING_MM: f64 = 8.;

/// What one element piece represents.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum OpeningPieceRole {
    Frame,
    Leaf,
    Glazing,
    Motion,
}
impl OpeningPieceRole {
    pub fn label(self) -> &'static str {
        match self {
            Self::Frame => "frame",
            Self::Leaf => "leaf",
            Self::Glazing => "glazing",
            Self::Motion => "motion",
        }
    }
}

/// One box-shaped piece in world millimetres. Bits 0, 1 and 2 choose the
/// low or high endpoint on each of its three local axes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OpeningPiece {
    pub role: OpeningPieceRole,
    pub corners: [[f64; 3]; 8],
}

/// The display element of one door or window.
#[derive(Clone, Debug, PartialEq)]
pub struct OpeningElement {
    pub opening: EntityId,
    pub kind: OpeningKind,
    pub pieces: Vec<OpeningPiece>,
}

struct PanelSpan<'a> {
    along: [f64; 2],
    width: f64,
    track: f64,
    motion: &'a WindowPanelMotion,
}

impl PanelSpan<'_> {
    fn hinge(&self, hinge: Hinge) -> [f64; 2] {
        let along = match hinge {
            Hinge::Start => self.along[0],
            Hinge::End => self.along[1],
        };
        [along, self.track]
    }

    fn travel_arrow(&self, direction: Hinge, opening_half_depth: f64) -> [[[f64; 2]; 2]; 3] {
        let sign = match direction {
            Hinge::Start => -1.,
            Hinge::End => 1.,
        };
        let mid = self.along[0].midpoint(self.along[1]);
        let across = opening_half_depth * 1.65;
        let head = (self.width * 0.13).min(opening_half_depth * 0.72);
        let tail = [mid - sign * self.width * 0.25, across];
        let tip = [mid + sign * self.width * 0.25, across];
        let wing = tip[0] - sign * head;
        [
            [tail, tip],
            [tip, [wing, across - head * 0.65]],
            [tip, [wing, across + head * 0.65]],
        ]
    }
}

fn panel_spans(
    panels: &[WindowPanel],
    opening_half_depth: f64,
) -> impl Iterator<Item = PanelSpan<'_>> {
    panels
        .iter()
        .enumerate()
        .scan(0., move |start, (i, panel)| {
            let end = *start + panel.width_mm;
            let across = match panel.motion {
                WindowPanelMotion::Hinged { .. } => 0.,
                WindowPanelMotion::Sliding { .. } => {
                    let track = opening_half_depth * 0.4;
                    if i % 2 == 0 { -track } else { track }
                }
            };
            let span = PanelSpan {
                along: [*start, end],
                width: panel.width_mm,
                track: across,
                motion: &panel.motion,
            };
            *start = end;
            Some(span)
        })
}

/// Configured window plan in local millimeters. The panels run in type order
/// from the left jamb at x = 0. The wall center is y = 0 and hinges swing
/// toward positive y. Unfinished drafts return an empty symbol.
pub fn window_panel_plan_symbols(panels: &[WindowPanel], wall_thickness_mm: f64) -> PlanSymbols {
    let mut out = PlanSymbols::default();
    let Ok(width) = WindowPanel::total_width_mm(panels) else {
        return out;
    };
    if !wall_thickness_mm.is_finite() || wall_thickness_mm <= 0. {
        return out;
    }
    let depth = wall_thickness_mm / 6.;
    for across in [-depth, depth] {
        out.lines.push([[0., across], [width, across]]);
    }
    out.lines.push([[width, -depth], [width, depth]]);
    for span in panel_spans(panels, depth) {
        let [a, b] = span.along;
        out.lines.push([[a, -depth], [a, depth]]);
        out.lines.push([[a, span.track], [b, span.track]]);
        match *span.motion {
            WindowPanelMotion::Hinged { hinge } => {
                let pivot = span.hinge(hinge);
                let free = [pivot[0], pivot[1] + span.width];
                out.lines.push([pivot, free]);
                let [start, end] = match hinge {
                    Hinge::Start => [0., FRAC_PI_2],
                    Hinge::End => [FRAC_PI_2, PI],
                };
                out.arcs.push((pivot, span.width, start, end));
            }
            WindowPanelMotion::Sliding { direction } => {
                out.lines.extend(span.travel_arrow(direction, depth));
            }
        }
    }
    out
}

fn oriented_piece(
    role: OpeningPieceRole,
    origin: [f64; 2],
    u: [f64; 2],
    along: [f64; 2],
    across: [f64; 2],
    up: [f64; 2],
) -> OpeningPiece {
    OpeningPiece {
        role,
        corners: std::array::from_fn(|i| {
            let (a, c) = (along[i & 1], across[(i >> 1) & 1]);
            [
                origin[0] + u[0] * a - u[1] * c,
                origin[1] + u[1] * a + u[0] * c,
                up[(i >> 2) & 1],
            ]
        }),
    }
}

/// A travel arrow stroke in the local elevation (x, z).
fn motion_piece(
    [[x, z], [end_x, end_z]]: [[f64; 2]; 2],
    depth: [f64; 2],
    half_width: f64,
) -> OpeningPiece {
    let (dx, dz) = (end_x - x, end_z - z);
    let len = dx.portable_hypot(dz);
    let (ux, uz) = (dx / len, dz / len);
    OpeningPiece {
        role: OpeningPieceRole::Motion,
        corners: std::array::from_fn(|i| {
            let d = [0., len][i & 1];
            let stroke = [-half_width, half_width][(i >> 2) & 1];
            [
                x + ux * d - uz * stroke,
                depth[(i >> 1) & 1],
                z + uz * d + ux * stroke,
            ]
        }),
    }
}

fn window_sashes(
    panels: &[WindowPanel],
    opening_half_depth: f64,
    outer_frame: f64,
    height: f64,
) -> Vec<OpeningPiece> {
    let mut pieces = vec![];
    let bottom = outer_frame;
    let top = height - outer_frame;
    for span in panel_spans(panels, opening_half_depth) {
        let half_depth = (opening_half_depth * 0.45).min(12.);
        let (origin, u, across) = match *span.motion {
            WindowPanelMotion::Hinged { hinge } => {
                let depth = match hinge {
                    Hinge::Start => [-2. * half_depth, 0.],
                    Hinge::End => [0., 2. * half_depth],
                };
                (span.hinge(hinge), [0., 1.], depth)
            }
            WindowPanelMotion::Sliding { .. } => (
                [span.along[0], span.track],
                [1., 0.],
                [-half_depth, half_depth],
            ),
        };
        let stile = 28_f64.min(span.width / 6.).min((top - bottom) / 6.);
        let glazing_mid = across[0].midpoint(across[1]);
        let glass_half = half_depth.min(GLAZING_MM / 2.);
        let center = [stile, span.width - stile];
        let glazing_depth = [glazing_mid - glass_half, glazing_mid + glass_half];
        for (along, up) in [
            ([0., stile], [bottom, top]),
            ([span.width - stile, span.width], [bottom, top]),
            (center, [bottom, bottom + stile]),
            (center, [top - stile, top]),
        ] {
            pieces.push(oriented_piece(
                OpeningPieceRole::Frame,
                origin,
                u,
                along,
                across,
                up,
            ));
        }
        pieces.push(oriented_piece(
            OpeningPieceRole::Glazing,
            origin,
            u,
            center,
            glazing_depth,
            [bottom + stile, top - stile],
        ));
        if let WindowPanelMotion::Sliding { direction } = *span.motion {
            let z = (top - bottom).mul_add(0.65, bottom);
            let half_stroke = 4_f64.min(span.width / 32.).min((top - bottom) / 32.);
            for [from, to] in span.travel_arrow(direction, opening_half_depth) {
                pieces.push(motion_piece(
                    [[from[0], z], [to[0], z + to[1] - from[1]]],
                    [from[1] - half_stroke, from[1] + half_stroke],
                    half_stroke,
                ));
            }
        }
    }
    pieces
}

impl ResolvedWall {
    /// The display elements of every door and window, in source order.
    pub fn opening_elements(&self, plan: &WallPlan) -> Vec<OpeningElement> {
        self.openings
            .iter()
            .filter_map(|o| self.opening_element(plan, o))
            .collect()
    }
    fn opening_element(&self, plan: &WallPlan, o: &ResolvedOpening) -> Option<OpeningElement> {
        let seg = *plan.segments.get(o.segment)?;
        let base = self.base_z_mm;
        let world = |[a, c, z]: [f64; 3]| {
            [
                seg.start[0] + seg.direction[0] * a + seg.normal[0] * c,
                seg.start[1] + seg.direction[1] * a + seg.normal[1] * c,
                base + z,
            ]
        };
        let piece = |role, along: [f64; 2], across: [f64; 2], up: [f64; 2]| OpeningPiece {
            role,
            corners: std::array::from_fn(|i| {
                world([along[i & 1], across[(i >> 1) & 1], up[(i >> 2) & 1]])
            }),
        };
        let (a, b) = (o.offset_mm, o.offset_mm + o.width_mm);
        let (s, h) = (o.sill_mm, o.sill_mm + o.height_mm);
        let f = OPENING_FRAME_MM.min(o.width_mm / 6.).min(o.height_mm / 6.);
        if f.is_nan() || f <= 0. {
            return None;
        }
        let (right, left) = (plan.right_mm, plan.left_mm);
        let mut pieces = vec![];
        match &o.kind {
            OpeningKind::Door { hinge, swing } => {
                // The frame lines the jambs and head through the wall.
                let across = [right, left];
                pieces.push(piece(OpeningPieceRole::Frame, [a, a + f], across, [s, h]));
                pieces.push(piece(OpeningPieceRole::Frame, [b - f, b], across, [s, h]));
                pieces.push(piece(
                    OpeningPieceRole::Frame,
                    [a + f, b - f],
                    across,
                    [h - f, h],
                ));
                // The leaf stands open a quarter turn on the swing face from
                // the hinge jamb, as long as the plan leaf line.
                let t = DOOR_LEAF_MM.min(o.width_mm / 4.);
                let along = match hinge {
                    Hinge::Start => [a, a + t],
                    Hinge::End => [b - t, b],
                };
                let across = match swing {
                    Swing::Left => [left, left + o.width_mm],
                    Swing::Right => [right - o.width_mm, right],
                };
                pieces.push(piece(OpeningPieceRole::Leaf, along, across, [s, h - f]));
            }
            OpeningKind::TrackDoor { style } => {
                let mid = left.midpoint(right);
                pieces = track::track_door_pieces(*style, o.width_mm, o.height_mm, left - right);
                for part in &mut pieces {
                    part.corners = part.corners.map(|[x, y, z]| world([a + x, mid + y, s + z]));
                }
            }
            OpeningKind::Window | OpeningKind::PanelWindow { .. } => {
                // The frame sits between the two plan pane lines.
                let mid = (left + right) / 2.;
                let gap = (left - right).abs() / 6.;
                let across = [mid - gap, mid + gap];
                pieces.push(piece(OpeningPieceRole::Frame, [a, a + f], across, [s, h]));
                pieces.push(piece(OpeningPieceRole::Frame, [b - f, b], across, [s, h]));
                pieces.push(piece(
                    OpeningPieceRole::Frame,
                    [a + f, b - f],
                    across,
                    [h - f, h],
                ));
                pieces.push(piece(
                    OpeningPieceRole::Frame,
                    [a + f, b - f],
                    across,
                    [s, s + f],
                ));
                if let OpeningKind::PanelWindow { panels } = &o.kind {
                    pieces.extend(window_sashes(panels, gap, f, o.height_mm).into_iter().map(
                        |mut sash| {
                            sash.corners =
                                sash.corners.map(|[x, y, z]| world([a + x, mid + y, s + z]));
                            sash
                        },
                    ));
                } else {
                    let g = GLAZING_MM.min(gap) / 2.;
                    pieces.push(piece(
                        OpeningPieceRole::Glazing,
                        [a + f, b - f],
                        [mid - g, mid + g],
                        [s + f, h - f],
                    ));
                }
            }
        }
        Some(OpeningElement {
            opening: o.id,
            kind: o.kind.clone(),
            pieces,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::wall::Justification;
    use super::*;

    fn wall(points: &[[f64; 2]], openings: Vec<ResolvedOpening>) -> ResolvedWall {
        ResolvedWall {
            tilt_deg: 0.,
            junctions: vec![],
            layers: None,
            points: points.to_vec(),
            closed: false,
            base_z_mm: 100.,
            thickness_mm: 200.,
            height_mm: 2500.,
            justification: Justification::Center,
            openings,
            cutouts: vec![],
        }
    }
    fn door(hinge: Hinge, swing: Swing) -> ResolvedOpening {
        ResolvedOpening {
            id: EntityId::new(),
            kind: OpeningKind::Door { hinge, swing },
            segment: 0,
            offset_mm: 1000.,
            width_mm: 900.,
            height_mm: 2100.,
            sill_mm: 0.,
        }
    }
    fn bounds(p: &OpeningPiece) -> ([f64; 3], [f64; 3]) {
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        for c in p.corners {
            for i in 0..3 {
                lo[i] = lo[i].min(c[i]);
                hi[i] = hi[i].max(c[i]);
            }
        }
        (lo, hi)
    }
    fn close(a: [f64; 2], b: [f64; 2]) -> bool {
        (a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9
    }

    #[test]
    fn track_door_plans_and_display_share_tracks_on_a_rotated_wall() {
        use super::super::wall::TrackDoorStyle::*;
        let mut plans = vec![];
        for style in [
            SlideStart,
            SlideEnd,
            BiParting,
            Bypass,
            RollerInside,
            RollerOutside,
            Sectional,
        ] {
            let opening = ResolvedOpening {
                id: EntityId::new(),
                kind: OpeningKind::TrackDoor { style },
                segment: 0,
                offset_mm: 3000.,
                width_mm: 2500.,
                height_mm: 2100.,
                sill_mm: 0.,
            };
            let mut w = wall(&[[200., 0.], [200., 9000.]], vec![opening]);
            w.justification = Justification::Left;
            let plan = w.plan().unwrap();
            let cut = w.plan_symbols_at(&plan, Some(1000.));
            assert!(cut.arcs.is_empty());
            assert!(!plans.contains(&cut), "indistinct symbol for {style:?}");
            let elements = w.opening_elements(&plan);
            let pieces = &elements[0].pieces;
            assert!(pieces.iter().any(|p| p.role == OpeningPieceRole::Motion));
            for p in pieces {
                let (lo, hi) = bounds(p);
                assert!(
                    (0..3).all(|axis| lo[axis] < hi[axis]),
                    "degenerate {style:?} {p:?}"
                );
            }
            // Each dashed overhead footprint is an actual rail or housing.
            for [start, end] in &cut.overhead {
                assert!(pieces.iter().any(|piece| {
                    let has = |p| piece.corners.iter().any(|[x, y, _]| close([*x, *y], p));
                    piece.role == OpeningPieceRole::Frame && has(*start) && has(*end)
                }));
            }
            let leaves: Vec<_> = pieces
                .iter()
                .filter(|p| p.role == OpeningPieceRole::Leaf)
                .map(bounds)
                .collect();
            let glazing = pieces.iter().any(|p| p.role == OpeningPieceRole::Glazing);
            assert_eq!(glazing, style == Sectional);
            match style {
                SlideStart | SlideEnd => assert_eq!(leaves.len(), 1),
                BiParting => assert_eq!(leaves[0].1[1], leaves[1].0[1]),
                Bypass => {
                    assert!(leaves[0].1[1] > leaves[1].0[1]);
                    assert!(leaves[0].1[0] < leaves[1].0[0]);
                }
                RollerInside | RollerOutside => {
                    assert!(leaves.len() > 20);
                    let wall_face = if style == RollerInside {
                        plan.left_mm
                    } else {
                        plan.right_mm
                    };
                    assert!(leaves.iter().all(|(lo, hi)| if style == RollerInside {
                        hi[0] < 200. - wall_face
                    } else {
                        lo[0] > 200. - wall_face
                    }));
                }
                Sectional => {
                    assert_eq!(cut.overhead.len(), 8);
                    let reach = cut
                        .overhead
                        .iter()
                        .flatten()
                        .map(|p| 200. - p[0] - plan.left_mm)
                        .fold(0., f64::max);
                    assert_eq!(reach, 2100.);
                }
            }
            plans.push(cut);
            let above = w.plan_symbols_at(&plan, Some(2200.));
            assert!(above.lines.is_empty());
            assert_eq!(above.overhead.len(), 4);
        }
    }

    #[test]
    fn track_door_picker_travel_and_invalid_drafts() {
        use super::super::wall::TrackDoorStyle::*;
        for (style, expected) in [
            (SlideStart, vec![-1.]),
            (SlideEnd, vec![1.]),
            (BiParting, vec![-1., 1.]),
            (Bypass, vec![1., -1.]),
        ] {
            let plan = track_door_plan_symbols(style, 1800., 200.);
            let directions: Vec<_> = plan.lines[8..]
                .as_chunks::<7>()
                .0
                .iter()
                .map(|leaf| (leaf[4][1][0] - leaf[4][0][0]).signum())
                .collect();
            assert_eq!(directions, expected);
        }
        for invalid in [0., -1., f64::NAN, f64::INFINITY] {
            assert_eq!(
                track_door_plan_symbols(Bypass, invalid, 100.),
                PlanSymbols::default()
            );
            assert_eq!(
                track_door_plan_symbols(Sectional, 900., invalid),
                PlanSymbols::default()
            );
        }
    }

    #[test]
    fn door_frame_lines_the_opening_and_the_leaf_stands_on_the_plan_leaf_line() {
        for (hinge, swing) in [
            (Hinge::Start, Swing::Left),
            (Hinge::End, Swing::Left),
            (Hinge::Start, Swing::Right),
            (Hinge::End, Swing::Right),
        ] {
            // A wall running along +Y, so along/across are not world X/Y.
            let w = wall(&[[0., 0.], [0., 6000.]], vec![door(hinge, swing)]);
            let plan = w.plan().unwrap();
            let elements = w.opening_elements(&plan);
            assert_eq!(elements.len(), 1);
            let e = &elements[0];
            assert_eq!(e.opening, w.openings[0].id);
            let frames: Vec<_> = e
                .pieces
                .iter()
                .filter(|p| p.role == OpeningPieceRole::Frame)
                .map(bounds)
                .collect();
            assert_eq!(frames.len(), 3);
            // Jambs and head stay inside the cut: y 1000–1900, through the
            // 200 mm wall (x −100…100), z 100…2200 above the wall base.
            for (lo, hi) in &frames {
                assert!(lo[0] >= -100. - 1e-9 && hi[0] <= 100. + 1e-9);
                assert!(lo[1] >= 1000. - 1e-9 && hi[1] <= 1900. + 1e-9);
                assert!(lo[2] >= 100. - 1e-9 && hi[2] <= 2200. + 1e-9);
            }
            assert!(frames.iter().any(|(_, hi)| (hi[2] - 2200.).abs() < 1e-9));
            let leaf = e
                .pieces
                .iter()
                .find(|p| p.role == OpeningPieceRole::Leaf)
                .unwrap();
            let (lo, hi) = bounds(leaf);
            assert!((lo[2] - 100.).abs() < 1e-9 && (hi[2] - 2150.).abs() < 1e-9);
            // The plan leaf line runs from the hinge on the swing face to the
            // open end; the 3D leaf has an edge on exactly that line.
            let line = w.plan_symbols(&plan).lines[0];
            let edges: Vec<[[f64; 2]; 2]> = (0..8)
                .flat_map(|i| (0..8).map(move |j| (i, j)))
                .filter(|(i, j)| i < j && (i ^ j) == 2 && i & 4 == 0)
                .map(|(i, j)| {
                    let p = |k: usize| [leaf.corners[k][0], leaf.corners[k][1]];
                    [p(i), p(j)]
                })
                .collect();
            assert!(
                edges
                    .iter()
                    .any(|[p, q]| (close(*p, line[0]) && close(*q, line[1]))
                        || (close(*p, line[1]) && close(*q, line[0]))),
                "{hinge:?} {swing:?}: leaf {edges:?} vs plan {line:?}"
            );
        }
    }

    fn configured_window(motions: [WindowPanelMotion; 2]) -> ResolvedOpening {
        ResolvedOpening {
            id: EntityId::new(),
            kind: OpeningKind::PanelWindow {
                panels: [450., 900.]
                    .into_iter()
                    .zip(motions)
                    .map(|(width_mm, motion)| WindowPanel { width_mm, motion })
                    .collect(),
            },
            segment: 0,
            offset_mm: 1000.,
            width_mm: 1350.,
            height_mm: 1200.,
            sill_mm: 900.,
        }
    }

    #[test]
    fn hinged_panels_use_exact_opposite_pivots_and_unequal_widths_in_both_views() {
        let w = wall(
            &[[20., 80.], [20., 6080.]],
            vec![configured_window([
                WindowPanelMotion::Hinged {
                    hinge: Hinge::Start,
                },
                WindowPanelMotion::Hinged { hinge: Hinge::End },
            ])],
        );
        let plan = w.plan().unwrap();
        let symbols = w.plan_symbols_at(&plan, Some(1300.));
        assert_eq!(
            symbols.arcs,
            vec![
                ([20., 1080.], 450., FRAC_PI_2, PI),
                ([20., 2430.], 900., PI, FRAC_PI_2 * 3.),
            ]
        );
        assert!(symbols.lines.contains(&[[20., 1080.], [-430., 1080.]]));
        assert!(symbols.lines.contains(&[[20., 2430.], [-880., 2430.]]));
        let hidden = w.plan_symbols_at(&plan, Some(2100.));
        assert!(hidden.lines.is_empty() && hidden.arcs.is_empty());
        assert_eq!(hidden.overhead.len(), 4);

        let elements = w.opening_elements(&plan);
        let glass: Vec<_> = elements[0]
            .pieces
            .iter()
            .filter(|p| p.role == OpeningPieceRole::Glazing)
            .map(bounds)
            .collect();
        let [(narrow_min, narrow_max), (wide_min, wide_max)] = glass.as_slice() else {
            panic!("each sash needs its own glazing");
        };
        assert_eq!(
            (*narrow_min, *narrow_max),
            ([-402., 1088., 1078.], [-8., 1096., 2122.])
        );
        assert_eq!(
            (*wide_min, *wide_max),
            ([-852., 2414., 1078.], [-8., 2422., 2122.])
        );
    }

    #[test]
    fn sliding_panels_show_horizontal_travel_and_individual_glazing_on_separate_tracks() {
        let w = wall(
            &[[0., 0.], [6000., 0.]],
            vec![configured_window([
                WindowPanelMotion::Sliding {
                    direction: Hinge::Start,
                },
                WindowPanelMotion::Sliding {
                    direction: Hinge::End,
                },
            ])],
        );
        let plan = w.plan().unwrap();
        let symbols = w.plan_symbols(&plan);
        assert!(symbols.arcs.is_empty());
        let arrows: Vec<_> = symbols
            .lines
            .iter()
            .filter(|[[_, y1], [_, y2]]| y1 == y2 && *y1 > 40.)
            .map(|[[x1, _], [x2, _]]| [*x1, *x2])
            .collect();
        assert_eq!(arrows, [[1337.5, 1112.5], [1675., 2125.]]);

        let elements = w.opening_elements(&plan);
        let drift: Vec<_> = elements[0]
            .pieces
            .iter()
            .filter(|p| p.role == OpeningPieceRole::Motion)
            .map(bounds)
            .collect();
        assert_eq!(drift.len(), 6);
        for ((lo, hi), [x1, x2]) in [drift[0], drift[3]].into_iter().zip(arrows) {
            assert_eq!([lo[0], hi[0]], [x1.min(x2), x1.max(x2)]);
            assert!(lo[1] > 45.);
            assert!(lo[2] > 1000. && hi[2] < 2200.);
        }
        let glass: Vec<_> = elements[0]
            .pieces
            .iter()
            .filter(|p| p.role == OpeningPieceRole::Glazing)
            .map(bounds)
            .collect();
        assert_eq!(glass.len(), 2);
        assert_eq!([glass[0].0[0], glass[0].1[0]], [1028., 1422.]);
        assert_eq!([glass[1].0[0], glass[1].1[0]], [1478., 2322.]);
        assert!(glass[0].1[1] < glass[1].0[1]);
    }

    #[test]
    fn window_frame_and_glazing_sit_between_the_plan_pane_lines() {
        let window = ResolvedOpening {
            id: EntityId::new(),
            kind: OpeningKind::Window,
            segment: 0,
            offset_mm: 2000.,
            width_mm: 1200.,
            height_mm: 1200.,
            sill_mm: 900.,
        };
        let w = wall(&[[0., 0.], [6000., 0.]], vec![window]);
        let plan = w.plan().unwrap();
        let e = &w.opening_elements(&plan)[0];
        assert_eq!(e.kind, OpeningKind::Window);
        let roles: Vec<_> = e.pieces.iter().map(|p| p.role).collect();
        assert_eq!(
            roles,
            vec![
                OpeningPieceRole::Frame,
                OpeningPieceRole::Frame,
                OpeningPieceRole::Frame,
                OpeningPieceRole::Frame,
                OpeningPieceRole::Glazing,
            ]
        );
        // The plan draws the panes at y = ±33.3 (a sixth of 200 mm).
        let panes: Vec<f64> = w.plan_symbols(&plan).lines[..2]
            .iter()
            .map(|l| l[0][1])
            .collect();
        for p in e.pieces.iter().map(bounds) {
            let (lo, hi) = p;
            assert!(lo[0] >= 2000. - 1e-9 && hi[0] <= 3200. + 1e-9);
            assert!(lo[1] >= panes[0].min(panes[1]) - 1e-9);
            assert!(hi[1] <= panes[0].max(panes[1]) + 1e-9);
            assert!(lo[2] >= 1000. - 1e-9 && hi[2] <= 2200. + 1e-9);
        }
        let (lo, hi) = bounds(&e.pieces[4]);
        assert!((hi[1] - lo[1] - GLAZING_MM).abs() < 1e-9);
        assert!((lo[0] - 2050.).abs() < 1e-9 && (hi[0] - 3150.).abs() < 1e-9);
        assert!((lo[2] - 1050.).abs() < 1e-9 && (hi[2] - 2150.).abs() < 1e-9);
    }
}
