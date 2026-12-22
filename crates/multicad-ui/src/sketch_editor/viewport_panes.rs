use crate::{camera::Camera, initial_fit::InitialFit, localization::text, navigation::AxisView};
use eframe::egui::{self, Color32, Rect, Response, Sense, Stroke, Vec2, vec2};
use multicad_core::document::EntityId;

const GAP: f32 = 3.;
const HEADER: f32 = 24.;
const TOP: usize = 0;
const PERSPECTIVE: usize = 1;
const FRONT: usize = 2;
const SIDE: usize = 3;
const REFERENCES: [(usize, AxisView); 3] = [
    (TOP, AxisView::PositiveZ),
    (FRONT, AxisView::NegativeY),
    (SIDE, AxisView::PositiveX),
];
const LABELS: [&str; 4] = ["Top", "Perspective", "Front", "Side"];

fn pane_rect(outer: Rect, slot: usize, cabinet: bool) -> Rect {
    if cabinet {
        let half = (outer.width() - GAP) / 2.;
        return if slot == FRONT {
            outer.with_max_x(outer.left() + half)
        } else {
            outer.with_min_x(outer.right() - half)
        };
    }
    let size = (outer.size() - Vec2::splat(GAP)) * 0.5;
    Rect::from_min_size(
        outer.min + vec2((slot % 2) as f32, (slot / 2) as f32) * (size + Vec2::splat(GAP)),
        size,
    )
}

pub(super) fn paint_reference_axes(painter: &egui::Painter, camera: Camera, rect: Rect) {
    let [right, up, _] = camera.basis();
    let [x, y, _] = camera.project([0.; 3], rect);
    for (basis, ends) in [
        (
            right,
            [egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)],
        ),
        (
            up,
            [egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())],
        ),
    ] {
        if let Some(axis) = basis.iter().position(|component| component.abs() > 0.5) {
            let (_, [r, g, b]) = crate::viewport::ORIGIN_AXES[axis];
            painter.line_segment(
                ends,
                Stroke::new(1., Color32::from_rgba_unmultiplied(r, g, b, 104)),
            );
        }
    }
}

#[derive(Default)]
struct Pane {
    camera: Camera,
    rect: Option<Rect>,
}

struct CabinetLayout {
    previous: ViewportPanes,
    camera: Camera,
    rotation: f32,
    fitted: Vec<[f32; 3]>,
}

#[derive(Default)]
pub(super) struct ViewportPanes {
    cabinet: Option<Box<CabinetLayout>>,
    multi_view: bool,
    panes: [Pane; 4],
    reference_fit: InitialFit,
    perspective_fit: InitialFit,
    active: usize,
    input: usize,
    drag_owner: Option<usize>,
    showing_split: bool,
    initialized: bool,
    single_camera: Option<Camera>,
}

pub struct PaneView {
    pub slot: usize,
    pub camera: Camera,
    pub rect: Rect,
    pub painter: egui::Painter,
}

impl PaneView {
    /// A projected crosshair is display-only. Never pick again in the peer camera.
    pub fn working_point(&self, point: [f64; 3]) {
        let [x, y, z] = self.camera.project(point.map(|n| n as f32), self.rect);
        let center = egui::pos2(x, y);
        if !self.rect.contains(center) || (self.camera.perspective && z <= 0.1) {
            return;
        }
        let stroke = Stroke::new(1.5, crate::viewport::REFERENCE_COLOR);
        self.painter.circle_stroke(center, 5., stroke);
        for axis in [egui::Vec2::X, egui::Vec2::Y] {
            self.painter
                .line_segment([center - axis * 9., center - axis * 3.], stroke);
            self.painter
                .line_segment([center + axis * 3., center + axis * 9.], stroke);
        }
    }

    pub fn project(&self, point: [f64; 3]) -> egui::Pos2 {
        let [x, y, _] = self.camera.project(point.map(|v| v as f32), self.rect);
        egui::pos2(x, y)
    }

    pub fn segment(&self, a: [f64; 3], b: [f64; 3], stroke: Stroke) {
        if let Some(segment) = self.camera.segment(a, b, self.rect) {
            self.painter.line_segment(segment, stroke);
        }
    }
}

pub(super) struct Canvas {
    pub response: Response,
    pub slot: usize,
    pub passive: Vec<PaneView>,
    pub outer: Rect,
    pub changed_pane: bool,
}

impl ViewportPanes {
    /// Cabinet views are temporary, including when the user started in the
    /// four-pane layout. Never overwrite the user's cameras or layout choice.
    pub fn cabinet_layout(
        &mut self,
        camera: &mut Camera,
        open: bool,
        rotation: Option<f64>,
    ) -> bool {
        let changed = open != self.cabinet.is_some();
        if open {
            if self.cabinet.is_none() {
                let previous = std::mem::take(self);
                self.cabinet = Some(Box::new(CabinetLayout {
                    previous,
                    camera: *camera,
                    rotation: 0.,
                    fitted: Vec::new(),
                }));
            }
            if let (Some(layout), Some(angle)) = (&mut self.cabinet, rotation) {
                layout.rotation = angle as f32;
            }
        } else if let Some(layout) = self.cabinet.take() {
            *camera = layout.camera;
            *self = layout.previous;
        }
        changed
    }

    pub fn fit_cabinet(
        &mut self,
        camera: &mut Camera,
        document: EntityId,
        points: &[[f32; 3]],
        rect: Rect,
    ) {
        if let Some(layout) = &mut self.cabinet
            && !points.is_empty()
            && layout.fitted != points
        {
            layout.fitted = points.to_vec();
            self.fit_preview(camera, document, points, rect);
        }
    }

    pub fn layout_settings(&mut self, ui: &mut egui::Ui) {
        ui.strong(text("Viewport layout"));
        ui.horizontal(|ui| {
            for (multi, label) in [(false, "Single view"), (true, "Multi-view")] {
                if ui
                    .selectable_label(self.multi_view == multi, text(label))
                    .clicked()
                {
                    self.multi_view = multi;
                    ui.close();
                    ui.ctx().request_repaint();
                }
            }
        });
    }

    pub fn is_split(&self) -> bool {
        self.showing_split
    }

    fn link_references(&mut self, camera: Camera) {
        for (slot, axis) in REFERENCES {
            let view = &mut self.panes[slot].camera;
            view.target = camera.target;
            view.scale = camera.scale;
            view.perspective = false;
            view.orient(axis);
            if slot == FRONT
                && let Some(layout) = &self.cabinet
            {
                view.yaw = Camera::PLAN_YAW - layout.rotation;
            }
        }
    }

    fn remember_camera(&mut self, camera: Camera) {
        if self.input == PERSPECTIVE {
            self.panes[PERSPECTIVE].camera = Camera {
                perspective: true,
                ..camera
            };
        } else {
            self.link_references(camera);
        }
    }

    pub fn share_navigation(&mut self, camera: &mut Camera, passive: &mut [PaneView]) {
        if !self.showing_split {
            return;
        }
        self.remember_camera(*camera);
        *camera = self.panes[self.input].camera;
        for pane in passive {
            pane.camera = self.panes[pane.slot].camera;
        }
    }

    pub fn fit_preview(
        &mut self,
        camera: &mut Camera,
        document: EntityId,
        points: &[[f32; 3]],
        rect: Rect,
    ) {
        if !self.showing_split {
            camera.fit(points, rect);
            return;
        }
        let front = &self.panes[FRONT];
        let reference_rect = front.rect.unwrap_or(rect);
        let mut reference = front.camera;
        reference.fit(points, reference_rect);
        // A front elevation has no foreshortening. Fit its projected outline
        // so depth and the diagonal of a tall cabinet do not shrink the drawing.
        if self.cabinet.is_some() {
            let mut projected = egui::Rect::NOTHING;
            for &point in points {
                let [x, y, _] = reference.project(point, reference_rect);
                projected.extend_with(egui::pos2(x, y));
            }
            let zoom = (reference_rect.width() / projected.width().max(1.))
                .min(reference_rect.height() / projected.height().max(1.));
            reference.scale =
                (reference.scale * zoom * 0.80).clamp(Camera::MIN_SCALE, Camera::MAX_SCALE);
        }
        self.link_references(reference);
        self.reference_fit
            .settle_at(document, reference, reference_rect);
        let perspective = &mut self.panes[PERSPECTIVE];
        let perspective_rect = perspective.rect.unwrap_or(rect);
        perspective.camera.fit(points, perspective_rect);
        if self.cabinet.is_some() {
            perspective.camera.scale = (perspective.camera.scale * 1.18).min(Camera::MAX_SCALE);
        }
        self.perspective_fit
            .settle_at(document, perspective.camera, perspective_rect);
        *camera = self.panes[self.input].camera;
    }

    pub fn suspend(&mut self, camera: &mut Camera) {
        if self.showing_split {
            self.remember_camera(*camera);
            *camera = self.single_camera.take().unwrap_or(*camera);
            self.drag_owner = None;
            self.showing_split = false;
        }
    }

    pub fn quality(
        &self,
        camera: Camera,
        rect: Rect,
        bounds: [[f64; 3]; 2],
    ) -> Option<crate::viewport::DisplayQuality> {
        use crate::viewport::DisplayQuality;
        let active = DisplayQuality::for_view(camera, rect, bounds);
        if !self.showing_split {
            return active;
        }
        self.panes
            .iter()
            .enumerate()
            .filter(|(slot, _)| *slot != self.input)
            .filter_map(|(_, pane)| DisplayQuality::for_view(pane.camera, pane.rect?, bounds))
            .chain(active)
            .max()
    }

    pub fn allocate(
        &mut self,
        ui: &mut egui::Ui,
        camera: &mut Camera,
        available: bool,
        document: EntityId,
        bounds: Option<[[f64; 3]; 2]>,
    ) -> Canvas {
        let cabinet = self.cabinet.is_some();
        let requested = available && (self.multi_view || cabinet);
        // Keep dedicated plan and pattern canvases full width, including
        // when a modeling split is restored after leaving one.
        if !requested || ui.available_width() < 160. || ui.available_height() < 140. {
            let changed_pane = self.showing_split;
            if self.showing_split && available && !self.multi_view && !cabinet {
                self.suspend(camera);
                let mut enlarged = self.panes[self.active].camera;
                if let Some(rect) = self.panes[self.active].rect {
                    enlarged.scale = (enlarged.scale * ui.available_size().min_elem()
                        / rect.size().min_elem().max(1.))
                    .clamp(Camera::MIN_SCALE, Camera::MAX_SCALE);
                }
                *camera = enlarged;
            } else {
                self.suspend(camera);
            }
            let (outer, response) =
                ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
            return Canvas {
                response,
                slot: 0,
                passive: Vec::new(),
                outer,
                changed_pane,
            };
        }

        let previous = self.input;
        let was_split = self.showing_split;
        if was_split {
            self.remember_camera(*camera);
        } else {
            self.single_camera = Some(*camera);
        }
        self.showing_split = true;

        let (outer, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
        let slots: &[usize] = if cabinet {
            &[FRONT, PERSPECTIVE]
        } else {
            &[TOP, PERSPECTIVE, FRONT, SIDE]
        };
        let mut responses = Vec::with_capacity(slots.len());
        for &slot in slots {
            let pane = pane_rect(outer, slot, cabinet);
            let body = Rect::from_min_max(pane.min + vec2(0., HEADER), pane.max);
            self.panes[slot].rect = Some(body);
            responses.push((
                slot,
                ui.interact(
                    body,
                    ui.id().with(("viewport-pane", slot)),
                    Sense::click_and_drag(),
                ),
            ));
        }
        if !self.initialized {
            let scale = (camera.scale * responses[0].1.rect.size().min_elem()
                / outer.size().min_elem())
            .clamp(Camera::MIN_SCALE, Camera::MAX_SCALE);
            self.link_references(Camera { scale, ..*camera });
            self.panes[PERSPECTIVE].camera = Camera {
                yaw: Camera::PLAN_YAW + self.cabinet.as_ref().map_or(0., |c| 0.55 - c.rotation),
                pitch: 0.30,
                scale,
                target: camera.target,
                perspective: true,
                roll: 0.,
            };
            self.active = PERSPECTIVE;
            self.initialized = true;
        }
        // Fit the reference group once so its X and Z projections meet at the dividers.
        let front = &self.panes[FRONT];
        if let Some(fitted) = self
            .reference_fit
            .update(document, bounds, front.camera, front.rect)
        {
            self.link_references(fitted);
        }
        let perspective = &mut self.panes[PERSPECTIVE];
        if let Some(fitted) =
            self.perspective_fit
                .update(document, bounds, perspective.camera, perspective.rect)
        {
            perspective.camera = fitted;
        }

        let hovered = responses
            .iter()
            .find(|(_, r)| r.contains_pointer())
            .map(|(slot, _)| *slot);
        let can_twist = self.drag_owner.or(hovered) == Some(PERSPECTIVE)
            && ui.ctx().os() == egui::os::OperatingSystem::Mac;
        let (pressed, down, navigated) = ui.input(|input| {
            (
                input.pointer.any_pressed(),
                input.pointer.any_down(),
                input.events.iter().any(|event| {
                    matches!(event, egui::Event::MouseWheel { .. } | egui::Event::Zoom(_))
                        || can_twist && crate::camera_gestures::is_twist(event)
                }),
            )
        });
        if pressed && self.drag_owner.is_none() {
            self.drag_owner = hovered;
        }
        if (pressed || navigated)
            && let Some(slot) = self.drag_owner.or(hovered)
        {
            self.active = slot;
        }
        let mut header_hover = None;
        for &slot in slots {
            let label = LABELS[slot];
            let rect = pane_rect(outer, slot, cabinet);
            let response = ui.interact(
                rect.with_max_y(rect.min.y + HEADER),
                ui.id().with(("viewport-pane-header", slot)),
                Sense::click(),
            );
            response.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::WidgetType::SelectableLabel,
                    ui.is_enabled(),
                    self.active == slot,
                    text(label),
                )
            });
            if response.hovered() {
                header_hover = Some(slot);
            }
            if response.clicked() {
                self.active = slot;
                ui.ctx().request_repaint();
            }
        }
        // A hover drives live picking. Only the pane the user clicks or
        // navigates owns the shared camera controls when the pointer leaves.
        self.input = self.drag_owner.or(hovered).unwrap_or(self.active);
        if !down {
            self.drag_owner = None;
        }

        for &slot in slots {
            let label = LABELS[slot];
            let rect = pane_rect(outer, slot, cabinet);
            let active = slot == self.active;
            let header = rect.with_max_y(rect.min.y + HEADER);
            ui.painter().rect_filled(
                header,
                0.,
                if active {
                    Color32::from_rgb(39, 62, 82)
                } else if header_hover == Some(slot) {
                    Color32::from_rgb(37, 47, 60)
                } else {
                    Color32::from_rgb(31, 39, 50)
                },
            );
            if active {
                ui.painter().rect_stroke(
                    rect,
                    0.,
                    Stroke::new(1., Color32::from_rgb(83, 144, 182)),
                    egui::StrokeKind::Inside,
                );
            }
            ui.painter().text(
                header.left_center() + vec2(8., 0.),
                egui::Align2::LEFT_CENTER,
                text(label),
                egui::TextStyle::Small.resolve(ui.style()),
                if active {
                    ui.visuals().strong_text_color()
                } else {
                    ui.visuals().text_color()
                },
            );
        }
        *camera = self.panes[self.input].camera;
        let index = responses
            .iter()
            .position(|(slot, _)| *slot == self.input)
            .expect("input belongs to a visible pane");
        let (_, response) = responses.remove(index);
        let passive = responses
            .into_iter()
            .map(|(slot, response)| PaneView {
                slot,
                rect: response.rect,
                camera: self.panes[slot].camera,
                painter: ui.painter().with_clip_rect(response.rect),
            })
            .collect();
        Canvas {
            response,
            slot: self.input,
            passive,
            outer,
            changed_pane: !was_split || self.input != previous,
        }
    }

    #[cfg(test)]
    pub fn snapshot(&self, camera: Camera, rect: Option<Rect>) -> Vec<(Camera, Rect)> {
        if !self.showing_split {
            return rect.into_iter().map(|rect| (camera, rect)).collect();
        }
        self.panes
            .iter()
            .enumerate()
            .filter_map(|(slot, pane)| {
                Some((
                    if slot == self.input {
                        camera
                    } else {
                        pane.camera
                    },
                    pane.rect?,
                ))
            })
            .collect()
    }
}
