//! Plan outline editor shared by the Wall and Floor slab forms.
//!
//! A wall path or slab outline is a list of corners on a horizontal plane.
//! Each corner keeps exact Inspector fields (literal millimeters or
//! `=$parameter` expressions). In the viewport the user draws corners with
//! snapping, closes the outline on its first corner, picks a corner or
//! segment and moves it with live segment dimensions. Painting never edits
//! the document; the form commits only on Apply, so Cancel keeps the source.
use super::{TerminationViewport, dimension::DimensionField, value_entry::format_number};
use crate::egui;
use multicad_core::{
    commands::{PreparationSnapshot, Session},
    constraint_sketch::Dimension,
    document::{Document, EntityId},
    model::{self, length},
    parameters::{EvaluatedParameters, Unit},
    sketch::Frame,
};
use multicad_precision::PortableMath as _;
#[path = "outline_guides.rs"]
mod guides;
#[path = "outline_inline.rs"]
mod inline;
pub(super) use guides::WallSnapTargets;
#[cfg(test)]
pub(crate) use inline::SegmentField;

/// What the outline becomes. A wall path may stay open; a slab outline is
/// always a closed polygon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum OutlineKind {
    WallPath,
    SitePath,
    FencePath,
    SlabOutline,
    RoofOutline,
}
impl OutlineKind {
    fn always_closed(self) -> bool {
        matches!(self, Self::RoofOutline | Self::SlabOutline)
    }
}
fn corner_limit(kind: OutlineKind) -> usize {
    match kind {
        OutlineKind::WallPath | OutlineKind::SitePath => model::MAX_WALL_POINTS,
        OutlineKind::FencePath => model::MAX_FENCE_PATH_POINTS,
        OutlineKind::RoofOutline | OutlineKind::SlabOutline => model::MAX_SLAB_POINTS,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Selection {
    Corner(usize),
    /// Segment `i` runs from corner `i` to corner `i + 1` (wrapping when closed).
    Segment(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Idle,
    Drawing,
    Moving(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SnapKind {
    Free,
    Grid,
    Orthogonal,
    Corner,
    Close,
    Plan(crate::sketch_snap::TargetKind),
}
impl SnapKind {
    fn label(self) -> &'static str {
        match self {
            Self::Free => "",
            Self::Grid => "grid",
            Self::Orthogonal => "orthogonal",
            Self::Corner => "corner",
            Self::Close => "close outline",
            Self::Plan(kind) => kind.label(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Snapped {
    pub point: [f64; 2],
    pub kind: SnapKind,
}

/// A geometric problem with an actionable message and where to show it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct OutlineIssue {
    pub message: String,
    pub at: Option<[f64; 2]>,
    pub segments: Vec<usize>,
}

/// A keyboard gesture routed to the outline while it captures the plan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OutlineKey {
    /// Enter: keep the drawn corners and stop drawing.
    Finish,
    /// Escape: discard the draw or move and restore the previous corners.
    Cancel,
    /// Backspace: remove the last corner placed in this draw.
    RemoveLast,
}

/// Accepts or refuses a candidate path (`points`, `closed`) before a click
/// changes the corners, so an invalid segment never replaces a valid path.
pub(super) type PathCheck<'a> = &'a dyn Fn(&[[f64; 2]], bool) -> Result<(), String>;

#[derive(Clone)]
struct Snapshot {
    corners: Vec<[DimensionField; 2]>,
    ids: Vec<EntityId>,
    closed: bool,
}

/// Grid steps offered for snapping, in millimeters (0 = off).
const GRID_STEPS: [f64; 5] = [0., 10., 50., 100., 500.];
/// Pick tolerance for handles and snapping, in screen pixels.
const PICK_PX: f32 = 9.;
/// Angular window for orthogonal snapping.
const ORTHO_DEG: f64 = 8.;

/// The tool-ending right-click over the plan. Local seam until the shared
/// CAD-413 tool lifecycle ("Enter or right-click ends a tool") lands; then
/// this delegates to it.
pub(super) fn tool_end_click(view: &TerminationViewport<'_>) -> bool {
    view.painter.ctx().input(|i| {
        i.pointer.button_clicked(egui::PointerButton::Secondary)
            && i.pointer
                .interact_pos()
                .or(view.pointer)
                .is_some_and(|p| view.rect.contains(p))
    })
}
fn mm(value: f64) -> DimensionField {
    DimensionField::from_dimension(&length(value), "mm").expect("millimeters are a length unit")
}
fn sub(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] - b[0], a[1] - b[1]]
}
fn cross(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}
fn dist(a: [f64; 2], b: [f64; 2]) -> f64 {
    (a[0] - b[0]).portable_hypot(a[1] - b[1])
}
/// Distance from `p` to segment `a`-`b`.
fn segment_distance(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let d = sub(b, a);
    let l2 = d[0] * d[0] + d[1] * d[1];
    if l2 < 1e-12 {
        return dist(p, a);
    }
    let t = (((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / l2).clamp(0., 1.);
    dist(p, [a[0] + d[0] * t, a[1] + d[1] * t])
}
/// The proper crossing point of two segments, excluding shared endpoints.
fn crossing(a: [f64; 2], b: [f64; 2], c: [f64; 2], d: [f64; 2]) -> Option<[f64; 2]> {
    let (r, s) = (sub(b, a), sub(d, c));
    let den = cross(r, s);
    if den.abs() < 1e-12 {
        return None;
    }
    let t = cross(sub(c, a), s) / den;
    let u = cross(sub(c, a), r) / den;
    (t > 1e-9 && t < 1. - 1e-9 && u > 1e-9 && u < 1. - 1e-9)
        .then(|| [a[0] + r[0] * t, a[1] + r[1] * t])
}
fn round_to(v: f64, step: f64) -> f64 {
    if step > 0. {
        (v / step).round() * step
    } else {
        v
    }
}

/// Segment index pairs of an outline with `n` corners.
fn segment_count(n: usize, closed: bool) -> usize {
    match (n, closed) {
        (0 | 1, _) => 0,
        (2, true) => 1,
        (n, true) => n,
        (n, false) => n - 1,
    }
}

/// Geometric checks shown in the viewport and the Inspector before Preview.
/// The native planner stays authoritative; these are early, located hints.
pub(super) fn diagnose(points: &[[f64; 2]], closed: bool, kind: OutlineKind) -> Vec<OutlineIssue> {
    let mut issues = vec![];
    let n = points.len();
    if n > corner_limit(kind) {
        return vec![OutlineIssue {
            message: format!("This path supports at most {} corners", corner_limit(kind)),
            at: None,
            segments: Vec::new(),
        }];
    }
    let needed = match kind {
        OutlineKind::RoofOutline | OutlineKind::SlabOutline => 3,
        OutlineKind::WallPath | OutlineKind::FencePath if closed => 3,
        OutlineKind::WallPath | OutlineKind::FencePath | OutlineKind::SitePath => 2,
    };
    if n < needed {
        issues.push(OutlineIssue {
            message: format!(
                "{} needs at least {needed} corners; draw or add {} more",
                match kind {
                    OutlineKind::SlabOutline => "A slab outline",
                    OutlineKind::RoofOutline => "A roof outline",
                    OutlineKind::WallPath if closed => "A closed room",
                    OutlineKind::WallPath => "A wall path",
                    OutlineKind::SitePath => "A route",
                    OutlineKind::FencePath => "A fence run",
                },
                needed - n
            ),
            at: points.last().copied(),
            segments: vec![],
        });
        return issues;
    }
    let count = segment_count(n, closed || kind.always_closed());
    let seg = |i: usize| (points[i], points[(i + 1) % n]);
    for i in 0..count {
        let (a, b) = seg(i);
        if dist(a, b) < 1e-3 {
            issues.push(OutlineIssue {
                message: format!(
                    "Segment {} has no length: corners {} and {} coincide; remove one",
                    i + 1,
                    i + 1,
                    (i + 1) % n + 1
                ),
                at: Some(a),
                segments: vec![i],
            });
        }
    }
    for i in 0..count {
        for j in i + 1..count {
            let adjacent = j == i + 1 || (i == 0 && j == count - 1 && count == n);
            let (a, b) = seg(i);
            let (c, d) = seg(j);
            if adjacent {
                // Adjacent segments that fold back onto each other overlap.
                let (u, v) = (sub(b, a), sub(d, c));
                let parallel = cross(u, v).abs() < 1e-9 * dist(a, b).max(1.) * dist(c, d).max(1.);
                if parallel && u[0] * v[0] + u[1] * v[1] < 0. {
                    let corner = if j == i + 1 { j } else { 0 };
                    issues.push(OutlineIssue {
                        message: format!(
                            "The outline doubles back at corner {}; move or remove it",
                            corner + 1
                        ),
                        at: Some(points[corner]),
                        segments: vec![i, j],
                    });
                }
                continue;
            }
            if let Some(at) = crossing(a, b, c, d) {
                issues.push(OutlineIssue {
                    message: format!(
                        "Segments {} and {} cross at ({}, {}) mm; move corner {} or {} so the outline does not cross itself",
                        i + 1,
                        j + 1,
                        format_number(at[0].round()),
                        format_number(at[1].round()),
                        (i + 1) % n + 1,
                        j + 1,
                    ),
                    at: Some(at),
                    segments: vec![i, j],
                });
            }
        }
    }
    if (closed || kind.always_closed()) && issues.is_empty() {
        let area: f64 = (0..n).map(|i| cross(points[i], points[(i + 1) % n])).sum();
        if area.abs() / 2. < 1. {
            issues.push(OutlineIssue {
                message: "The closed outline has no area; spread the corners apart".into(),
                at: points.first().copied(),
                segments: vec![],
            });
        }
    }
    issues
}

/// Plan points excluding the feature being edited. Face corners let floor
/// outlines snap inside rooms. Wall path midpoints are used when drawing walls.
#[derive(Default)]
pub(super) struct PlanTargets {
    pub corners: Vec<[f64; 2]>,
    wall_midpoints: Vec<[f64; 2]>,
}

pub(super) fn plan_targets(document: &Document, exclude: Option<EntityId>) -> PlanTargets {
    let Ok(parameters) = multicad_core::parameters::evaluate(document) else {
        return PlanTargets::default();
    };
    let mut targets = PlanTargets::default();
    for entity in model::walls(document) {
        if Some(entity.id) == exclude {
            continue;
        }
        if let Some(resolved) = model::read_wall(document, entity.id)
            .ok()
            .and_then(|w| model::resolve_wall(document, &parameters, &w).ok())
        {
            targets.corners.extend(resolved.points.iter().copied());
            let points = &resolved.points;
            targets.wall_midpoints.extend(
                (0..segment_count(points.len(), resolved.closed))
                    .map(|i| guides::midpoint(points[i], points[(i + 1) % points.len()])),
            );
            if let Ok(plan) = resolved.plan() {
                targets.corners.extend(plan.outer.points.iter().copied());
                for hole in &plan.holes {
                    targets.corners.extend(hole.points.iter().copied());
                }
            }
        }
    }
    for entity in model::slabs(document) {
        if Some(entity.id) == exclude {
            continue;
        }
        if let Some(resolved) = model::read_slab(document, entity.id)
            .ok()
            .and_then(|s| model::resolve_slab(document, &parameters, &s).ok())
        {
            targets.corners.extend(resolved.outline.iter().copied());
        }
    }
    for e in model::paved_paths(document) {
        if Some(e.id) != exclude
            && matches!(
                e.data,
                multicad_core::document::EntityData::Feature {
                    suppressed: false,
                    ..
                }
            )
            && let Ok(p) = model::read_paving(document, e.id)
                .and_then(|path| path.resolve(document, &parameters))
        {
            targets.corners.extend(p.route);
            targets.corners.extend(p.outline);
        }
    }
    targets
}

pub(super) struct OutlineEditor {
    kind: OutlineKind,
    corners: Vec<[DimensionField; 2]>,
    ids: Vec<EntityId>,
    source: Option<PreparationSnapshot>,
    closed: bool,
    mode: Mode,
    /// The corners before the current draw or move, restored by Cancel.
    before: Option<Snapshot>,
    selected: Option<Selection>,
    pub grid_mm: f64,
    pub ortho: bool,
    pub snap_corners: bool,
    rect_origin: [DimensionField; 2],
    rect_size: [DimensionField; 2],
    next_length: DimensionField,
    next_angle_deg: f64,
    segment_length: DimensionField,
    paste: String,
    hover: Option<Snapped>,
    /// Why the pending segment under the pointer would be refused.
    hover_refusal: Option<String>,
    /// Corners placed by the current draw (a continued path keeps earlier ones).
    drawn: usize,
    /// A click on empty plan space starts drawing a new path (new walls).
    pub start_on_empty_click: bool,
    /// Offer Length/Angle fields beside the pending segment (walls, CAD-427).
    pub inline_entry: bool,
    /// Drawing is a chain that Enter, Escape or a right-click ends while
    /// keeping its corners (walls, CAD-427); otherwise Escape cancels it.
    pub chain_drawing: bool,
    inline: inline::InlineSegment,
    first_point_entry: crate::point_entry::PlanPointEntry,
    snap_assist: crate::sketch_snap::SnapAssist,
    pub(super) message: Option<String>,
}

impl OutlineEditor {
    pub fn new(kind: OutlineKind, points: &[[Dimension; 2]], closed: bool) -> Result<Self, String> {
        if points.len() > corner_limit(kind) {
            return Err(format!(
                "This path supports at most {} corners",
                corner_limit(kind)
            ));
        }
        let corners = points
            .iter()
            .map(|[x, y]| {
                Ok([
                    DimensionField::from_dimension(x, "mm")?,
                    DimensionField::from_dimension(y, "mm")?,
                ])
            })
            .collect::<Result<Vec<_>, String>>()?;
        Ok(Self {
            kind,
            corners,
            ids: (0..points.len()).map(|_| EntityId::new()).collect(),
            source: None,
            closed: closed || kind.always_closed(),
            mode: Mode::Idle,
            before: None,
            selected: None,
            grid_mm: 10.,
            ortho: true,
            snap_corners: true,
            rect_origin: [mm(0.), mm(0.)],
            rect_size: [mm(4000.), mm(3000.)],
            next_length: mm(1000.),
            next_angle_deg: 0.,
            segment_length: mm(1000.),
            paste: String::new(),
            hover: None,
            hover_refusal: None,
            drawn: 0,
            start_on_empty_click: false,
            inline_entry: false,
            chain_drawing: false,
            inline: Default::default(),
            first_point_entry: Default::default(),
            snap_assist: Default::default(),
            message: None,
        })
    }
    pub fn from_mm(kind: OutlineKind, points: &[[f64; 2]], closed: bool) -> Self {
        let points: Vec<_> = points
            .iter()
            .map(|p| [length(p[0]), length(p[1])])
            .collect();
        Self::new(kind, &points, closed).expect("literal millimeters")
    }
    pub fn closed(&self) -> bool {
        self.closed
    }
    pub fn vertex_ids(&self) -> &[EntityId] {
        &self.ids
    }
    pub fn set_vertex_ids(&mut self, ids: &[EntityId]) -> Result<(), String> {
        if ids.len() != self.corners.len()
            || ids.iter().any(EntityId::is_nil)
            || ids
                .iter()
                .copied()
                .collect::<std::collections::BTreeSet<_>>()
                .len()
                != ids.len()
        {
            return Err("Path vertices need distinct identities matching their corners".into());
        }
        self.ids = ids.to_vec();
        Ok(())
    }
    pub fn sync_source(&mut self, session: &Session) {
        if self
            .source
            .as_ref()
            .is_none_or(|s| s.session().stamp() != session.stamp())
        {
            self.source = Some(session.preparation_snapshot());
        }
    }
    pub fn len(&self) -> usize {
        self.corners.len()
    }
    #[cfg(test)]
    pub fn selected(&self) -> Option<Selection> {
        self.selected
    }
    /// True while viewport clicks belong to this editor (drawing or moving).
    pub fn capturing(&self) -> bool {
        self.mode != Mode::Idle
    }
    pub fn drawing(&self) -> bool {
        self.mode == Mode::Drawing
    }
    /// The authored corners, keeping untouched expressions and units.
    pub fn dimensions(&self, document: &Document) -> Result<Vec<[Dimension; 2]>, String> {
        self.corners
            .iter()
            .enumerate()
            .map(|(i, [x, y])| {
                let f = |field: &DimensionField, axis: &str| {
                    field
                        .resolve(document)
                        .map_err(|e| format!("Corner {} {axis}: {e}", i + 1))
                };
                Ok([f(x, "x")?, f(y, "y")?])
            })
            .collect()
    }
    /// Corner positions in millimeters, with expressions evaluated.
    pub fn positions(&self, document: &Document) -> Result<Vec<[f64; 2]>, String> {
        if let Some(source) = self
            .source
            .as_ref()
            .filter(|s| std::ptr::eq(s.session().document(), document))
        {
            return self.positions_with(document, source.session().parameters());
        }
        let parameters =
            multicad_core::parameters::evaluate(document).map_err(|e| e.to_string())?;
        self.positions_with(document, &parameters)
    }
    fn positions_with(
        &self,
        document: &Document,
        parameters: &EvaluatedParameters,
    ) -> Result<Vec<[f64; 2]>, String> {
        self.dimensions(document)?
            .iter()
            .map(|[x, y]| {
                Ok([
                    x.value_in(Unit::Millimeter, Some(parameters))?,
                    y.value_in(Unit::Millimeter, Some(parameters))?,
                ])
            })
            .collect()
    }
    pub fn issues(&self, document: &Document) -> Vec<OutlineIssue> {
        match self.positions(document) {
            Ok(points) => diagnose(&points, self.closed, self.kind),
            Err(message) => vec![OutlineIssue {
                message,
                at: None,
                segments: vec![],
            }],
        }
    }
    fn snapshot(&self) -> Snapshot {
        Snapshot {
            corners: self.corners.clone(),
            ids: self.ids.clone(),
            closed: self.closed,
        }
    }
    pub(super) fn set_corner(&mut self, index: usize, point: [f64; 2]) {
        self.corners[index][0].set_literal(point[0], "mm");
        self.corners[index][1].set_literal(point[1], "mm");
    }
    /// Replace every corner with literal millimeters.
    pub(super) fn command_path(&mut self, points: &[[f64; 2]], closed: bool) -> Result<(), String> {
        if self.kind == OutlineKind::SitePath && closed {
            return Err("Use an open route".into());
        }
        let closed = closed || self.kind.always_closed();
        if let Some(issue) = diagnose(points, closed, self.kind).first() {
            return Err(issue.message.clone());
        }
        self.set_points(points, closed);
        self.finish();
        self.message = None;
        self.snap_assist.clear();
        Ok(())
    }
    pub fn set_points(&mut self, points: &[[f64; 2]], closed: bool) {
        if points.len() > corner_limit(self.kind) {
            self.message = Some(format!(
                "This path supports at most {} corners",
                corner_limit(self.kind)
            ));
            return;
        }
        self.corners = points.iter().map(|p| [mm(p[0]), mm(p[1])]).collect();
        self.ids = (0..points.len()).map(|_| EntityId::new()).collect();
        self.closed = closed || self.kind.always_closed();
        self.selected = None;
    }
    /// Replace the corners with authored dimensions (for example a wall path
    /// with parameter expressions reused as a floor outline).
    pub fn set_dimensions(
        &mut self,
        points: &[[Dimension; 2]],
        closed: bool,
    ) -> Result<(), String> {
        let replaced = Self::new(self.kind, points, closed)?;
        self.corners = replaced.corners;
        self.ids = replaced.ids;
        self.closed = replaced.closed;
        self.selected = None;
        Ok(())
    }
    /// Type into one corner field, as the Inspector does.
    #[cfg(test)]
    pub fn set_text(&mut self, corner: usize, axis: usize, text: &str) {
        self.corners[corner][axis].text = text.into();
    }
    /// Start drawing a new outline; Cancel restores the current one.
    pub fn start_drawing(&mut self) {
        self.before = Some(self.snapshot());
        self.corners.clear();
        self.ids.clear();
        self.closed = false;
        self.selected = None;
        self.mode = Mode::Drawing;
        self.drawn = 0;
        self.start_on_empty_click = false;
        self.message = None;
        self.clear_inline();
        self.snap_assist.clear();
    }
    /// Keep the current open path and append corners after its last one.
    pub fn continue_drawing(&mut self) {
        if self.closed || self.corners.is_empty() {
            self.message = Some("Only an open path with a first corner can be continued".into());
            return;
        }
        self.before = Some(self.snapshot());
        self.selected = None;
        self.mode = Mode::Drawing;
        self.drawn = 0;
        self.start_on_empty_click = false;
        self.message = None;
        self.clear_inline();
        self.snap_assist.clear();
    }
    /// Finish drawing (slabs always close) and keep the drawn corners. An
    /// open path with fewer than two corners cannot exist, so finishing it
    /// restores the previous corners instead of leaving a partial path.
    pub fn finish(&mut self) {
        if self.mode == Mode::Drawing
            && !self.kind.always_closed()
            && !self.closed
            && self.corners.len() < 2
        {
            self.cancel();
            self.message =
                Some("A path needs at least two corners; the previous path is kept".into());
            return;
        }
        if self.mode == Mode::Drawing && self.kind.always_closed() {
            self.closed = true;
        }
        self.mode = Mode::Idle;
        self.before = None;
        self.hover = None;
        self.hover_refusal = None;
        self.clear_inline();
    }
    /// Remove the last corner placed during this draw. Returns whether the
    /// corners changed.
    pub fn remove_last(&mut self) -> bool {
        if self.mode != Mode::Drawing || self.drawn == 0 {
            return false;
        }
        self.corners.pop();
        self.ids.pop();
        self.drawn -= 1;
        true
    }
    /// Handle Enter, Escape or Backspace while the outline captures the plan.
    /// `None` means the key does not belong to the outline right now.
    pub fn key(&mut self, key: OutlineKey) -> Option<bool> {
        match key {
            OutlineKey::Finish if self.drawing() => {
                self.finish();
                Some(true)
            }
            // A chained wall keeps what was placed: Escape ends the chain.
            OutlineKey::Cancel if self.chain_drawing && self.drawing() => {
                self.finish();
                Some(true)
            }
            OutlineKey::Cancel if self.capturing() => Some(self.cancel()),
            OutlineKey::RemoveLast if self.drawing() => Some(self.remove_last()),
            _ => None,
        }
    }
    /// The path as it would be after a click at the hovered point: the drawn
    /// corners plus the pending segment, or the moved corner in its new place.
    pub fn pending_path(&self, points: &[[f64; 2]]) -> Option<(Vec<[f64; 2]>, bool)> {
        let hover = self.hover?;
        match self.mode {
            Mode::Drawing if hover.kind == SnapKind::Close => Some((points.to_vec(), true)),
            Mode::Drawing => {
                if points.last().is_some_and(|l| dist(*l, hover.point) < 1e-6) {
                    return Some((points.to_vec(), false));
                }
                let mut path = points.to_vec();
                path.push(hover.point);
                Some((path, false))
            }
            Mode::Moving(i) if i < points.len() => {
                let mut path = points.to_vec();
                path[i] = hover.point;
                Some((path, self.closed))
            }
            _ => None,
        }
    }
    /// Why the pending segment under the pointer would be refused, if so.
    #[cfg(test)]
    pub fn hover_refusal(&self) -> Option<&str> {
        self.hover_refusal.as_deref()
    }
    /// Abandon the current draw or move and restore the previous corners.
    /// Returns whether the corners changed back.
    pub fn cancel(&mut self) -> bool {
        self.clear_inline();
        self.mode = Mode::Idle;
        self.hover = None;
        self.hover_refusal = None;
        self.drawn = 0;
        match self.before.take() {
            Some(snapshot) => {
                self.corners = snapshot.corners;
                self.ids = snapshot.ids;
                self.closed = snapshot.closed;
                true
            }
            None => false,
        }
    }
    /// Snap a raw plan point. `tolerance` is the pick radius in millimeters.
    pub fn snap(
        &self,
        raw: [f64; 2],
        points: &[[f64; 2]],
        targets: &[[f64; 2]],
        tolerance: f64,
    ) -> Snapped {
        let moving = match self.mode {
            Mode::Moving(i) => Some(i),
            _ => None,
        };
        if self.kind != OutlineKind::SitePath
            && self.mode == Mode::Drawing
            && points.len() >= 3
            && dist(raw, points[0]) <= tolerance
        {
            return Snapped {
                point: points[0],
                kind: SnapKind::Close,
            };
        }
        if self.snap_corners {
            let own = points
                .iter()
                .enumerate()
                .filter(|(i, _)| Some(*i) != moving)
                .map(|(_, p)| *p);
            if let Some(best) = own
                .chain(targets.iter().copied())
                .filter(|p| dist(raw, *p) <= tolerance)
                .min_by(|a, b| dist(raw, *a).total_cmp(&dist(raw, *b)))
            {
                return Snapped {
                    point: best,
                    kind: SnapKind::Corner,
                };
            }
        }
        // The reference for orthogonal snapping: the previous corner while
        // drawing, or the moved corner's previous neighbour.
        let reference = match self.mode {
            Mode::Drawing => points.last().copied(),
            Mode::Moving(i) if points.len() > 1 => {
                let n = points.len();
                if i > 0 {
                    Some(points[i - 1])
                } else if self.closed {
                    Some(points[n - 1])
                } else {
                    Some(points[1])
                }
            }
            _ => None,
        };
        if self.ortho
            && let Some(r) = reference
        {
            let d = sub(raw, r);
            let angle = d[1].portable_atan2(d[0]).to_degrees().rem_euclid(90.);
            if angle.min(90. - angle) <= ORTHO_DEG && dist(raw, r) > 1e-6 {
                let horizontal = d[0].abs() >= d[1].abs();
                let point = if horizontal {
                    [r[0] + round_to(d[0], self.grid_mm), r[1]]
                } else {
                    [r[0], r[1] + round_to(d[1], self.grid_mm)]
                };
                return Snapped {
                    point,
                    kind: SnapKind::Orthogonal,
                };
            }
        }
        if self.grid_mm > 0. {
            return Snapped {
                point: [
                    round_to(raw[0], self.grid_mm),
                    round_to(raw[1], self.grid_mm),
                ],
                kind: SnapKind::Grid,
            };
        }
        Snapped {
            point: raw,
            kind: SnapKind::Free,
        }
    }
    /// A viewport click at `raw` (plan millimeters). Returns whether the
    /// corners changed.
    #[cfg(test)]
    pub fn click(
        &mut self,
        raw: [f64; 2],
        points: &[[f64; 2]],
        targets: &[[f64; 2]],
        tolerance: f64,
    ) -> bool {
        self.click_checked(raw, points, targets, tolerance, &|_, _| Ok(()))
    }
    /// A viewport click whose resulting path must pass `check`; a refused
    /// click keeps the previous corners and reports why.
    pub fn click_checked(
        &mut self,
        raw: [f64; 2],
        points: &[[f64; 2]],
        targets: &[[f64; 2]],
        tolerance: f64,
        check: PathCheck<'_>,
    ) -> bool {
        let snapped = self.snap(raw, points, targets, tolerance);
        let refused = |path: &[[f64; 2]], closed: bool| {
            let enough = path.len() >= if closed { 3 } else { 2 };
            enough.then(|| check(path, closed).err()).flatten()
        };
        match self.mode {
            Mode::Drawing => self.place_drawn(snapped, points, check),
            Mode::Moving(i) => {
                let mut path = points.to_vec();
                if let Some(p) = path.get_mut(i) {
                    *p = snapped.point;
                }
                if let Some(reason) = refused(&path, self.closed) {
                    self.message = Some(format!("Corner not moved: {reason}"));
                    return false;
                }
                self.set_corner(i, snapped.point);
                self.mode = Mode::Idle;
                self.before = None;
                self.selected = Some(Selection::Corner(i));
                true
            }
            Mode::Idle => {
                if let Some((i, _)) = points
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| dist(raw, **p) <= tolerance)
                    .min_by(|a, b| dist(raw, *a.1).total_cmp(&dist(raw, *b.1)))
                {
                    self.select(Selection::Corner(i), points);
                    self.before = Some(self.snapshot());
                    self.mode = Mode::Moving(i);
                    return false;
                }
                let n = points.len();
                let count = segment_count(n, self.closed);
                let hit = (0..count)
                    .map(|i| (i, segment_distance(raw, points[i], points[(i + 1) % n])))
                    .filter(|(_, d)| *d <= tolerance)
                    .min_by(|a, b| a.1.total_cmp(&b.1));
                match hit {
                    Some((i, _)) => self.select(Selection::Segment(i), points),
                    None if self.start_on_empty_click => {
                        self.start_drawing();
                        let first = self.snap(raw, &[], targets, tolerance);
                        self.corners.push([mm(0.), mm(0.)]);
                        self.ids.push(EntityId::new());
                        self.set_corner(0, first.point);
                        self.drawn = 1;
                        return true;
                    }
                    None => self.selected = None,
                }
                false
            }
        }
    }
    /// Place the next drawn corner at `snapped` if the resulting path passes
    /// `check`; a snap onto the first corner closes the outline.
    fn place_drawn(&mut self, snapped: Snapped, points: &[[f64; 2]], check: PathCheck<'_>) -> bool {
        let refused = |path: &[[f64; 2]], closed: bool| {
            let enough = path.len() >= if closed { 3 } else { 2 };
            enough.then(|| check(path, closed).err()).flatten()
        };
        let candidate = if snapped.kind == SnapKind::Close {
            (points.to_vec(), true)
        } else {
            let mut path = points.to_vec();
            path.push(snapped.point);
            (path, false)
        };
        if let Some(reason) = refused(&candidate.0, candidate.1) {
            self.message = Some(format!("Corner not added: {reason}"));
            return false;
        }
        if snapped.kind == SnapKind::Close {
            self.closed = true;
            self.finish();
            self.message = Some(format!(
                "Outline closed with {} corners",
                self.corners.len()
            ));
            return true;
        }
        if points
            .last()
            .is_some_and(|last| dist(*last, snapped.point) < 1e-6)
        {
            return false;
        }
        if self.corners.len() >= corner_limit(self.kind) {
            self.message = Some(format!(
                "This path supports at most {} corners",
                corner_limit(self.kind)
            ));
            return false;
        }
        self.corners.push(snapped.point.map(mm));
        self.ids.push(EntityId::new());
        self.drawn += 1;
        self.message = None;
        true
    }
    pub fn select(&mut self, selection: Selection, points: &[[f64; 2]]) {
        if let Selection::Segment(i) = selection
            && let Some(l) = self.segment_lengths(points).get(i)
        {
            self.segment_length.set_literal(l.round(), "mm");
        }
        self.selected = Some(selection);
    }
    pub fn segment_lengths(&self, points: &[[f64; 2]]) -> Vec<f64> {
        let n = points.len();
        (0..segment_count(n, self.closed))
            .map(|i| dist(points[i], points[(i + 1) % n]))
            .collect()
    }
    /// Replace the corners with a `width` x `depth` rectangle at `origin`.
    pub fn rectangle(&mut self, origin: [f64; 2], width: f64, depth: f64) -> Result<(), String> {
        if !(width > 0. && depth > 0. && width.is_finite() && depth.is_finite()) {
            return Err("Rectangle width and depth must be positive".into());
        }
        let [x, y] = origin;
        self.set_points(
            &[
                [x, y],
                [x + width, y],
                [x + width, y + depth],
                [x, y + depth],
            ],
            true,
        );
        Ok(())
    }
    /// Set segment `i` to `value` mm by moving its end corner along it.
    pub fn set_segment_length(
        &mut self,
        i: usize,
        value: f64,
        points: &[[f64; 2]],
    ) -> Result<(), String> {
        let n = points.len();
        if i >= segment_count(n, self.closed) {
            return Err(format!("Segment {} does not exist", i + 1));
        }
        if !(value > 0. && value.is_finite()) {
            return Err("Segment length must be positive".into());
        }
        let (a, b) = (points[i], points[(i + 1) % n]);
        let l = dist(a, b);
        if l < 1e-6 {
            return Err(format!(
                "Segment {} has no direction; move a corner first",
                i + 1
            ));
        }
        let end = [
            a[0] + (b[0] - a[0]) / l * value,
            a[1] + (b[1] - a[1]) / l * value,
        ];
        self.set_corner((i + 1) % n, end);
        Ok(())
    }
    /// Append a corner at `distance` mm and `angle_deg` from the last one.
    pub fn add_by_length(
        &mut self,
        distance: f64,
        angle_deg: f64,
        points: &[[f64; 2]],
    ) -> Result<(), String> {
        let last = *points
            .last()
            .ok_or("Click the first corner in the viewport first")?;
        if !(distance > 0. && distance.is_finite()) {
            return Err("Segment length must be positive".into());
        }
        let (s, c) = angle_deg.to_radians().portable_sin_cos();
        if self.corners.len() >= corner_limit(self.kind) {
            return Err(format!(
                "This path supports at most {} corners",
                corner_limit(self.kind)
            ));
        }
        self.corners.push([mm(0.), mm(0.)]);
        self.ids.push(EntityId::new());
        let i = self.corners.len() - 1;
        self.set_corner(i, [last[0] + c * distance, last[1] + s * distance]);
        if self.mode == Mode::Drawing {
            self.drawn += 1;
        }
        Ok(())
    }
    /// Reverse the drawing direction, keeping each corner's identity.
    pub fn reverse(&mut self) {
        self.corners.reverse();
        self.ids.reverse();
        self.selected = None;
    }
    pub fn insert_midpoint(&mut self, segment: usize, points: &[[f64; 2]]) {
        if self.corners.len() >= corner_limit(self.kind) {
            self.message = Some(format!(
                "This path supports at most {} corners",
                corner_limit(self.kind)
            ));
            return;
        }
        let n = points.len();
        if segment >= segment_count(n, self.closed) {
            return;
        }
        let (a, b) = (points[segment], points[(segment + 1) % n]);
        self.corners.insert(segment + 1, [mm(0.), mm(0.)]);
        self.ids.insert(segment + 1, EntityId::new());
        self.set_corner(segment + 1, [(a[0] + b[0]) / 2., (a[1] + b[1]) / 2.]);
        self.selected = Some(Selection::Corner(segment + 1));
    }
    pub fn remove_corner(&mut self, index: usize) {
        if index < self.corners.len() {
            self.corners.remove(index);
            self.ids.remove(index);
            self.selected = None;
        }
    }
    /// Replace the corners from "x, y" lines in millimeters.
    pub fn paste_points(&mut self, text: &str) -> Result<(), String> {
        let points = text
            .lines()
            .filter(|l| !l.trim().is_empty())
            .take(corner_limit(self.kind) + 1)
            .enumerate()
            .map(|(i, line)| {
                let values: Vec<f64> = line
                    .split(',')
                    .map(|v| v.trim().parse::<f64>())
                    .collect::<Result<_, _>>()
                    .map_err(|_| format!("Line {} must be \"x, y\" in millimeters", i + 1))?;
                match values.as_slice() {
                    [x, y] if x.is_finite() && y.is_finite() => Ok([*x, *y]),
                    _ => Err(format!("Line {} must be \"x, y\" in millimeters", i + 1)),
                }
            })
            .collect::<Result<Vec<_>, String>>()?;
        if points.len() > corner_limit(self.kind) {
            return Err(format!(
                "This path supports at most {} corners",
                corner_limit(self.kind)
            ));
        }
        self.set_points(&points, self.closed);
        Ok(())
    }

    pub(super) fn show_snap(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.label(crate::localization::text("Snap"));
            egui::ComboBox::from_id_salt("outline-grid")
                .selected_text(if self.grid_mm > 0. {
                    format!("{} mm grid", format_number(self.grid_mm))
                } else {
                    "No grid".into()
                })
                .show_ui(ui, |ui| {
                    for step in GRID_STEPS {
                        let label = if step > 0. {
                            format!("{} mm grid", format_number(step))
                        } else {
                            "No grid".into()
                        };
                        ui.selectable_value(&mut self.grid_mm, step, label);
                    }
                });
            ui.checkbox(&mut self.ortho, crate::localization::text("Orthogonal"));
            ui.checkbox(&mut self.snap_corners, crate::localization::text("Corners"));
        });
    }

    pub(super) fn snap_route_point(
        &mut self,
        raw: [f64; 2],
        points: &[[f64; 2]],
        targets: &WallSnapTargets,
        pointer: egui::Pos2,
        frame: Frame,
        view: &TerminationViewport<'_>,
    ) -> [f64; 2] {
        let tolerance = (PICK_PX / view.camera.scale.max(1e-6)) as f64;
        let old_mode = std::mem::replace(&mut self.mode, Mode::Drawing);
        let snapped = self.snap(raw, points, &targets.corners, tolerance);
        self.mode = old_mode;
        if self.snap_corners && snapped.kind != SnapKind::Close {
            let assisted = self.snap_wall_drawing(targets, points, raw, pointer, frame, view);
            self.paint_wall_guides(view, frame);
            return assisted.unwrap_or(snapped).point;
        }
        snapped.point
    }

    /// Inspector section. Returns whether the corners changed.
    pub fn show(&mut self, ui: &mut egui::Ui, document: &Document, plane_label: &str) -> bool {
        let mut changed = false;
        let points = self.positions(document).unwrap_or_default();
        ui.label(match self.kind {
            OutlineKind::WallPath => "Wall path",
            OutlineKind::SitePath => crate::localization::text("Route"),
            OutlineKind::FencePath => "Fence path",
            OutlineKind::SlabOutline => "Slab outline",
            OutlineKind::RoofOutline => "Roof outline",
        });
        ui.horizontal_wrapped(|ui| match self.mode {
            Mode::Idle => {
                if ui
                    .button(crate::localization::text("Draw in viewport"))
                    .on_hover_text(crate::localization::text(
                        "Replace the path: click its first corner, then each further corner",
                    ))
                    .clicked()
                {
                    self.start_drawing();
                    changed = true;
                }
                if ui
                    .add_enabled(
                        !self.closed && !self.corners.is_empty(),
                        egui::Button::new(crate::localization::text("Continue path")),
                    )
                    .on_hover_text(crate::localization::text(
                        "Keep this path and click further corners after its last one",
                    ))
                    .on_disabled_hover_text(crate::localization::text(
                        "A closed path has no end to continue from",
                    ))
                    .clicked()
                {
                    self.continue_drawing();
                    changed = true;
                }
            }
            Mode::Drawing => {
                if ui
                    .button(crate::localization::text("Finish"))
                    .on_hover_text(crate::localization::text(
                        "Enter · keep the clicked corners",
                    ))
                    .clicked()
                {
                    self.finish();
                    changed = true;
                }
                if ui
                    .add_enabled(
                        self.drawn > 0,
                        egui::Button::new(crate::localization::text("Remove last corner")),
                    )
                    .on_hover_text(crate::localization::text("Backspace"))
                    .clicked()
                {
                    changed |= self.remove_last();
                }
                if ui
                    .button(crate::localization::text("Cancel drawing"))
                    .on_hover_text(crate::localization::text(
                        "Esc · restore the path from before this drawing",
                    ))
                    .clicked()
                {
                    changed |= self.cancel();
                }
            }
            Mode::Moving(i) => {
                ui.label(crate::localization::localized_format!(
                    "Moving corner {}",
                    "Bewegter Eckpunkt {}",
                    i + 1
                ));
                if ui
                    .button(crate::localization::text("Cancel move"))
                    .on_hover_text(crate::localization::text("Esc"))
                    .clicked()
                {
                    changed |= self.cancel();
                }
            }
        });
        match self.mode {
            Mode::Drawing if self.chain_drawing => {
                ui.small(crate::localization::localized_format!("Click corners on {plane_label}, or type each segment's length beside it (3.5 m, 350cm; Tab for an exact angle) and press Enter. Each segment chains from the last; click the start corner to close the room. Enter, right-click or Esc ends the chain and keeps the placed segments; Backspace removes the last corner.", "Eckpunkte auf {plane_label} anklicken oder die Länge jedes Segments daneben eingeben (3.5 m, 350cm, Tab für einen genauen Winkel) und Enter drücken. Jedes Segment setzt am Ende des vorigen an. Zum Schließen des Raums auf den ersten Eckpunkt klicken. Enter, Rechtsklick oder Esc beendet den Pfad und behält die gesetzten Segmente. Backspace entfernt den letzten Eckpunkt."
                ));
            }
            Mode::Drawing => {
                if self.kind == OutlineKind::SitePath {
                    ui.small(crate::localization::text("Click route points in plan. Enter finishes the route. Backspace removes a point."));
                } else {
                    ui.small(crate::localization::localized_format!("Click corners on {plane_label}; the dashed segment follows the pointer until the next click. Click the first corner to close, Enter to finish an open path, Backspace to remove the last corner, Esc to cancel and keep the previous outline.", "Eckpunkte auf {plane_label} anklicken. Das gestrichelte Segment folgt dem Zeiger bis zum nächsten Klick. Den ersten Eckpunkt anklicken, um die Kontur zu schließen. Enter beendet einen offenen Pfad. Backspace entfernt den letzten Eckpunkt. Esc bricht ab und behält den bisherigen Umriss."
                ));
                }
                ui.vertical(|ui| {
                    let unit = self.next_length.unit().to_owned();
                    crate::numeric_field::NumericField::new(
                        crate::localization::text("Next segment length"),
                        &unit,
                    )
                    .id(ui.make_persistent_id("outline-next-length"))
                    .hint("Value or =$parameter")
                    .show(ui, &mut self.next_length.text);
                    crate::numeric_field::NumericField::new(
                        crate::localization::text("Next segment angle"),
                        "deg",
                    )
                    .id(ui.make_persistent_id("outline-next-angle"))
                    .value(ui, &mut self.next_angle_deg, -360.0..=360.0);
                    if ui
                        .button(crate::localization::text("Add"))
                        .on_hover_text(crate::localization::text(
                            "Append a corner at this length and angle from the last corner",
                        ))
                        .clicked()
                    {
                        let result = self
                            .next_length
                            .resolve(document)
                            .and_then(|d| d.value_in(Unit::Millimeter, None))
                            .and_then(|l| self.add_by_length(l, self.next_angle_deg, &points));
                        match result {
                            Ok(()) => changed = true,
                            Err(e) => self.message = Some(e),
                        }
                    }
                });
            }
            Mode::Moving(_) => {
                ui.small(crate::localization::text("Click the new corner position in the viewport; the neighbouring segment lengths update live."));
            }
            Mode::Idle if self.start_on_empty_click => {
                ui.small(crate::localization::text("Click an empty spot in the viewport to start a new path there, then click each further corner. Click a corner handle to move it, or a segment to edit its length."));
            }
            Mode::Idle => {
                ui.small(crate::localization::text("Click a corner handle in the viewport to move it, or a segment to edit its length. Continue path adds corners after the last one."));
            }
        }
        if self.mode == Mode::Idle && self.kind != OutlineKind::SitePath {
            egui::CollapsingHeader::new(crate::localization::text("Rectangle by dimensions"))
                .id_salt("outline-rectangle")
                .show(ui, |ui| {
                    for (field, label) in self.rect_origin.iter_mut().zip(["Corner x", "Corner y"])
                    {
                        field.show(ui, label, "First corner of the rectangle");
                    }
                    for (field, label) in self.rect_size.iter_mut().zip(["Width (x)", "Depth (y)"])
                    {
                        field.show(ui, label, "Rectangle size along X and Y");
                    }
                    if ui
                        .button(crate::localization::text("Use rectangle"))
                        .clicked()
                    {
                        let value = |f: &DimensionField| {
                            f.resolve(document).and_then(|d| {
                                let parameters = multicad_core::parameters::evaluate(document)
                                    .map_err(|e| e.to_string())?;
                                d.value_in(Unit::Millimeter, Some(&parameters))
                            })
                        };
                        let result = (|| {
                            let origin =
                                [value(&self.rect_origin[0])?, value(&self.rect_origin[1])?];
                            let (w, d) = (value(&self.rect_size[0])?, value(&self.rect_size[1])?);
                            self.rectangle(origin, w, d)
                        })();
                        match result {
                            Ok(()) => changed = true,
                            Err(e) => self.message = Some(e),
                        }
                    }
                });
        }
        self.show_snap(ui);
        let lengths = self.segment_lengths(&points);
        let mut remove = None;
        let mut select = None;
        for i in 0..self.corners.len() {
            if self.kind == OutlineKind::WallPath && self.selected != Some(Selection::Corner(i)) {
                continue;
            }
            ui.push_id(("outline-corner", i), |ui| {
                ui.horizontal(|ui| {
                    let selected = self.selected == Some(Selection::Corner(i));
                    if ui
                        .selectable_label(selected, format!("Corner {}", i + 1))
                        .on_hover_text(crate::localization::text("Select this corner"))
                        .clicked()
                    {
                        select = Some(Selection::Corner(i));
                    }
                    if ui
                        .small_button("×")
                        .on_hover_text(crate::localization::text("Remove this corner"))
                        .clicked()
                    {
                        remove = Some(i);
                    }
                });
                for (field, axis) in self.corners[i].iter_mut().zip(["X", "Y"]) {
                    let unit = field.unit().to_owned();
                    changed |= crate::numeric_field::NumericField::new(axis, &unit)
                        .id(ui.make_persistent_id(("outline-corner-field", axis)))
                        .hint("Value or =$parameter")
                        .show(ui, &mut field.text)
                        .input
                        .changed();
                }
                if let Some(l) = lengths.get(i) {
                    let selected = self.selected == Some(Selection::Segment(i));
                    if ui
                        .selectable_label(
                            selected,
                            format!(
                                "   ↳ segment {}: {} mm",
                                i + 1,
                                format_number((l * 10.).round() / 10.)
                            ),
                        )
                        .clicked()
                    {
                        select = Some(Selection::Segment(i));
                    }
                }
            });
        }
        if let Some(selection) = select {
            self.select(selection, &points);
        }
        if let Some(i) = remove {
            self.remove_corner(i);
            changed = true;
        }
        if let Some(Selection::Segment(i)) = self.selected
            && i < lengths.len()
        {
            ui.vertical(|ui| {
                let unit = self.segment_length.unit().to_owned();
                let label = format!("Segment {} length", i + 1);
                crate::numeric_field::NumericField::new(&label, &unit)
                    .id(ui.make_persistent_id("outline-segment-length"))
                    .show(ui, &mut self.segment_length.text);
                if ui
                    .button(crate::localization::text("Set"))
                    .on_hover_text(crate::localization::text(
                        "Moves the segment's end corner along it",
                    ))
                    .clicked()
                {
                    let result = self
                        .segment_length
                        .resolve(document)
                        .and_then(|d| d.value_in(Unit::Millimeter, None))
                        .and_then(|l| self.set_segment_length(i, l, &points));
                    match result {
                        Ok(()) => changed = true,
                        Err(e) => self.message = Some(e),
                    }
                }
                if ui
                    .button(crate::localization::text("Insert corner"))
                    .on_hover_text(crate::localization::text(
                        "Split the segment at its midpoint",
                    ))
                    .clicked()
                {
                    self.insert_midpoint(i, &points);
                    changed = true;
                }
            });
        }
        if self.kind != OutlineKind::SitePath && !self.kind.always_closed() {
            changed |= ui
                .checkbox(
                    &mut self.closed,
                    if self.kind == OutlineKind::FencePath {
                        "Closed fence run"
                    } else {
                        "Close into a room"
                    },
                )
                .changed();
        }
        for issue in self.issues(document) {
            ui.colored_label(egui::Color32::LIGHT_RED, format!("⚠ {}", issue.message));
        }
        if let Some(message) = &self.message {
            ui.small(message);
        }
        egui::CollapsingHeader::new(crate::localization::text("Paste coordinates"))
            .id_salt("outline-paste")
            .show(ui, |ui| {
                ui.small(crate::localization::text(
                    "x, y in mm, one corner per line. Replaces every corner.",
                ));
                ui.add(
                    egui::TextEdit::multiline(&mut self.paste)
                        .desired_rows(4)
                        .desired_width(ui.available_width()),
                );
                if ui
                    .button(crate::localization::text("Replace corners"))
                    .clicked()
                {
                    let text = self.paste.clone();
                    match self.paste_points(&text) {
                        Ok(()) => changed = true,
                        Err(e) => self.message = Some(e),
                    }
                }
            });
        changed
    }

    /// Draw the outline overlay and route pointer input on the plane at
    /// height `z`. Returns whether the corners changed.
    pub fn viewport(
        &mut self,
        document: &Document,
        view: &TerminationViewport<'_>,
        z: f64,
        targets: &[[f64; 2]],
    ) -> bool {
        self.viewport_checked(document, view, z, targets, None, &|_, _| Ok(()))
    }
    /// [`Self::viewport`] with a geometric check that refuses clicks which
    /// would make the path invalid and marks the pending segment.
    pub fn viewport_checked(
        &mut self,
        document: &Document,
        view: &TerminationViewport<'_>,
        z: f64,
        targets: &[[f64; 2]],
        wall_targets: Option<&WallSnapTargets>,
        check: PathCheck<'_>,
    ) -> bool {
        let Ok(points) = self.positions(document) else {
            return false;
        };
        let frame = Frame {
            origin: [0., 0., z],
            u: [1., 0., 0.],
            v: [0., 1., 0.],
            n: [0., 0., 1.],
        };
        let tolerance = (PICK_PX / view.camera.scale.max(1e-6)) as f64;
        let mut changed = false;
        let ctx = view.painter.ctx();
        let waiting_for_first = self.drawing() && points.is_empty();
        let first = if waiting_for_first {
            self.first_point_entry.show(ctx, view.rect)
        } else {
            self.first_point_entry.reset(ctx);
            None
        };
        // Inline fields take Tab and Enter first and keep Backspace for text editing.
        let inline_editing = self.inline_keyboard(view.painter.ctx());
        let (escape, enter, backspace) = view.painter.ctx().input(|i| {
            (
                i.key_pressed(egui::Key::Escape),
                i.key_pressed(egui::Key::Enter),
                !inline_editing && i.key_pressed(egui::Key::Backspace),
            )
        });
        // A right-click in the plan ends a chained drawing like Enter.
        let end_click = self.chain_drawing && tool_end_click(view);
        for (pressed, key) in [
            (escape, OutlineKey::Cancel),
            (enter || end_click, OutlineKey::Finish),
            (backspace, OutlineKey::RemoveLast),
        ] {
            if pressed && let Some(edited) = self.key(key) {
                changed |= edited;
                break;
            }
        }
        let points = if changed {
            self.positions(document).unwrap_or(points)
        } else {
            points
        };
        let pointer = view.pointer.filter(|p| view.rect.contains(*p));
        let raw = pointer.and_then(|p| view.camera.on_plane(p, view.rect, frame));
        self.hover = raw.map(|r| self.snap(r, &points, targets, tolerance));
        if self.drawing()
            && self.snap_corners
            && let Some(wall_targets) = wall_targets
        {
            if let Some((pointer, raw)) = pointer.zip(raw) {
                let assisted =
                    self.snap_wall_drawing(wall_targets, &points, raw, pointer, frame, view);
                if self.hover.is_none_or(|snap| snap.kind != SnapKind::Close) {
                    self.hover = assisted.or(self.hover);
                }
            } else {
                self.snap_assist.pointer_left();
            }
        } else {
            self.snap_assist.clear();
        }
        let typed = self.typed_hover(document, &points);
        if typed.is_some() {
            self.hover = typed;
        }
        self.hover_refusal = self
            .pending_path(&points)
            .filter(|(path, closed)| path.len() >= if *closed { 3 } else { 2 })
            .and_then(|(path, closed)| check(&path, closed).err());
        if let Some(point) = first {
            changed |= self.place_drawn(
                Snapped {
                    point,
                    kind: SnapKind::Free,
                },
                &points,
                check,
            );
        } else if self.take_inline_commit() {
            changed |= self.commit_typed(document, &points, check);
        } else if view.clicked
            && let Some(r) = raw
        {
            changed |= match self.hover {
                // Place the point already shown by the typed or snapped preview.
                Some(snapped) if self.mode == Mode::Drawing => {
                    let placed = self.place_drawn(snapped, &points, check);
                    if placed && typed.is_some() {
                        self.clear_inline();
                    }
                    placed
                }
                _ => self.click_checked(r, &points, targets, tolerance, check),
            };
            if changed && waiting_for_first {
                self.first_point_entry.reset(ctx);
            }
        }
        let points = if changed {
            self.positions(document).unwrap_or(points)
        } else {
            points
        };
        if self.drawing() {
            self.paint_wall_guides(view, frame);
        }
        self.paint(view, z, &points);
        match (points.last(), self.hover) {
            (Some(last), Some(hover)) => self.inline_fields_ui(view, z, *last, hover.point),
            (Some(last), None) => {
                let ahead = [last[0] + 1000., last[1]];
                self.inline_fields_ui(view, z, *last, ahead);
            }
            _ => self.inline_fields_ui(view, z, [0., 0.], [0., 0.]),
        }
        changed
    }
    /// The pending corner with the entered Length/Angle held fixed, from the
    /// pointer's hover (or +X without one). A typed corner on the first
    /// corner closes the outline.
    fn typed_hover(&mut self, document: &Document, points: &[[f64; 2]]) -> Option<Snapped> {
        if !self.inline_entry || self.mode != Mode::Drawing {
            return None;
        }
        let last = *points.last()?;
        let (length, angle) = self.inline_values(document);
        let point = inline::typed_corner(last, self.hover.map(|h| h.point), length, angle)?;
        let kind = if self.kind != OutlineKind::SitePath
            && points.len() >= 3
            && dist(point, points[0]) < 1e-6
        {
            SnapKind::Close
        } else {
            SnapKind::Free
        };
        Some(Snapped { point, kind })
    }
    /// Enter in an inline field: place the typed corner and keep drawing
    /// from it, with the fields cleared for the next segment.
    fn commit_typed(
        &mut self,
        document: &Document,
        points: &[[f64; 2]],
        check: PathCheck<'_>,
    ) -> bool {
        // Enter in empty fields ends a chained drawing, as Enter on the plan does.
        if self.chain_drawing && self.inline.texts.iter().all(|t| t.trim().is_empty()) {
            self.finish();
            return true;
        }
        let typed = self.typed_hover(document, points);
        if let Some(error) = self.inline_invalid() {
            self.message = Some(format!("Corner not added: {error}"));
            return false;
        }
        let Some(snapped) = typed else {
            self.message = Some("Enter a length or an angle for the next segment".into());
            return false;
        };
        let placed = self.place_drawn(snapped, points, check);
        if placed {
            self.clear_inline();
            self.hover = None;
            self.focus_inline_field(true);
        }
        placed
    }

    fn paint(&self, view: &TerminationViewport<'_>, z: f64, points: &[[f64; 2]]) {
        let to_screen = |p: [f64; 2]| {
            let s = view
                .camera
                .project([p[0] as f32, p[1] as f32, z as f32], view.rect);
            egui::pos2(s[0], s[1])
        };
        let line = egui::Color32::from_rgb(64, 196, 255);
        let accent = egui::Color32::from_rgb(255, 176, 64);
        let bad = egui::Color32::from_rgb(255, 80, 80);
        let font = egui::FontId::proportional(11.);
        let issues = diagnose(points, self.closed, self.kind);
        let flagged: Vec<usize> = issues.iter().flat_map(|i| i.segments.clone()).collect();
        let n = points.len();
        let label = |a: [f64; 2], b: [f64; 2], color: egui::Color32| {
            let l = dist(a, b);
            if l < 1e-3 {
                return;
            }
            let (sa, sb) = (to_screen(a), to_screen(b));
            let mid = sa + (sb - sa) / 2.;
            let dir = (sb - sa).normalized();
            let offset = egui::vec2(-dir.y, dir.x) * 12.;
            view.painter.text(
                mid + offset,
                egui::Align2::CENTER_CENTER,
                format!("{} mm", format_number(l.round())),
                font.clone(),
                color,
            );
        };
        for i in 0..segment_count(n, self.closed) {
            let (a, b) = (points[i], points[(i + 1) % n]);
            let selected = self.selected == Some(Selection::Segment(i));
            let color = if flagged.contains(&i) {
                bad
            } else if selected {
                accent
            } else {
                line
            };
            view.painter.line_segment(
                [to_screen(a), to_screen(b)],
                egui::Stroke::new(if selected { 3. } else { 2. }, color),
            );
            label(a, b, color);
        }
        // Rubber band and live dimensions for the pending corner.
        if let Some(hover) = self.hover {
            let p = hover.point;
            let pending = if self.hover_refusal.is_some() {
                bad
            } else {
                accent
            };
            let dashed = egui::Stroke::new(1.5, pending);
            match self.mode {
                Mode::Drawing => {
                    if let Some(last) = points.last() {
                        view.painter.extend(egui::Shape::dashed_line(
                            &[to_screen(*last), to_screen(p)],
                            dashed,
                            6.,
                            4.,
                        ));
                        label(*last, p, pending);
                        let d = sub(p, *last);
                        view.painter.text(
                            to_screen(p) + egui::vec2(10., 10.),
                            egui::Align2::LEFT_TOP,
                            format!("{:.1}°", d[1].portable_atan2(d[0]).to_degrees()),
                            font.clone(),
                            pending,
                        );
                    }
                }
                Mode::Moving(i) => {
                    let neighbours = [
                        (i > 0 || self.closed).then(|| points[(i + n - 1) % n]),
                        (i + 1 < n || self.closed).then(|| points[(i + 1) % n]),
                    ];
                    for q in neighbours.into_iter().flatten() {
                        view.painter.extend(egui::Shape::dashed_line(
                            &[to_screen(q), to_screen(p)],
                            dashed,
                            6.,
                            4.,
                        ));
                        label(q, p, pending);
                    }
                }
                Mode::Idle => {}
            }
            if let Some(reason) = &self.hover_refusal {
                view.painter.text(
                    to_screen(p) + egui::vec2(10., 26.),
                    egui::Align2::LEFT_TOP,
                    reason,
                    font.clone(),
                    bad,
                );
            }
            if self.mode != Mode::Idle {
                let s = to_screen(p);
                view.painter
                    .circle_stroke(s, 5., egui::Stroke::new(1.5, accent));
                let kind = hover.kind.label();
                view.painter.text(
                    s + egui::vec2(10., -10.),
                    egui::Align2::LEFT_BOTTOM,
                    if kind.is_empty() {
                        format!(
                            "{}, {}",
                            format_number(p[0].round()),
                            format_number(p[1].round())
                        )
                    } else {
                        format!(
                            "{}, {} · {kind}",
                            format_number(p[0].round()),
                            format_number(p[1].round())
                        )
                    },
                    font.clone(),
                    accent,
                );
            }
        }
        for (i, p) in points.iter().enumerate() {
            let s = to_screen(*p);
            let selected = matches!(self.selected, Some(Selection::Corner(k)) if k == i)
                || self.mode == Mode::Moving(i);
            let rect = egui::Rect::from_center_size(s, egui::vec2(8., 8.));
            if selected {
                view.painter.rect_filled(rect, 1., accent);
            } else {
                view.painter
                    .rect_filled(rect, 1., egui::Color32::from_gray(30));
                view.painter.rect_stroke(
                    rect,
                    1.,
                    egui::Stroke::new(1.5, line),
                    egui::StrokeKind::Middle,
                );
            }
            if self.mode == Mode::Drawing && i == 0 && n >= 3 {
                view.painter
                    .circle_stroke(s, 9., egui::Stroke::new(1.5, accent));
            }
            view.painter.text(
                s + egui::vec2(-8., -8.),
                egui::Align2::RIGHT_BOTTOM,
                format!("{}", i + 1),
                font.clone(),
                if selected { accent } else { line },
            );
        }
        let hint = match self.mode {
            Mode::Drawing if self.chain_drawing && n == 0 => {
                Some("Click where the wall starts · snaps to wall ends, grid and geometry")
            }
            Mode::Drawing if self.chain_drawing => Some(
                "Click the next corner or type a length (Tab: angle) · click the start to close · Enter, right-click or Esc ends the chain",
            ),
            Mode::Drawing if n == 0 => {
                Some("Click the first corner · Esc cancels and keeps the previous path")
            }
            Mode::Drawing => Some(
                "Click the next corner · Enter finishes · Backspace removes the last corner · Esc cancels",
            ),
            Mode::Moving(_) => Some("Click the new corner position · Esc cancels the move"),
            Mode::Idle if self.start_on_empty_click => {
                Some("Click an empty spot to start a new path, then click each further corner")
            }
            Mode::Idle => None,
        };
        if let Some(hint) = hint {
            // Reserve the first line for the active tool's preview caption.
            let y = if self.kind == OutlineKind::SitePath {
                34.
            } else {
                12.
            };
            view.painter.text(
                view.rect.left_top() + egui::vec2(12., y),
                egui::Align2::LEFT_TOP,
                hint,
                egui::FontId::proportional(12.),
                accent,
            );
        }
        for issue in &issues {
            if let Some(at) = issue.at {
                let s = to_screen(at);
                let stroke = egui::Stroke::new(2., bad);
                view.painter.circle_stroke(s, 8., stroke);
                view.painter
                    .line_segment([s + egui::vec2(-5., -5.), s + egui::vec2(5., 5.)], stroke);
                view.painter
                    .line_segment([s + egui::vec2(-5., 5.), s + egui::vec2(5., -5.)], stroke);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::Camera;

    const ROOM: [[f64; 2]; 4] = [[0., 0.], [4000., 0.], [4000., 3000.], [0., 3000.]];

    fn doc() -> Document {
        Document::new("Outline").unwrap()
    }

    #[test]
    fn clicks_with_grid_and_orthogonal_snapping_draw_and_close_the_4_by_3_room() {
        let document = doc();
        let mut editor =
            OutlineEditor::from_mm(OutlineKind::WallPath, &[[0., 0.], [4000., 0.]], false);
        editor.start_drawing();
        assert!(editor.capturing() && editor.len() == 0);
        // Slightly imprecise clicks snap to the grid and to orthogonal lines.
        for raw in [[3., -4.], [3996., 12.], [4008., 2997.], [-4., 3003.]] {
            let points = editor.positions(&document).unwrap();
            assert!(editor.click(raw, &points, &[], 20.));
        }
        // A click near the first corner closes the room.
        let points = editor.positions(&document).unwrap();
        assert_eq!(
            editor.snap([8., 9.], &points, &[], 20.).kind,
            SnapKind::Close
        );
        assert!(editor.click([8., 9.], &points, &[], 20.));
        assert!(!editor.capturing() && editor.closed());
        assert_eq!(editor.positions(&document).unwrap(), ROOM.to_vec());
        assert!(editor.issues(&document).is_empty());
        let lengths = editor.segment_lengths(&editor.positions(&document).unwrap());
        assert_eq!(lengths, vec![4000., 3000., 4000., 3000.]);
    }

    #[test]
    fn rectangle_dimensions_and_typed_segments_build_exact_outlines() {
        let document = doc();
        let mut editor = OutlineEditor::from_mm(OutlineKind::SlabOutline, &[], true);
        assert!(editor.rectangle([0., 0.], 0., 3000.).is_err());
        editor.rectangle([0., 0.], 4000., 3000.).unwrap();
        assert_eq!(editor.positions(&document).unwrap(), ROOM.to_vec());
        assert!(editor.closed());

        let mut path = OutlineEditor::from_mm(OutlineKind::WallPath, &[], false);
        path.start_drawing();
        assert!(
            path.add_by_length(4000., 0., &[]).is_err(),
            "needs a first corner"
        );
        assert!(path.click([0., 0.], &[], &[], 10.));
        for angle in [0., 90., 180.] {
            let points = path.positions(&document).unwrap();
            let l = if angle == 90. { 3000. } else { 4000. };
            path.add_by_length(l, angle, &points).unwrap();
        }
        path.finish();
        let points = path.positions(&document).unwrap();
        for (p, q) in points.iter().zip(ROOM) {
            assert!(dist(*p, q) < 1e-6, "{p:?} vs {q:?}");
        }
        assert!(!path.closed(), "a wall path stays open until closed");
    }

    #[test]
    fn cancel_restores_the_outline_before_drawing_or_moving() {
        let document = doc();
        let mut editor = OutlineEditor::from_mm(OutlineKind::WallPath, &ROOM, true);
        editor.start_drawing();
        assert!(editor.click([100., 100.], &[], &[], 10.));
        assert!(editor.cancel());
        assert_eq!(editor.positions(&document).unwrap(), ROOM.to_vec());
        assert!(editor.closed());

        // Pick corner 3, preview a move, then cancel.
        let points = editor.positions(&document).unwrap();
        assert!(!editor.click([3995., 3004.], &points, &[], 10.));
        assert_eq!(editor.selected(), Some(Selection::Corner(2)));
        assert!(editor.capturing());
        assert!(editor.cancel(), "the snapshot is restored");
        assert!(!editor.capturing());
        assert_eq!(editor.positions(&document).unwrap(), ROOM.to_vec());
    }

    #[test]
    fn corners_and_segments_are_selected_and_adjusted() {
        let document = doc();
        let mut editor = OutlineEditor::from_mm(OutlineKind::WallPath, &ROOM, true);
        let points = editor.positions(&document).unwrap();
        // Click corner 3, then its new place: 5000, 3000 (orthogonal to corner 2? no:
        // the reference is corner 2 at 4000, 0, so the free click snaps to the grid).
        assert!(!editor.click([4001., 2999.], &points, &[], 10.));
        assert!(editor.click([5003., 3502.], &points, &[], 10.));
        let moved = editor.positions(&document).unwrap();
        assert_eq!(moved[2], [5000., 3500.]);
        assert_eq!(editor.selected(), Some(Selection::Corner(2)));
        // The inspector fields show the synchronized literal.
        assert_eq!(editor.corners[2][0].text, "5000");
        assert_eq!(editor.corners[2][1].text, "3500");

        // A click on segment 1 selects it; its length can then be typed.
        let mut editor = OutlineEditor::from_mm(OutlineKind::WallPath, &ROOM, true);
        let points = editor.positions(&document).unwrap();
        assert!(!editor.click([2000., 4.], &points, &[], 10.));
        assert_eq!(editor.selected(), Some(Selection::Segment(0)));
        assert_eq!(editor.segment_length.text, "4000");
        editor.set_segment_length(0, 4500., &points).unwrap();
        let points = editor.positions(&document).unwrap();
        assert_eq!(points[1], [4500., 0.]);
        editor.insert_midpoint(0, &points);
        assert_eq!(editor.positions(&document).unwrap()[1], [2250., 0.]);
        editor.remove_corner(1);
        assert_eq!(editor.len(), 4);
        // A click far from everything clears the selection.
        let points = editor.positions(&document).unwrap();
        editor.click([2000., 1500.], &points, &[], 10.);
        assert_eq!(editor.selected(), None);
    }

    #[test]
    fn self_crossing_zero_length_and_short_outlines_have_located_messages() {
        let bowtie = [[0., 0.], [4000., 3000.], [4000., 0.], [0., 3000.]];
        let issues = diagnose(&bowtie, true, OutlineKind::SlabOutline);
        assert_eq!(issues.len(), 1, "{issues:?}");
        assert!(
            issues[0]
                .message
                .contains("Segments 1 and 3 cross at (2000, 1500)")
        );
        assert_eq!(issues[0].at, Some([2000., 1500.]));
        let mut editor = OutlineEditor::from_mm(OutlineKind::SlabOutline, &bowtie, true);
        assert!(!editor.issues(&doc()).is_empty());
        editor
            .paste_points("0, 0\n4000, 0\n4000, 3000\n0, 3000")
            .unwrap();
        assert!(editor.issues(&doc()).is_empty());
        assert!(
            editor
                .paste_points("0, 0\nfour, 0")
                .unwrap_err()
                .contains("Line 2")
        );

        let doubled = [[0., 0.], [4000., 0.], [4000., 0.], [4000., 3000.]];
        let issues = diagnose(&doubled, false, OutlineKind::WallPath);
        assert!(issues[0].message.contains("Segment 2 has no length"));
        let back = [[0., 0.], [4000., 0.], [2000., 0.]];
        assert!(
            diagnose(&back, false, OutlineKind::WallPath)[0]
                .message
                .contains("doubles back")
        );
        let short = diagnose(&[[0., 0.], [1., 0.]], true, OutlineKind::SlabOutline);
        assert!(short[0].message.contains("at least 3 corners"));
        assert!(diagnose(&ROOM, true, OutlineKind::SlabOutline).is_empty());
    }

    #[test]
    fn corner_targets_win_over_grid_and_expressions_survive_untouched() {
        let mut document = doc();
        document
            .insert(multicad_core::document::Entity::new(
                "room_w",
                multicad_core::document::EntityData::Parameter {
                    expression: "4000".into(),
                    unit: "mm".into(),
                    exposed: true,
                    inputs: vec![],
                },
            ))
            .unwrap();
        let mut editor = OutlineEditor::from_mm(OutlineKind::WallPath, &[], false);
        editor.start_drawing();
        let s = editor.snap([3893., 97.], &[], &[[3900., 100.]], 20.);
        assert_eq!(
            s,
            Snapped {
                point: [3900., 100.],
                kind: SnapKind::Corner
            }
        );
        editor.finish();

        let mut editor =
            OutlineEditor::from_mm(OutlineKind::WallPath, &[[0., 0.], [1., 0.]], false);
        editor.corners[1][0].text = "=$room_w".into();
        let dims = editor.dimensions(&document).unwrap();
        assert!(matches!(dims[1][0], Dimension::Expression { .. }));
        assert_eq!(editor.positions(&document).unwrap()[1], [4000., 0.]);
        let mut again = OutlineEditor::new(OutlineKind::WallPath, &dims, false).unwrap();
        assert_eq!(
            again.dimensions(&document).unwrap(),
            dims,
            "expressions round-trip"
        );
        // Moving the other corner keeps the expression on corner 2.
        let points = again.positions(&document).unwrap();
        again.click([0., 0.], &points, &[], 10.);
        again.click([0., 2000.], &points, &[], 10.);
        assert!(matches!(
            again.dimensions(&document).unwrap()[1][0],
            Dimension::Expression { .. }
        ));
    }

    #[test]
    fn viewport_clicks_from_a_plan_camera_draw_through_the_real_hit_path() {
        let document = doc();
        let ctx = egui::Context::default();
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800., 600.));
        let camera = Camera {
            roll: 0.0,
            yaw: 0.,
            pitch: 1.5,
            scale: 0.1,
            target: [2000., 1500., 0.],
            perspective: false,
        };
        let mut editor = OutlineEditor::from_mm(OutlineKind::SlabOutline, &[], true);
        editor.start_drawing();
        let mut clicks: Vec<[f64; 2]> = ROOM.to_vec();
        clicks.push([0., 0.]);
        ctx.run_ui(egui::RawInput::default(), |ui| {
            let painter = ui.painter().clone();
            for p in &clicks {
                let s = camera.project([p[0] as f32, p[1] as f32, 300.], rect);
                let view = TerminationViewport {
                    scene: None,
                    report: None,
                    camera,
                    rect,
                    pointer: Some(egui::pos2(s[0], s[1])),
                    clicked: true,
                    painter: &painter,
                    section: None,
                };
                assert!(editor.viewport(&document, &view, 300., &[]));
            }
            // The Inspector section renders the drawn corners without edits.
            assert!(!editor.show(ui, &document, "the floor"));
        })
        .drop_without_applying_deltas();
        assert!(!editor.capturing() && editor.closed());
        assert_eq!(editor.positions(&document).unwrap(), ROOM.to_vec());
    }

    #[test]
    fn fence_corner_identity_survives_moves_insertions_and_redraw_cancellation() {
        let document = Document::new("Fence corners").unwrap();
        let mut editor = OutlineEditor::from_mm(
            OutlineKind::FencePath,
            &[[0., 0.], [4000., 0.], [4000., 3000.]],
            false,
        );
        let ids = editor.vertex_ids().to_vec();
        editor.set_corner(1, [4500., 0.]);
        assert_eq!(editor.vertex_ids(), ids);
        let points = editor.positions(&document).unwrap();
        editor.insert_midpoint(0, &points);
        assert_eq!(editor.vertex_ids()[0], ids[0]);
        assert_eq!(editor.vertex_ids()[2], ids[1]);
        assert_eq!(editor.vertex_ids()[3], ids[2]);
        assert!(!ids.contains(&editor.vertex_ids()[1]));
        let inserted = editor.vertex_ids()[1];
        editor.remove_corner(1);
        assert_eq!(editor.vertex_ids(), ids);
        assert!(!editor.vertex_ids().contains(&inserted));
        let before = editor.dimensions(&document).unwrap();
        editor.start_drawing();
        editor.click([100., 100.], &[], &[], 25.);
        assert!(editor.cancel());
        assert_eq!(editor.vertex_ids(), ids);
        assert_eq!(editor.dimensions(&document).unwrap(), before);
        editor.set_points(&[[0., 0.], [5000., 0.]], false);
        assert!(editor.vertex_ids().iter().all(|id| !ids.contains(id)));
    }

    #[test]
    fn oversize_paste_is_bounded_and_preserves_the_previous_fence_path() {
        let document = Document::new("Bounded fence path").unwrap();
        let mut editor =
            OutlineEditor::from_mm(OutlineKind::FencePath, &[[0., 0.], [4000., 0.]], false);
        let before = editor.dimensions(&document).unwrap();
        let ids = editor.vertex_ids().to_vec();
        let text = (0..model::MAX_FENCE_PATH_POINTS + 100)
            .map(|i| format!("{}, 0", i * 100))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(editor.paste_points(&text).is_err());
        assert_eq!(editor.dimensions(&document).unwrap(), before);
        assert_eq!(editor.vertex_ids(), ids);
        let points = vec![[0., 0.]; model::MAX_FENCE_PATH_POINTS + 1];
        assert_eq!(diagnose(&points, false, OutlineKind::FencePath).len(), 1);
    }

    #[test]
    fn captured_parameters_never_apply_to_a_foreign_document_with_the_same_identity() {
        use multicad_core::{
            commands::Session,
            document::{Entity, EntityData, Mutation},
            parameters::BoundExpression,
        };
        let parameter = Entity::new(
            "span",
            EntityData::Parameter {
                expression: "4000".into(),
                unit: "mm".into(),
                exposed: true,
                inputs: vec![],
            },
        );
        let document = Document::new("Source epochs")
            .unwrap()
            .edited(&[Mutation::Insert(parameter.clone())])
            .unwrap();
        let first = Session::new(document).unwrap();
        let dimension = Dimension::Expression {
            expression: BoundExpression::bind(first.document(), "=$span", "mm", None).unwrap(),
        };
        let mut editor = OutlineEditor::new(
            OutlineKind::FencePath,
            &[[length(0.), length(0.)], [dimension, length(0.)]],
            false,
        )
        .unwrap();
        editor.sync_source(&first);
        assert_eq!(editor.positions(first.document()).unwrap()[1][0], 4000.);
        let mut changed = parameter;
        if let EntityData::Parameter { expression, .. } = &mut changed.data {
            *expression = "5000".into();
        }
        let second = Session::new(
            first
                .document()
                .edited(&[Mutation::Replace(changed)])
                .unwrap(),
        )
        .unwrap();
        assert_eq!(first.document().id(), second.document().id());
        assert_eq!(first.revision(), second.revision());
        assert_eq!(editor.positions(second.document()).unwrap()[1][0], 5000.);
        editor.sync_source(&second);
        assert_eq!(editor.positions(second.document()).unwrap()[1][0], 5000.);
    }
}
