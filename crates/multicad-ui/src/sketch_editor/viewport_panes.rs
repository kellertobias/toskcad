use crate::{camera::Camera, initial_fit::InitialFit, localization::text, navigation::AxisView};
use eframe::egui::{self, Color32, Rect, Response, Sense, Stroke, Vec2, vec2};
use multicad_core::document::EntityId;

const GAP: f32 = 3.;
const HEADER: f32 = 24.;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Layout {
    #[default]
    Single,
    Two,
    Three,
    Four,
}

impl Layout {
    fn label(self) -> &'static str {
        match self {
            Self::Single => "Single view",
            Self::Two => "Two views",
            Self::Three => "Three views",
            Self::Four => "Four views",
        }
    }

    fn count(self) -> usize {
        match self {
            Self::Single => 1,
            Self::Two => 2,
            Self::Three => 3,
            Self::Four => 4,
        }
    }

    fn rect(self, outer: Rect, slot: usize) -> Rect {
        let half_width = (outer.width() - GAP) * 0.5;
        if self == Self::Three {
            if slot == 0 {
                return outer.with_max_x(outer.min.x + half_width);
            }
            let size = vec2(half_width, (outer.height() - GAP) * 0.5);
            return Rect::from_min_size(
                outer.min + vec2(half_width + GAP, (slot - 1) as f32 * (size.y + GAP)),
                size,
            );
        }
        let rows = if self == Self::Four { 2. } else { 1. };
        let size = vec2(half_width, (outer.height() + GAP) / rows - GAP);
        Rect::from_min_size(
            outer.min + vec2((slot % 2) as f32, (slot / 2) as f32) * (size + Vec2::splat(GAP)),
            size,
        )
    }
}

#[derive(Clone, Copy)]
enum Orientation {
    Perspective,
    Axis(AxisView),
}

impl Orientation {
    const PRESETS: [Self; 7] = [
        Self::Perspective,
        Self::Axis(AxisView::NegativeY),
        Self::Axis(AxisView::PositiveX),
        Self::Axis(AxisView::PositiveZ),
        Self::Axis(AxisView::PositiveY),
        Self::Axis(AxisView::NegativeX),
        Self::Axis(AxisView::NegativeZ),
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Perspective => "Perspective",
            Self::Axis(AxisView::NegativeY) => "Front",
            Self::Axis(AxisView::PositiveX) => "Side",
            Self::Axis(AxisView::PositiveZ) => "Top",
            Self::Axis(AxisView::PositiveY) => "Rear",
            Self::Axis(AxisView::NegativeX) => "Left",
            Self::Axis(AxisView::NegativeZ) => "Bottom",
        }
    }

    fn current_label(camera: Camera) -> &'static str {
        if camera.perspective {
            return Self::Perspective.label();
        }
        let toward_eye = camera.basis()[2];
        AxisView::ALL
            .into_iter()
            .find(|axis| axis.vector() == toward_eye)
            .map_or("Orthographic", |axis| Self::Axis(axis).label())
    }

    fn apply(self, camera: &mut Camera) {
        match self {
            Self::Perspective => {
                let home = Camera::model_home();
                camera.yaw = home.yaw;
                camera.pitch = home.pitch;
                camera.roll = 0.;
                camera.perspective = true;
            }
            Self::Axis(axis) => {
                camera.orient(axis);
                camera.perspective = false;
            }
        }
    }
}

pub(super) fn fixed_axis(camera: Camera) -> bool {
    !camera.perspective
        && AxisView::ALL
            .iter()
            .any(|axis| axis.vector() == camera.basis()[2])
}

#[derive(Default)]
struct Pane {
    camera: Camera,
    fit: InitialFit,
    rect: Option<Rect>,
}

#[derive(Default)]
pub(super) struct ViewportPanes {
    layout: Layout,
    panes: [Pane; 4],
    active: usize,
    input: usize,
    drag_owner: Option<usize>,
    showing_split: bool,
    initialized: bool,
    single_camera: Option<Camera>,
}

pub(super) struct PaneView {
    pub slot: usize,
    pub camera: Camera,
    pub rect: Rect,
    pub painter: egui::Painter,
}

impl PaneView {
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
    pub fn layout_control(&mut self, ui: &mut egui::Ui) {
        let menu = ui.horizontal(|ui| {
            ui.menu_button(text("Viewport layout"), |ui| {
                for layout in [Layout::Single, Layout::Two, Layout::Three, Layout::Four] {
                    if ui
                        .selectable_label(self.layout == layout, text(layout.label()))
                        .clicked()
                    {
                        self.layout = layout;
                        ui.close();
                    }
                }
            })
            .response
        });
        menu.inner.on_hover_text(text(self.layout.label()));
    }

    pub fn is_split(&self) -> bool {
        self.showing_split
    }

    pub fn suspend(&mut self, camera: &mut Camera) {
        if self.showing_split {
            self.panes[self.input].camera = *camera;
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
        self.panes[..self.layout.count()]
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
        let requested = available && self.layout != Layout::Single;
        // Keep dedicated plan and pattern canvases full width, including
        // when a modeling split is restored after leaving one.
        if !requested || ui.available_width() < 160. || ui.available_height() < 140. {
            let changed_pane = self.showing_split;
            if self.showing_split && available && self.layout == Layout::Single {
                let mut enlarged = if self.input == self.active {
                    *camera
                } else {
                    self.panes[self.active].camera
                };
                if let Some(rect) = self.panes[self.active].rect {
                    enlarged.scale = (enlarged.scale * ui.available_size().min_elem()
                        / rect.size().min_elem().max(1.))
                    .clamp(0.02, 100.);
                }
                self.suspend(camera);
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

        let count = self.layout.count();
        let previous = self.input;
        if self.showing_split {
            self.panes[previous].camera = *camera;
        } else {
            self.single_camera = Some(*camera);
        }
        self.showing_split = true;
        self.active = self.active.min(count - 1);
        self.drag_owner = self.drag_owner.filter(|&slot| slot < count);

        let (outer, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
        let mut responses = Vec::with_capacity(count);
        for (slot, pane) in self.panes[..count].iter_mut().enumerate() {
            let rect = self.layout.rect(outer, slot);
            let body = Rect::from_min_max(rect.min + vec2(0., HEADER), rect.max);
            pane.rect = Some(body);
            if !self.initialized {
                pane.camera = *camera;
                pane.camera.scale = (camera.scale
                    * (body.size().min_elem() / outer.size().min_elem()))
                .clamp(0.02, 100.);
                Orientation::PRESETS[slot].apply(&mut pane.camera);
            }
            if let Some(fitted) = pane.fit.update(document, bounds, pane.camera, pane.rect) {
                pane.camera = fitted;
            }
            responses.push(ui.interact(
                body,
                ui.id().with(("viewport-pane", slot)),
                Sense::click_and_drag(),
            ));
        }
        if !self.initialized {
            // These panes may first appear after the user chose the two-view preset.
            for (slot, pane) in self.panes.iter_mut().enumerate().skip(count) {
                pane.camera = *camera;
                pane.camera.scale = (camera.scale * 0.5).clamp(0.02, 100.);
                Orientation::PRESETS[slot].apply(&mut pane.camera);
            }
            self.initialized = true;
        }

        let hovered = responses.iter().position(Response::contains_pointer);
        let (pressed, down, scroll) = ui.input(|input| {
            (
                input.pointer.any_pressed(),
                input.pointer.any_down(),
                input.events.iter().any(|event| {
                    matches!(event, egui::Event::MouseWheel { .. } | egui::Event::Zoom(_))
                }),
            )
        });
        if pressed && self.drag_owner.is_none() {
            self.drag_owner = hovered;
        }
        if (pressed || scroll)
            && let Some(slot) = self.drag_owner.or(hovered)
        {
            self.active = slot;
        }
        // A hover drives live picking. Only the pane the user clicks or
        // navigates owns the shared camera controls when the pointer leaves.
        self.input = self.drag_owner.or(hovered).unwrap_or(self.active);
        if !down {
            self.drag_owner = None;
        }

        let mut choose = None;
        for (slot, pane) in self.panes[..count].iter().enumerate() {
            let rect = self.layout.rect(outer, slot);
            let active = slot == self.active;
            let header = rect.with_max_y(rect.min.y + HEADER);
            ui.painter().rect_filled(
                header,
                0.,
                if active {
                    Color32::from_rgb(39, 62, 82)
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
            ui.scope_builder(
                egui::UiBuilder::new()
                    .id_salt(("viewport-pane-header", slot))
                    .max_rect(header.shrink2(vec2(5., 1.)))
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
                |ui| {
                    ui.menu_button(text(Orientation::current_label(pane.camera)), |ui| {
                        for orientation in Orientation::PRESETS {
                            if ui.button(text(orientation.label())).clicked() {
                                choose = Some((slot, orientation));
                                ui.close();
                            }
                        }
                    })
                    .response
                    .on_hover_text(text("Set view orientation"));
                },
            );
        }
        if let Some((slot, orientation)) = choose {
            orientation.apply(&mut self.panes[slot].camera);
            self.panes[slot].fit.settle();
            self.active = slot;
            self.input = slot;
        }
        *camera = self.panes[self.input].camera;
        let passive = responses
            .iter()
            .enumerate()
            .filter(|(slot, _)| *slot != self.input)
            .map(|(slot, response)| PaneView {
                slot,
                rect: response.rect,
                camera: self.panes[slot].camera,
                painter: ui.painter().with_clip_rect(response.rect),
            })
            .collect();
        Canvas {
            response: responses.swap_remove(self.input),
            slot: self.input,
            passive,
            outer,
            changed_pane: self.input != previous || choose.is_some(),
        }
    }

    #[cfg(test)]
    pub fn snapshot(&self, camera: Camera, rect: Option<Rect>) -> Vec<(Camera, Rect)> {
        if !self.showing_split {
            return rect.into_iter().map(|rect| (camera, rect)).collect();
        }
        self.panes[..self.layout.count()]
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
