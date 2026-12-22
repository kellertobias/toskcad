//! A read-only occurrence view. The camera, grid and mouse gestures match Model.
use crate::{
    camera::Camera,
    camera_gestures,
    egui::{self, Align2, Color32, Stroke, Vec2},
    localization::text,
    navigation::{self, DisplayStyle},
    viewport::{self, Scene},
};
use multicad_core::model::OccurrencePath;
use std::{collections::BTreeMap, sync::Arc};

#[derive(Default)]
pub(super) struct Canvas {
    scene: Option<Arc<Scene>>,
    colors: BTreeMap<OccurrencePath, [u8; 4]>,
    contours: BTreeMap<OccurrencePath, viewport::ForceContour>,
    camera: Camera,
    style: Option<DisplayStyle>,
    grid: bool,
    spacing: Option<f64>,
    size: Vec2,
}

impl Canvas {
    pub(super) fn show(
        &mut self,
        ui: &mut egui::Ui,
        scene: &Scene,
        colors: &BTreeMap<OccurrencePath, [u8; 4]>,
        overlay: Option<super::balance::Overlay<'_>>,
        preview: Option<&super::preview::Preview>,
        checks: &[multicad_core::simulation::ConnectionCheck],
    ) -> Result<Option<Option<OccurrencePath>>, String> {
        let changed = self
            .scene
            .as_ref()
            .is_none_or(|view| !view.display_origin_matches(scene));
        let initial = changed || self.colors.is_empty();
        let empty = BTreeMap::new();
        let contours = preview.map_or(&empty, |p| &p.contours);
        if changed || &self.colors != colors || &self.contours != contours {
            self.scene = Some(scene.force_presentation(colors, contours)?);
            self.contours.clone_from(contours);
            self.colors.clone_from(colors);
        }
        let view = self.scene.clone().expect("prepared force view");
        let (rect, response) = ui.allocate_exact_size(
            ui.available_size().max(Vec2::splat(1.)),
            egui::Sense::click_and_drag(),
        );
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0., Color32::from_rgb(21, 27, 34));
        if initial {
            self.camera = Camera::model_home();
        } else if self.size != rect.size() && self.size.min_elem() > 0. {
            self.camera.scale = (self.camera.scale * rect.size().min_elem() / self.size.min_elem())
                .clamp(Camera::MIN_SCALE, Camera::MAX_SCALE);
        }
        self.size = rect.size();
        let style = self.style.get_or_insert(DisplayStyle::VisibleEdges);
        egui::Area::new(ui.id().with("force-orientation"))
            .movable(false)
            .pivot(Align2::RIGHT_TOP)
            .fixed_pos(rect.right_top() - Vec2::new(8., -4.))
            .show(ui.ctx(), |ui| {
                navigation::orientation(ui, &mut self.camera);
            });
        let actions = egui::Area::new(ui.id().with("force-camera-toolbar"))
            .movable(false)
            .pivot(Align2::RIGHT_BOTTOM)
            .fixed_pos(rect.right_bottom() - Vec2::splat(12.))
            .show(ui.ctx(), |ui| {
                navigation::toolbar(ui, &mut self.camera, style, |ui| {
                    ui.checkbox(&mut self.grid, text("XY grid"));
                    ui.horizontal(|ui| {
                        ui.label(text("Spacing · mm"));
                        ui.add(
                            egui::DragValue::new(self.spacing.get_or_insert(10.))
                                .range(0.01..=10000.),
                        );
                    });
                })
            })
            .inner;
        if actions.home {
            self.camera = Camera::model_home();
        }
        if (initial || actions.home || actions.fit)
            && let Some(bounds) = view.world_bounds()
        {
            self.camera.fit(&bounds.map(|p| p.map(|x| x as f32)), rect);
        }
        let pick = |camera: Camera, pos| {
            camera
                .ray(pos, rect)
                .and_then(|ray| view.pick_display_leaf(ray, None))
        };
        let before = self.camera;
        camera_gestures::navigate_view(
            ui,
            &response,
            &mut self.camera,
            camera_gestures::Navigation::Orbit,
            None,
        );
        // Presentation scenes intentionally reject Model's semantic picks.
        // Anchor zoom to the front-most displayed occurrence instead.
        if self.camera.scale != before.scale
            && let Some(hit) = response
                .hover_pos()
                .and_then(|p| pick(before, p))
                .or_else(|| pick(before, rect.center()))
        {
            self.camera.retain_zoom_anchor(hit.point_mm, before.scale);
        }
        if self.grid {
            for [a, b] in viewport::floor_grid(self.camera, rect, self.spacing.unwrap_or(10.)) {
                if let Some(segment) = self.camera.segment(a, b, rect) {
                    painter.line_segment(segment, Stroke::new(0.5, Color32::from_gray(47)));
                }
            }
        }
        let mut selection = response.clicked().then(|| {
            response
                .interact_pointer_pos()
                .and_then(|p| pick(self.camera, p))
                .map(|hit| hit.path)
        });
        let pointer = response.hover_pos();
        if let Some(preview) = preview
            && !response.dragged()
            && let Some(hit) = response.hover_pos().and_then(|pos| pick(self.camera, pos))
        {
            if let Some(kg) = preview.payloads.get(&hit.path) {
                response.on_hover_text_at_pointer(format!("{} kg", super::number(*kg)));
            } else if let Some(mm) = preview.probe(&hit.path, hit.point_mm) {
                response.on_hover_text_at_pointer(format!("{} mm", super::number(mm)));
            }
        }
        viewport::paint_scene(&painter, rect, view, self.camera, None, *style);
        if let Some(overlay) = overlay {
            overlay.paint(&painter, self.camera, rect);
        }
        // A plate or panel may hide the actual screw. Project the saved
        // receiver contact so a small or occluded fixing remains selectable.
        let mut closest = 13.;
        for (i, check) in checks.iter().enumerate() {
            let multicad_core::simulation::ConnectionKind::Library { install } = check.kind else {
                continue;
            };
            let Some(path) = check.markers.first() else {
                continue;
            };
            let Some(&[r, g, b, a]) = colors.get(path) else {
                continue;
            };
            let p = install.origin_mm;
            let Some([at, _]) = self.camera.segment(p, p, rect) else {
                continue;
            };
            if !rect.contains(at) {
                continue;
            }
            let distance = pointer.map_or(f32::INFINITY, |p| p.distance(at));
            let hovered = distance <= 13.;
            if selection.is_some() && distance <= closest {
                closest = distance;
                selection = Some(Some(path.clone()));
            }
            painter.circle_filled(at, 12., Color32::from_rgba_unmultiplied(r, g, b, a));
            painter.circle_stroke(
                at,
                12.,
                Stroke::new(
                    1.5,
                    if hovered {
                        Color32::WHITE
                    } else {
                        Color32::BLACK
                    },
                ),
            );
            painter.text(
                at,
                Align2::CENTER_CENTER,
                format!("#{}", i + 1),
                egui::FontId::proportional(11.),
                Color32::BLACK,
            );
        }
        Ok(selection)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{application::frame_tests::wood_joint_panels, modeling::native_fixture};
    use multicad_core::{
        commands::{Actor, Channel},
        model::{
            ComponentPlacementRequest, NumericTransform, PanelPlane, angle, length,
            prepare_place_component,
        },
    };

    #[test]
    fn forces_canvas_draws_and_picks_only_the_requested_native_occurrence() {
        let (mut session, [part]) =
            wood_joint_panels(20., [("Shelf", PanelPlane::Xy, [0.; 3], 500., 200.)]);
        let placement = ComponentPlacementRequest::new(
            part,
            NumericTransform {
                translation: [800., 40., 70.].map(length),
                angle: angle(90.),
                ..Default::default()
            },
        );
        let prepared = prepare_place_component(
            &session,
            session.revision(),
            Actor::local(Channel::Ui),
            &placement,
        )
        .unwrap();
        session.commit(prepared.prepared).unwrap();
        let model = multicad_model::Compiler::default()
            .compile(session.document(), session.revision())
            .unwrap();
        let source = native_fixture::scene(session.document(), model.snapshot(), 1).unwrap();
        let occurrence = source
            .assembly_evaluation()
            .unwrap()
            .leaves
            .iter()
            .find(|leaf| leaf.path.root == placement.instance)
            .unwrap();
        let native = source.native_leaf_bounds(occurrence).unwrap();
        let placed = source.native_instance_bounds(placement.instance).unwrap();
        for (actual, expected) in native
            .into_iter()
            .flatten()
            .zip(placed.into_iter().flatten())
        {
            assert!((actual - expected).abs() < 1e-6);
        }

        let color = [192, 122, 45, 255];
        let colors = BTreeMap::from([(occurrence.path.clone(), color)]);
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(740., 520.));
        let mut canvas = Canvas::default();
        let mut frame = |events| {
            let mut selected = None;
            ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                },
                |ui| {
                    if let Some(click) = canvas.show(ui, &source, &colors, None, None, &[]).unwrap()
                    {
                        selected = Some(click);
                    }
                },
            )
            .drop_without_applying_deltas();
            selected
        };
        assert_eq!(frame(vec![]), None);
        let view = viewport::painted_scene(&ctx).unwrap();
        assert_eq!(view.instances().len(), 1);
        assert_eq!(view.instances()[0].color, color);
        assert_eq!(view.instances()[0].geometry, occurrence.producer);
        assert_eq!(view.instances()[0].transform.rigid_pose(), occurrence.pose);
        assert!(!view.is_full_model());
        let mut click = |pos| {
            let button = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            frame(vec![egui::Event::PointerMoved(pos), button(true)]);
            frame(vec![button(false)])
        };
        assert_eq!(click(screen.center()), Some(Some(occurrence.path.clone())));
        assert_eq!(click(egui::pos2(40., 40.)), Some(None));
        assert!(Arc::ptr_eq(&view, &viewport::painted_scene(&ctx).unwrap()));
        let hidden = source
            .force_presentation(&BTreeMap::new(), &BTreeMap::new())
            .unwrap();
        assert!(hidden.instances().is_empty());
        let mut stale = occurrence.path.clone();
        stale.members.push(placement.driver);
        assert!(
            source
                .force_presentation(&BTreeMap::from([(stale, color)]), &BTreeMap::new())
                .is_err()
        );
        assert!(source.is_full_model());
    }
}
