//! Exact sketch route capture for Wall, Fence, and the closed Cutout outline.
use super::{
    TerminationViewport,
    outline::{OutlineEditor, OutlineKey, WallSnapTargets},
};
use crate::{
    egui,
    icons::{self, Icon},
    localization::text,
};
use multicad_core::{
    constraint_sketch::SplineBasis,
    document::EntityId,
    model::{self, WallRoute},
    sketch::{Frame, Geometry},
};
use multicad_precision::PortableMath as _;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Mode {
    #[default]
    Straight,
    Draw,
    Sketch,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Tool {
    #[default]
    Line,
    Arc,
    Spline,
    Circle,
}

#[derive(Default)]
pub(super) struct RoutePanel {
    closed_outline: bool,
    mode: Mode,
    tool: Tool,
    capturing: bool,
    drawn: Vec<Geometry>,
    input: Vec<[f64; 2]>,
    sketch: Option<EntityId>,
    selected: Vec<EntityId>,
    error: Option<&'static str>,
}

impl RoutePanel {
    pub(super) fn closed_outline(route: Option<WallRoute>) -> Self {
        let mut panel = Self {
            closed_outline: true,
            ..Default::default()
        };
        panel.restore(route);
        panel
    }

    pub(super) fn activate(&mut self, mode: Mode) -> bool {
        if self.mode == mode {
            return false;
        }
        self.mode = mode;
        self.capturing = self.active();
        self.input.clear();
        self.error = None;
        true
    }

    pub(super) fn restore(&mut self, route: Option<WallRoute>) {
        match route {
            None => {}
            Some(WallRoute::Drawn { curves }) => {
                self.mode = Mode::Draw;
                self.drawn = curves;
            }
            Some(WallRoute::Sketch { sketch, curves }) => {
                self.mode = Mode::Sketch;
                self.sketch = Some(sketch);
                self.selected = curves;
            }
        }
    }

    pub(super) fn active(&self) -> bool {
        self.mode != Mode::Straight
    }

    pub(super) fn picking_outline(&self) -> bool {
        self.closed_outline && self.sketch_selection().is_some()
    }

    pub(super) fn select_outline(&mut self, sketch: EntityId, curves: Vec<EntityId>) -> bool {
        if !self.picking_outline() || curves.is_empty() || curves.len() > model::MAX_WALL_POINTS {
            return false;
        }
        if self.sketch == Some(sketch) && self.selected == curves {
            return false;
        }
        self.sketch = Some(sketch);
        self.selected = curves;
        true
    }

    pub(super) fn sketch_selection(&self) -> Option<(Option<EntityId>, &[EntityId])> {
        (self.mode == Mode::Sketch && self.capturing)
            .then_some((self.sketch, self.selected.as_slice()))
    }

    pub(super) fn select(&mut self, sketch: EntityId, curve: EntityId) -> bool {
        if self.sketch_selection().is_none() || self.sketch.is_some_and(|source| source != sketch) {
            return false;
        }
        if let Some(index) = self.selected.iter().position(|&id| id == curve) {
            self.selected.remove(index);
            if self.selected.is_empty() {
                self.sketch = None;
            }
        } else {
            if self.selected.len() >= model::MAX_WALL_POINTS {
                return false;
            }
            self.sketch = Some(sketch);
            self.selected.push(curve);
        }
        true
    }

    pub(super) fn request(&self) -> Result<Option<WallRoute>, String> {
        Ok(match self.mode {
            Mode::Straight => None,
            Mode::Draw => {
                if !self.input.is_empty() {
                    return Err(if self.closed_outline {
                        "Finish the current curve and close the outline before previewing"
                    } else {
                        "Finish the current route curve before applying"
                    }
                    .into());
                }
                let route = WallRoute::Drawn {
                    curves: self.drawn.clone(),
                };
                if self.closed_outline {
                    if self.drawn.is_empty() {
                        return Err("Draw one closed outline in the viewport".into());
                    }
                    model::resolve_compound_cutout_outline(&route, &[], None)
                        .map_err(|error| error.to_string())?;
                } else {
                    model::resolve_wall_route(&self.drawn).map_err(|error| error.to_string())?;
                }
                Some(route)
            }
            Mode::Sketch => Some(WallRoute::Sketch {
                sketch: self.sketch.ok_or(if self.closed_outline {
                    "Select one closed outline in a horizontal sketch"
                } else {
                    "Select curves in a horizontal sketch"
                })?,
                curves: self.selected.clone(),
            }),
        })
    }

    pub(super) fn show(
        &mut self,
        ui: &mut egui::Ui,
        outline: &mut OutlineEditor,
        label: &str,
        disabled_reason: Option<&str>,
    ) -> bool {
        let changed = self.show_sources(ui, label, disabled_reason);
        changed | self.show_tools(ui, outline)
    }

    pub(super) fn show_sources(
        &mut self,
        ui: &mut egui::Ui,
        label: &str,
        disabled_reason: Option<&str>,
    ) -> bool {
        ui.label(text(label));
        let mut mode = self.mode;
        if self.closed_outline {
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(&mut mode, Mode::Sketch, text("Select sketch outline"));
                ui.selectable_value(&mut mode, Mode::Draw, text("Draw outline"));
            });
            ui.selectable_value(&mut mode, Mode::Straight, text("Rectangular boxes"));
            return self.activate(mode);
        }
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut mode, Mode::Straight, text("Straight path"));
            ui.add_enabled_ui(disabled_reason.is_none(), |ui| {
                ui.selectable_value(&mut mode, Mode::Draw, text("Draw curved route"));
                ui.selectable_value(&mut mode, Mode::Sketch, text("Use sketch path"));
            })
            .response
            .on_disabled_hover_text(text(disabled_reason.unwrap_or_default()));
        });
        self.activate(mode)
    }

    pub(super) fn show_wall_sources(
        &mut self,
        ui: &mut egui::Ui,
        disabled_reason: Option<&str>,
    ) -> bool {
        ui.label(text("Wall route"));
        let mut mode = self.mode;
        ui.horizontal(|ui| {
            for (choice, icon, label) in [
                (Mode::Straight, Icon::Line, "Straight path"),
                (Mode::Draw, Icon::Arc, "Draw curved path"),
                (Mode::Sketch, Icon::Sketch, "New sketch path"),
            ] {
                let response = ui
                    .add_enabled_ui(
                        choice == Mode::Straight || disabled_reason.is_none(),
                        |ui| icons::compact_choice_button(ui, icon, label, mode == choice),
                    )
                    .inner;
                let response =
                    response.on_disabled_hover_text(text(disabled_reason.unwrap_or_default()));
                super::diagram::mark_choice_focus(&response);
                if response.clicked() {
                    ui.input_mut(|input| {
                        input.consume_key(egui::Modifiers::NONE, egui::Key::Enter)
                    });
                    mode = choice;
                }
            }
        });
        self.activate(mode)
    }

    pub(super) fn show_tools(&mut self, ui: &mut egui::Ui, outline: &mut OutlineEditor) -> bool {
        let mut changed = false;
        match self.mode {
            Mode::Straight => return false,
            Mode::Draw => {
                if !self.capturing
                    && !self.complete()
                    && ui
                        .button(text(if self.closed_outline {
                            "Continue outline"
                        } else {
                            "Continue route"
                        }))
                        .clicked()
                {
                    self.capturing = true;
                }
                let before = self.tool;
                ui.horizontal_wrapped(|ui| {
                    for (tool, label) in [
                        (Tool::Line, "Line"),
                        (Tool::Arc, "Arc"),
                        (Tool::Spline, "Spline"),
                        (Tool::Circle, "Circle"),
                    ] {
                        ui.add_enabled_ui(tool != Tool::Circle || self.drawn.is_empty(), |ui| {
                            ui.selectable_value(&mut self.tool, tool, text(label));
                        });
                    }
                });
                if self.tool != before {
                    changed |= !self.input.is_empty();
                    self.input.clear();
                    self.error = None;
                }
                let anchor = self.end().is_some();
                let instruction = match (self.tool, self.input.len(), anchor) {
                    (Tool::Circle, 0, _) => "Click the center of the circular route",
                    (Tool::Circle, _, _) => "Click its rim",
                    (Tool::Line, 0, false) | (Tool::Arc, 0, false) => {
                        "Click the start of the route"
                    }
                    (Tool::Line, _, _) => "Click the end of the line",
                    (Tool::Arc, 0, true) | (Tool::Arc, 1, false) => "Click a point on the arc",
                    (Tool::Arc, _, _) => "Click the end of the arc",
                    (Tool::Spline, _, _) => {
                        "Click at least four spline control points, including the previous end, then finish the spline"
                    }
                };
                if self.complete() {
                    ui.small(text(if self.closed_outline {
                        "Closed outline"
                    } else {
                        "Closed route"
                    }));
                } else if self.capturing {
                    ui.small(text(instruction));
                    if self.closed_outline && anchor {
                        ui.small(text("Click the first point to close the outline."));
                    }
                }
                if self.tool == Tool::Spline
                    && ui
                        .add_enabled(
                            self.spline_points() >= 4,
                            egui::Button::new(text("Finish spline")),
                        )
                        .clicked()
                {
                    changed |= self.finish_spline();
                }
                if ui
                    .add_enabled(
                        !self.input.is_empty() || !self.drawn.is_empty(),
                        egui::Button::new(text(if self.closed_outline {
                            "Remove last outline point"
                        } else {
                            "Remove last route point"
                        })),
                    )
                    .clicked()
                {
                    changed |= self.key(OutlineKey::RemoveLast).unwrap_or(false);
                }
                outline.show_snap(ui);
            }
            Mode::Sketch => {
                if !self.capturing
                    && ui
                        .button(text(if self.closed_outline {
                            "Pick outline"
                        } else {
                            "Pick sketch curves"
                        }))
                        .clicked()
                {
                    self.capturing = true;
                }
                if self.capturing {
                    ui.small(text(if self.closed_outline {
                        "Click inside a closed outline or on its edge. If it has branches, pick its curves individually."
                    } else {
                        "Click the curves that form the route in one horizontal sketch. Click a selected curve again to remove it."
                    }));
                }
                ui.label(crate::localization::localized_format!(
                    "Selected curves: {}",
                    "Ausgewählte Kurven: {}",
                    self.selected.len()
                ));
            }
        }
        let clearable = match self.mode {
            Mode::Draw => !self.drawn.is_empty() || !self.input.is_empty(),
            Mode::Sketch => !self.selected.is_empty(),
            Mode::Straight => false,
        };
        if ui
            .add_enabled(
                clearable,
                egui::Button::new(text(if self.closed_outline {
                    "Clear outline"
                } else {
                    "Clear route"
                })),
            )
            .clicked()
        {
            self.capturing = true;
            if self.mode == Mode::Draw {
                self.drawn.clear();
                self.input.clear();
            } else {
                self.sketch = None;
                self.selected.clear();
            }
            self.error = None;
            changed = true;
        }
        if let Some(error) = self.error {
            ui.colored_label(egui::Color32::LIGHT_RED, text(error));
        }
        changed
    }

    pub(super) fn key(&mut self, key: OutlineKey) -> Option<bool> {
        match (self.mode, key) {
            (Mode::Draw, OutlineKey::Finish)
                if self.tool == Tool::Spline && !self.input.is_empty() =>
            {
                Some(self.finish_spline())
            }
            (Mode::Draw, OutlineKey::Finish) if self.capturing && self.input.is_empty() => {
                self.capturing = false;
                Some(false)
            }
            (Mode::Draw, OutlineKey::Cancel) if !self.input.is_empty() => {
                self.input.clear();
                self.error = None;
                Some(true)
            }
            (Mode::Draw, OutlineKey::RemoveLast) => {
                self.error = None;
                let changed = self.input.pop().is_some() || self.drawn.pop().is_some();
                changed.then_some(true)
            }
            (Mode::Sketch, OutlineKey::RemoveLast) => {
                let changed = self.selected.pop().is_some();
                if self.selected.is_empty() {
                    self.sketch = None;
                }
                changed.then_some(true)
            }
            _ => None,
        }
    }

    pub(super) fn viewport(
        &mut self,
        view: &TerminationViewport<'_>,
        z: f64,
        outline: &mut OutlineEditor,
        targets: &WallSnapTargets,
    ) -> bool {
        if self.mode != Mode::Draw {
            return false;
        }
        let frame = Frame {
            origin: [0., 0., z],
            u: [1., 0., 0.],
            v: [0., 1., 0.],
            n: [0., 0., 1.],
        };
        for curve in &self.drawn {
            paint(
                view,
                frame,
                curve,
                egui::Stroke::new(2., egui::Color32::from_rgb(100, 225, 220)),
            );
        }
        let Some(pointer) = view.pointer.filter(|p| view.rect.contains(*p)) else {
            return false;
        };
        let Some(raw) = view.camera.on_plane(pointer, view.rect, frame) else {
            return false;
        };
        if !self.capturing || self.complete() {
            return false;
        }
        if super::outline::tool_end_click(view) {
            return self.key(OutlineKey::Finish).unwrap_or(false);
        }
        let anchors = self.anchors();
        let at = outline.snap_route_point(raw, &anchors, targets, pointer, frame, view);
        let at = self
            .first_outline_point_near_pointer(pointer, frame, view)
            .unwrap_or(at);
        if let Some(curve) = self.ghost(at) {
            paint(
                view,
                frame,
                &curve,
                egui::Stroke::new(1.5, egui::Color32::LIGHT_YELLOW),
            );
        } else {
            for [a, b] in self.points(Some(at)).windows(2).map(|p| [p[0], p[1]]) {
                if let Some(segment) =
                    view.camera
                        .segment(frame.point(a), frame.point(b), view.rect)
                {
                    view.painter
                        .line_segment(segment, egui::Stroke::new(1., egui::Color32::LIGHT_YELLOW));
                }
            }
        }
        let [x, y, _] = view
            .camera
            .project(frame.point(at).map(|v| v as f32), view.rect);
        view.painter
            .circle_filled(egui::pos2(x, y), 3., egui::Color32::LIGHT_YELLOW);
        view.clicked && self.add_point(at)
    }

    fn first_outline_point_near_pointer(
        &self,
        pointer: egui::Pos2,
        frame: Frame,
        view: &TerminationViewport<'_>,
    ) -> Option<[f64; 2]> {
        if !self.closed_outline || self.drawn.is_empty() {
            return None;
        }
        let closing = match self.tool {
            Tool::Line => true,
            Tool::Arc => self.input.len() == 1,
            Tool::Spline => self.spline_points() >= 3,
            Tool::Circle => false,
        };
        if !closing {
            return None;
        }
        let first = start(self.drawn.first()?)?;
        let [x, y, _] = view
            .camera
            .project(frame.point(first).map(|v| v as f32), view.rect);
        (pointer.distance(egui::pos2(x, y)) <= 9.).then_some(first)
    }

    fn points(&self, pointer: Option<[f64; 2]>) -> Vec<[f64; 2]> {
        self.end()
            .filter(|_| self.tool != Tool::Circle)
            .into_iter()
            .chain(self.input.iter().copied())
            .chain(pointer)
            .collect()
    }

    fn anchors(&self) -> Vec<[f64; 2]> {
        self.drawn
            .first()
            .and_then(start)
            .into_iter()
            .chain(self.end())
            .chain(self.input.iter().copied())
            .collect()
    }

    fn end(&self) -> Option<[f64; 2]> {
        self.drawn.last().and_then(end)
    }

    fn complete(&self) -> bool {
        matches!(self.drawn.as_slice(), [Geometry::Circle { .. }])
            || self
                .drawn
                .first()
                .and_then(start)
                .zip(self.end())
                .is_some_and(|(first, last)| first == last)
    }

    fn spline_points(&self) -> usize {
        self.input.len() + usize::from(self.end().is_some())
    }

    fn finish_spline(&mut self) -> bool {
        let points = self.points(None);
        let id = EntityId::new();
        let Ok(basis) = SplineBasis::open_uniform(3, points.len()) else {
            self.error = Some("A spline needs at least four control points");
            return false;
        };
        self.commit(Geometry::BSpline {
            id,
            poles: points,
            basis,
        })
    }

    fn ghost(&self, at: [f64; 2]) -> Option<Geometry> {
        let points = self.points(Some(at));
        match (self.tool, points.as_slice()) {
            (Tool::Spline, poles) if poles.len() >= 4 => {
                let basis = SplineBasis::open_uniform(3, poles.len()).ok()?;
                Some(Geometry::BSpline {
                    id: EntityId::nil(),
                    poles: poles.to_vec(),
                    basis,
                })
            }
            (tool, points) => make_curve(tool, EntityId::nil(), points),
        }
    }

    fn add_point(&mut self, at: [f64; 2]) -> bool {
        let points = self.points(Some(at));
        if points.iter().rev().nth(1).is_some_and(|p| p == &at) {
            return false;
        }
        if self.tool == Tool::Spline {
            if points.len() <= multicad_core::constraint_sketch::MAX_SPLINE_POLES {
                self.input.push(at);
                self.error = None;
                return true;
            }
            return false;
        }
        let needed = if self.tool == Tool::Arc { 3 } else { 2 };
        if points.len() < needed {
            self.input.push(at);
            self.error = None;
            return true;
        }
        if let Some(curve) = make_curve(self.tool, EntityId::new(), &points) {
            self.commit(curve)
        } else {
            self.error = Some("Choose distinct points that define a route curve");
            false
        }
    }

    fn commit(&mut self, curve: Geometry) -> bool {
        if self.drawn.len() >= model::MAX_WALL_POINTS {
            self.error = Some("This route has reached its curve limit");
            return false;
        }
        self.drawn.push(curve);
        self.input.clear();
        self.error = None;
        true
    }
}

fn make_curve(tool: Tool, id: EntityId, points: &[[f64; 2]]) -> Option<Geometry> {
    match (tool, points) {
        (Tool::Line, &[a, b]) if a != b => Some(Geometry::Line { id, a, b }),
        (Tool::Circle, &[center, rim]) if center != rim => Some(Geometry::Circle {
            id,
            center,
            radius_mm: (rim[0] - center[0]).portable_hypot(rim[1] - center[1]),
        }),
        (Tool::Arc, &[a, through, b]) => {
            let (center, _) = multicad_core::sketch_draw::three_point_circle(a, through, b).ok()?;
            let u = [through[0] - a[0], through[1] - a[1]];
            let v = [b[0] - a[0], b[1] - a[1]];
            let cross = u[0] * v[1] - u[1] * v[0];
            Some(Geometry::Arc {
                id,
                center,
                a,
                b,
                clockwise: cross < 0.,
            })
        }
        _ => None,
    }
}

fn start(geometry: &Geometry) -> Option<[f64; 2]> {
    match geometry {
        Geometry::Line { a, .. } | Geometry::Arc { a, .. } => Some(*a),
        Geometry::BSpline { poles, .. } => poles.first().copied(),
        _ => None,
    }
}

fn end(geometry: &Geometry) -> Option<[f64; 2]> {
    match geometry {
        Geometry::Line { b, .. } | Geometry::Arc { b, .. } => Some(*b),
        Geometry::BSpline { poles, .. } => poles.last().copied(),
        _ => None,
    }
}

fn paint(view: &TerminationViewport<'_>, frame: Frame, curve: &Geometry, stroke: egui::Stroke) {
    for [a, b] in curve.segments() {
        if let Some(segment) = view
            .camera
            .segment(frame.point(a), frame.point(b), view.rect)
        {
            view.painter.line_segment(segment, stroke);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direct_tools_keep_exact_line_arc_and_spline_in_one_route() {
        let mut panel = RoutePanel {
            mode: Mode::Draw,
            capturing: true,
            ..Default::default()
        };
        assert!(panel.add_point([500., 500.]));
        assert!(panel.add_point([2500., 500.]));
        panel.tool = Tool::Arc;
        assert!(panel.add_point([3100., 700.]));
        assert!(panel.request().is_err());
        assert!(panel.add_point([3500., 1500.]));
        panel.tool = Tool::Spline;
        for p in [[3500., 2300.], [4200., 3100.], [4900., 3100.]] {
            assert!(panel.add_point(p));
        }
        assert!(panel.finish_spline());
        let Some(WallRoute::Drawn { curves }) = panel.request().unwrap() else {
            panic!("expected a drawn route")
        };
        assert!(matches!(curves.as_slice(), [
            Geometry::Line { a: [500., 500.], b: [2500., 500.], .. },
            Geometry::Arc { center: [2500., 1500.], clockwise: false, .. },
            Geometry::BSpline { poles, .. },
        ] if poles == &[[3500., 1500.], [3500., 2300.], [4200., 3100.], [4900., 3100.]]));
        let mut reopened = RoutePanel::default();
        reopened.restore(Some(WallRoute::Drawn {
            curves: curves.clone(),
        }));
        assert!(!reopened.capturing);
        assert_eq!(
            reopened.request().unwrap(),
            Some(WallRoute::Drawn { curves })
        );
    }

    #[test]
    fn a_circle_is_one_exact_route_and_sketch_picks_use_owned_ids() {
        let mut panel = RoutePanel {
            mode: Mode::Draw,
            tool: Tool::Circle,
            capturing: true,
            ..Default::default()
        };
        assert!(panel.add_point([50., 70.]));
        assert!(panel.add_point([1050., 70.]));
        assert!(panel.complete());
        assert!(
            matches!(panel.request().unwrap(), Some(WallRoute::Drawn { curves })
            if matches!(curves.as_slice(), [Geometry::Circle { center: [50., 70.], radius_mm: 1000., .. }]))
        );
        panel.mode = Mode::Sketch;
        let [sketch, other, a, b] = [(); 4].map(|()| EntityId::new());
        assert!(panel.select(sketch, a));
        assert!(!panel.select(other, b));
        assert!(panel.select(sketch, b));
        assert!(panel.select(sketch, a));
        assert_eq!(
            panel.request().unwrap(),
            Some(WallRoute::Sketch {
                sketch,
                curves: vec![b]
            })
        );
    }
}
