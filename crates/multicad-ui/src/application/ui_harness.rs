//! Full-application UI harness for modelling tool tests (CAD-408/410):
//! native backends, real key and pointer events, bounded readiness waits.
use super::*;
use crate::modeling::native_fixture::NativeBackend;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

pub(super) struct Storage;
impl DocumentStorage for Storage {
    fn save(&mut self, _: &std::path::Path, _: &Document) -> Result<(), String> {
        Err("unused".into())
    }
    fn load(&mut self, _: &std::path::Path) -> Result<Document, String> {
        Err("unused".into())
    }
}
pub(super) const SIZE: egui::Vec2 = egui::vec2(1360., 860.);
pub(super) struct Harness {
    pub(super) app: Application,
    pub(super) ctx: egui::Context,
    size: egui::Vec2,
}
impl Harness {
    pub(super) fn resize(&mut self, size: egui::Vec2) {
        self.size = size;
        self.frame(vec![]);
    }

    pub(super) fn new(document: Document) -> Self {
        Self::with_size(document, SIZE)
    }

    pub(super) fn with_size(document: Document, size: egui::Vec2) -> Self {
        let mut app = Application::with_document(Box::new(Storage), document).unwrap();
        app.pending_files.clear();
        app.set_scene_backends(Arc::new(|| Box::new(NativeBackend::new())));
        app.set_model_backends(Arc::new(|| Box::new(NativeBackend::new())));
        app.mode = Mode::Model;
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        crate::theme::configure(&ctx);
        let mut h = Self { app, ctx, size };
        h.until("the native model", |app| {
            let p = app.current();
            p.scene
                .is_current(p.session.document().id(), p.session.revision())
        });
        // The scene can arrive on frame one, before the viewport has a
        // previous rectangle. Give initial framing both inputs before
        // tests set their own camera or project pointer coordinates.
        h.frame(vec![]);
        h
    }
    pub(super) fn render(&mut self, events: Vec<egui::Event>) -> egui::FullOutput {
        self.ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, self.size)),
                events,
                focused: true,
                ..Default::default()
            },
            |ui| self.app.show(ui),
        )
    }
    pub(super) fn frame(&mut self, events: Vec<egui::Event>) {
        self.render(events).drop_without_applying_deltas();
    }
    /// Run frames until `done` holds; fails after a bounded wait.
    pub(super) fn until(&mut self, what: &str, done: impl Fn(&Application) -> bool) {
        self.until_with_timeout(what, Duration::from_secs(20), done);
    }

    pub(super) fn until_with_timeout(
        &mut self,
        what: &str,
        timeout: Duration,
        done: impl Fn(&Application) -> bool,
    ) {
        let deadline = Instant::now() + timeout;
        while !done(&self.app) {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            self.frame(vec![]);
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    pub(super) fn key(&mut self, key: egui::Key) {
        for pressed in [true, false] {
            self.frame(vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }]);
        }
    }
    pub(super) fn texts(&mut self) -> Vec<String> {
        let out = self.render(vec![]);
        let texts = out
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                _ => None,
            })
            .collect();
        out.drop_without_applying_deltas();
        texts
    }
    /// Click into the text field drawn right under `label`, replace its text
    /// and press Enter in the same frame, as typing then Enter does.
    pub(super) fn type_into_field_and_enter(&mut self, label: &str, text: &str) {
        self.replace_field(label, text, true);
    }
    pub(super) fn type_into_field(&mut self, label: &str, text: &str) {
        self.replace_field(label, text, false);
    }
    fn replace_field(&mut self, label: &str, text: &str, enter: bool) {
        let out = self.render(vec![]);
        let caption = out
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == label => {
                    Some(egui::Rect::from_min_size(t.pos, t.galley.size()))
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("Missing {label}"));
        let nodes = &out.platform_output.accesskit_update.as_ref().unwrap().nodes;
        let fields = nodes.iter().filter(|(_, n)| {
            matches!(
                n.role(),
                egui::accesskit::Role::TextInput | egui::accesskit::Role::MultilineTextInput
            )
        });
        let field = fields
            .clone()
            .filter(|(_, field)| {
                field.labelled_by().iter().any(|label_id| {
                    nodes.iter().any(|(id, node)| {
                        id == label_id && node.label().or(node.value()) == Some(label)
                    })
                })
            })
            .find_map(|(_, field)| field.bounds())
            .or_else(|| {
                fields
                    .filter_map(|(_, field)| field.bounds())
                    .filter(|bounds| bounds.y0 as f32 >= caption.max.y - 1.)
                    .min_by(|a, b| a.y0.total_cmp(&b.y0))
            })
            .expect("a text field under the caption");
        out.drop_without_applying_deltas();
        let pos = egui::pos2(
            ((field.x0 + field.x1) * 0.5) as f32,
            ((field.y0 + field.y1) * 0.5) as f32,
        );
        for pressed in [true, false] {
            self.frame(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
        }
        assert!(self.ctx.text_edit_focused(), "{label} field focused");
        let key = |key, modifiers| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        self.frame(vec![key(egui::Key::A, egui::Modifiers::COMMAND)]);
        self.frame(vec![egui::Event::Key {
            key: egui::Key::A,
            physical_key: None,
            pressed: false,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        }]);
        let mut events = vec![egui::Event::Text(text.into())];
        if enter {
            events.push(key(egui::Key::Enter, egui::Modifiers::NONE));
        }
        self.frame(events);
        if enter {
            self.frame(vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: false,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }]);
        }
    }
    /// Click the control whose accessible label or painted text is `label`.
    pub(super) fn click_label(&mut self, label: &str) {
        let pos = self.label_position(label);
        self.click_at(pos);
    }
    pub(super) fn click_plan(&mut self, [x, y]: [f64; 2]) {
        let sketch = &self.app.current().sketch;
        let view = sketch.viewport_rect.unwrap();
        let [x, y, _] = sketch.camera.project([x as f32, y as f32, 0.], view);
        let pixel = egui::pos2(x, y);
        assert!(view.contains(pixel));
        self.click_at(pixel);
    }

    pub(super) fn pick_sketch_route<const N: usize>(
        &mut self,
        sketch: EntityId,
        curves: [EntityId; N],
        points: [[f64; 2]; N],
    ) {
        // The viewport can show a retained sketch before the current one is pickable.
        self.wait_for_plan_sketch(sketch);
        for (i, point) in points.into_iter().enumerate() {
            self.click_plan(point);
            let editor = &self.app.current().sketch;
            assert_eq!(
                editor.model_for_tests().route_sketch_selection(),
                Some((Some(sketch), &curves[..=i])),
                "route click at {point:?}: {}",
                editor.status_message()
            );
        }
    }

    pub(super) fn click_sketch_feature_edit(
        &mut self,
        feature: EntityId,
        sketch: EntityId,
        label: &str,
    ) {
        self.wait_for_plan_sketch(sketch);
        let project = self.app.current();
        assert!(
            project
                .sketch
                .feature_edit_ready(&project.session, &project.scene, feature)
        );
        self.click_label(label);
    }

    fn wait_for_plan_sketch(&mut self, sketch: EntityId) {
        // A camera change can schedule refinement on the next frame. Both
        // refinement and sketch solving move Edit when their status rows vanish.
        self.frame(vec![]);
        self.until("the current scene and pickable plan sketch", |app| {
            let project = app.current();
            let editor = &project.sketch;
            project
                .scene
                .is_current(project.session.document().id(), project.session.revision())
                && !project.scene.pending()
                && project.scene.quality_wakeup(0.).is_none()
                && !editor.sketch_evaluation_pending()
                && editor.solved_for_tests(sketch).is_some()
        });
    }
    /// Right-click the widget or text labelled `label`, e.g. to open a tree
    /// row's context menu.
    pub(super) fn right_click_label(&mut self, label: &str) {
        let pos = self.label_position(label);
        self.press_at(pos, egui::PointerButton::Secondary);
    }
    /// Where `label` shows once it stays in place: a widget that just
    /// appeared can still move on the next frame, so the position must
    /// repeat in two consecutive frames.
    pub(super) fn label_position(&mut self, label: &str) -> egui::Pos2 {
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut previous = self.label_position_once(label);
        loop {
            let pos = self.label_position_once(label);
            if pos == previous {
                return pos;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for {label} to stay in place"
            );
            previous = pos;
        }
    }
    fn label_position_once(&mut self, label: &str) -> egui::Pos2 {
        let out = self.render(vec![]);
        let pos = out
            .platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .find_map(|(_, n)| {
                (n.label() == Some(label))
                    .then(|| n.bounds())
                    .flatten()
                    .map(|b| egui::pos2(((b.x0 + b.x1) * 0.5) as f32, ((b.y0 + b.y1) * 0.5) as f32))
            })
            .or_else(|| {
                out.shapes.iter().find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == label => {
                        Some(t.pos + t.galley.size() * 0.5)
                    }
                    _ => None,
                })
            });
        out.drop_without_applying_deltas();
        pos.unwrap_or_else(|| panic!("Missing {label}"))
    }
    /// Click the `nth` (top to bottom) checkbox whose label starts with `prefix`.
    pub(super) fn click_nth_checkbox(&mut self, prefix: &str, nth: usize) {
        let out = self.render(vec![]);
        let mut boxes: Vec<_> = out
            .platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .filter(|(_, n)| {
                n.role() == egui::accesskit::Role::CheckBox
                    && n.label().is_some_and(|l| l.starts_with(prefix))
            })
            .filter_map(|(_, n)| n.bounds())
            .collect();
        out.drop_without_applying_deltas();
        boxes.sort_by(|a, b| a.y0.total_cmp(&b.y0));
        let b = boxes
            .get(nth)
            .unwrap_or_else(|| panic!("checkbox {nth} for {prefix} among {boxes:?}"));
        self.click_at(egui::pos2(
            ((b.x0 + b.x1) * 0.5) as f32,
            ((b.y0 + b.y1) * 0.5) as f32,
        ));
    }
    pub(super) fn click_at(&mut self, pos: egui::Pos2) {
        self.press_at(pos, egui::PointerButton::Primary);
    }
    fn press_at(&mut self, pos: egui::Pos2, button: egui::PointerButton) {
        for pressed in [true, false] {
            self.frame(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
        }
    }
    pub(super) fn revision(&self) -> u64 {
        self.app.current().session.revision()
    }
    pub(super) fn modeling(&self) -> bool {
        self.app.current().sketch.model_active()
    }
}

#[test]
fn submodel_tree_focus_and_show_whole_project_are_view_local() {
    use multicad_core::{
        document::{Entity, EntityData, Mutation},
        model,
    };

    let mut session = Session::new(Document::new("Ship").unwrap()).unwrap();
    let mut parts = Vec::new();
    for name in ["Bridge", "Stern"] {
        let request = model::PrimitiveRequest::new(
            name,
            model::PrimitiveParameters::Box {
                size: [45., 30., 12.].map(model::length),
                frame: Default::default(),
            },
        );
        let prepared = model::prepare_primitive(
            &session,
            session.revision(),
            Actor::local(Channel::Ui),
            &request,
        )
        .unwrap();
        session.commit(prepared.prepared).unwrap();
        parts.push(request.body);
    }
    let deck = Entity::new("Deck one", EntityData::Group {});
    let mut hierarchy = session.document().hierarchy().clone();
    hierarchy.members.insert(deck.id, vec![parts[0]]);
    let document = session
        .document()
        .edited(&[
            Mutation::Insert(deck.clone()),
            Mutation::SetHierarchy(hierarchy),
        ])
        .unwrap();
    let mut h = Harness::new(document.clone());
    h.click_label("Deck one");
    h.click_label("Focus submodel");
    h.until("focused deck", |app| {
        app.current()
            .scene
            .visible()
            .is_some_and(|s| s.matches_focus(Some(deck.id)))
    });
    let scoped = h.app.current().scene.visible().unwrap();
    assert!(scoped.displays_instance(parts[0]));
    assert!(!scoped.displays_instance(parts[1]));
    h.click_label("Bridge");
    h.click_label("Edit Box");
    h.until("editable preview on focused deck", |app| {
        assert!(
            app.current().sketch.model_error().is_none(),
            "{:?}",
            app.current().sketch.model_error()
        );
        app.enabled(Command::Apply)
    });
    h.click_label("Cancel");
    h.click_label("Show whole project");
    h.until("whole ship", |app| {
        app.current()
            .scene
            .visible()
            .is_some_and(|s| s.is_full_model())
    });
    assert_eq!(
        h.app.current().scene.visible().unwrap().instances().len(),
        2
    );
    assert_eq!(h.app.current().session.document(), &document);
    assert_eq!(h.app.current().session.revision(), 0);
}
