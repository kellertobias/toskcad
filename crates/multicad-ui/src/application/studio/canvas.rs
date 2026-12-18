use super::*;

pub(super) fn camera_frame(pane: egui::Rect) -> egui::Rect {
    let aspect = STILL[0] as f32 / STILL[1] as f32;
    let height = pane.height().min(pane.width() / aspect) * 0.90;
    egui::Rect::from_center_size(pane.center(), egui::vec2(height * aspect, height))
}

impl RenderArea {
    pub(super) fn preview(pane: egui::Rect, interactive: bool) -> Self {
        let budget = if interactive {
            INTERACTIVE_PIXELS
        } else {
            PREVIEW_PIXELS
        };
        let [w, h] = [pane.width(), pane.height()].map(|v| f64::from(v.max(1.)));
        // Reserve one pixel per side for rounding up without exceeding the sample budget.
        let density = (budget as f64 / ((w + 1.) * (h + 1.)))
            .sqrt()
            .min(1.)
            .min(4096. / w.max(h));
        let size = [w, h].map(|v| (v * density).ceil() as usize);
        let crop = camera_frame(pane).size();
        Self {
            size,
            frame: [crop.x, crop.y].map(|v| f64::from(v) * density),
            interactive,
        }
    }
}

fn draw_frame(painter: &egui::Painter, pane: egui::Rect, frame: egui::Rect) {
    // Four disjoint strips avoid darkening the corners twice.
    for (a, b) in [
        (pane.min, egui::pos2(pane.right(), frame.top())),
        (egui::pos2(pane.left(), frame.bottom()), pane.max),
        (egui::pos2(pane.left(), frame.top()), frame.left_bottom()),
        (frame.right_top(), egui::pos2(pane.right(), frame.bottom())),
    ] {
        painter.rect_filled(
            egui::Rect::from_min_max(a, b),
            0.,
            Color32::from_black_alpha(95),
        );
    }
    for (width, color) in [(2., Color32::from_black_alpha(215)), (1., Color32::WHITE)] {
        painter.rect_stroke(
            frame,
            0.,
            egui::Stroke::new(width, color),
            egui::StrokeKind::Outside,
        );
    }
}

impl Studio {
    fn place(&mut self, doc: &Document, scene: &Scene, pixel: [f64; 2]) -> Result<(), String> {
        let ray =
            raster::ray(&self.config.camera, STILL, pixel).ok_or("Check the camera position")?;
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

    fn markers(
        &mut self,
        ui: &egui::Ui,
        rect: egui::Rect,
        frame: egui::Rect,
        click: Option<egui::Pos2>,
    ) -> bool {
        for (i, light) in self.config.lights.iter().enumerate() {
            let RenderLight::Point { position_mm, .. } = light else {
                continue;
            };
            let Some([x, y]) = raster::project(&self.config.camera, STILL, *position_mm) else {
                continue;
            };
            let center = frame.min
                + egui::vec2(
                    frame.width() * x as f32 / STILL[0] as f32,
                    frame.height() * y as f32 / STILL[1] as f32,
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
        let rect = ui.available_rect_before_wrap();
        self.rect = Some(rect);
        let frame = camera_frame(rect);
        let response = ui.allocate_rect(rect, egui::Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        if let (Some(texture), Some(shown)) = (&self.texture, &self.shown) {
            // Preserve square pixels as the viewport changes, even while the next frame is pending.
            let scale = frame.height() / shown.area.frame[1] as f32;
            let [w, h] = texture.size();
            let image_rect =
                egui::Rect::from_center_size(rect.center(), egui::vec2(w as f32, h as f32) * scale);
            painter.image(
                texture.id(),
                image_rect,
                egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
                Color32::WHITE,
            );
        }
        draw_frame(&painter, rect, frame);
        if self.pick == Pick::Part && frame.bottom() + 34. < rect.bottom() {
            let hint = painter.layout_no_wrap(
                text("Drag to orbit · Scroll to zoom · Click a part to edit its surface")
                    .to_owned(),
                egui::FontId::proportional(12.),
                Color32::WHITE,
            );
            if hint.size().x + 32. < rect.width() {
                let bounds = egui::Align2::CENTER_BOTTOM
                    .anchor_size(rect.center_bottom() - egui::vec2(0., 11.), hint.size());
                painter.rect_filled(
                    bounds.expand2(egui::vec2(8., 4.)),
                    4.,
                    Color32::from_black_alpha(155),
                );
                painter.galley(bounds.min, hint, Color32::WHITE);
            }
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
        if self.panel == Panel::Lights
            && self.pick == Pick::Part
            && self.markers(ui, rect, frame, click)
        {
            return Ok(());
        }
        if let Some(pos) = click {
            if !self.shown.as_ref().is_some_and(|frame| {
                frame.stamp == scene.stamp() && frame.config.camera == self.config.camera
            }) {
                return Err(text("Wait for the camera preview").into());
            }
            // Do not clamp UVs. Geometry outside the camera remains selectable.
            let uv = (pos - frame.min) / frame.size();
            self.place(
                doc,
                scene,
                [uv.x as f64 * STILL[0] as f64, uv.y as f64 * STILL[1] as f64],
            )?;
        }
        Ok(())
    }
}
