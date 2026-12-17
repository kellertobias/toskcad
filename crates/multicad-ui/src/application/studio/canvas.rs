use super::*;

impl Studio {
    fn place(&mut self, doc: &Document, scene: &Scene, pixel: [f64; 2]) -> Result<(), String> {
        let ray =
            raster::ray(&self.config.camera, PREVIEW, pixel).ok_or("Check the camera position")?;
        let Some((owner, point)) = raster::pick(scene, &self.scope(doc, scene)?, ray)? else {
            self.error = Some(text("Click a visible surface").into());
            return Ok(());
        };
        // Offset new positions toward the viewer rather than burying them
        // inside the selected object. Exact values remain editable.
        let toward_eye =
            |scale: f64| std::array::from_fn(|i| point[i] - ray.direction()[i] * self.size * scale);
        match self.pick {
            Pick::Target => self.config.camera.target_mm = point,
            Pick::Eye => self.config.camera.eye_mm = toward_eye(0.65),
            Pick::Light => match self.config.lights.get_mut(self.light) {
                Some(RenderLight::Point { position_mm, .. }) => *position_mm = toward_eye(0.2),
                Some(RenderLight::Sun { direction, .. }) => {
                    *direction = std::array::from_fn(|i| point[i] - self.config.camera.eye_mm[i])
                }
                None => return Err(text("Choose a light").into()),
            },
            Pick::Part => {
                if self.draft.is_some() {
                    return Err(text("Apply or revert the pending Surface edit.").into());
                }
                self.part = part_id(doc, owner);
                self.face = scene
                    .pick_face(ray)
                    .filter(|h| h.instance == owner)
                    .and_then(|h| h.intent.map(|intent| (owner, intent)));
                self.panel = Panel::Surface;
            }
        }
        self.pick = Pick::Part;
        self.error = None;
        Ok(())
    }

    fn markers(&mut self, ui: &egui::Ui, rect: egui::Rect, click: Option<egui::Pos2>) -> bool {
        for (i, light) in self.config.lights.iter().enumerate() {
            let RenderLight::Point { position_mm, .. } = light else {
                continue;
            };
            let Some([x, y]) = raster::project(&self.config.camera, PREVIEW, *position_mm) else {
                continue;
            };
            let center = rect.min
                + egui::vec2(
                    rect.width() * x as f32 / PREVIEW[0] as f32,
                    rect.height() * y as f32 / PREVIEW[1] as f32,
                );
            if !rect.contains(center) {
                continue;
            }
            let fill = if i == self.light {
                Color32::GOLD
            } else {
                Color32::WHITE
            };
            ui.painter_at(rect)
                .circle(center, 7., fill, egui::Stroke::new(2., Color32::BLACK));
            if click.is_some_and(|p| p.distance(center) < 12.) {
                self.light = i;
                return true;
            }
        }
        false
    }

    pub(super) fn canvas(
        &mut self,
        ui: &mut egui::Ui,
        scene: &Scene,
        doc: &Document,
    ) -> Result<(), String> {
        ui.horizontal_wrapped(|ui| {
            ui.label(text(match self.pick {
                Pick::Target => "Click a surface to aim the camera.",
                Pick::Eye => "Click a surface to place the camera in front of it.",
                Pick::Light => "Click a point in the preview.",
                Pick::Part => "Drag to orbit · Scroll to zoom · Click a part to edit its surface",
            }));
            if self.pick != Pick::Part && ui.button(text("Cancel placement")).clicked() {
                self.pick = Pick::Part;
            }
            if self.work.is_some() {
                ui.spinner();
            }
        });
        let available = ui.available_size();
        let size = egui::vec2(16., 9.) * (available.x / 16.).min(available.y / 9.).max(0.01);
        let rect = egui::Rect::from_center_size(ui.available_rect_before_wrap().center(), size);
        self.rect = Some(rect);
        let response = ui.allocate_rect(rect, egui::Sense::click_and_drag());
        if let Some(texture) = &self.texture {
            ui.painter().image(
                texture.id(),
                rect,
                egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
                Color32::WHITE,
            );
        }
        if response.dragged() || response.hovered() {
            let delta = if response.dragged() {
                ui.input(|i| i.pointer.delta())
            } else {
                egui::Vec2::ZERO
            };
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            if delta != egui::Vec2::ZERO || scroll != 0. {
                tools::orbit(&mut self.config.camera, delta, scroll);
            }
        }
        let click = response
            .interact_pointer_pos()
            .filter(|_| response.clicked());
        if self.panel == Panel::Lights && self.pick == Pick::Part && self.markers(ui, rect, click) {
            return Ok(());
        }
        if let Some(pos) = click {
            if !self.shown.as_ref().is_some_and(|frame| {
                frame.stamp == scene.stamp() && frame.config.camera == self.config.camera
            }) {
                return Err(text("Wait for the camera preview").into());
            }
            let uv = (pos - rect.min) / size;
            self.place(
                doc,
                scene,
                [
                    uv.x as f64 * PREVIEW[0] as f64,
                    uv.y as f64 * PREVIEW[1] as f64,
                ],
            )?;
        }
        Ok(())
    }
}
