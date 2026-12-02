//! CAD-416: numeric fields in the real Model Inspector use the shared layout
//! (full-width input, label above, unit inside) and still commit edits.
use super::*;
use crate::modeling::{ModelingTool, native_fixture::NativeBackend};
use egui::accesskit::Role;
use multicad_core::{constraint_sketch::Dimension, model};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
struct Storage;
impl DocumentStorage for Storage {
    fn save(&mut self, _: &std::path::Path, _: &Document) -> Result<(), String> {
        Err("unused".into())
    }
    fn load(&mut self, _: &std::path::Path) -> Result<Document, String> {
        Err("unused".into())
    }
}
const SIZE: egui::Vec2 = egui::vec2(1360., 860.);
const NUMERIC: [&str; 6] = [
    "Width along U",
    "Depth along V",
    "Height along normal",
    "Origin X",
    "Origin Y",
    "Origin Z",
];

/// One Inspector text input: its label text, value and bounds.
struct Input {
    label: Option<String>,
    value: String,
    rect: egui::Rect,
    focused: bool,
    invalid: bool,
}
struct Painted {
    inputs: Vec<Input>,
    texts: Vec<(String, egui::Rect)>,
    visible_texts: Vec<(String, egui::Rect)>,
    text_clips: Vec<(String, egui::Rect)>,
}
impl Painted {
    fn input(&self, label: &str) -> &Input {
        self.inputs
            .iter()
            .find(|i| i.label.as_deref() == Some(label))
            .unwrap_or_else(|| panic!("Inspector input labelled {label}"))
    }
    fn text_in(&self, text: &str, within: egui::Rect) -> Option<egui::Rect> {
        self.texts
            .iter()
            .find(|(t, r)| t == text && within.expand(0.5).contains_rect(*r))
            .map(|(_, r)| *r)
    }
}

struct Harness {
    ctx: egui::Context,
    app: Application,
    time: f64,
    size: egui::Vec2,
}
impl Harness {
    fn box_tool() -> Self {
        Self::box_tool_at(SIZE)
    }
    fn box_tool_at(size: egui::Vec2) -> Self {
        let mut app =
            Application::with_document(Box::new(Storage), Document::new("Numeric fields").unwrap())
                .unwrap();
        app.set_model_backends(Arc::new(|| Box::new(NativeBackend::new())));
        app.mode = Mode::Model;
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        crate::theme::configure(&ctx);
        app.invoke(Command::Modeling(ModelingTool::Box), &[], Channel::Ui)
            .unwrap();
        let mut h = Self {
            ctx,
            app,
            time: 0.,
            size,
        };
        h.until("native preview", |h| {
            let p = h.app.current();
            p.sketch.model_can_apply(&p.session, &p.resources)
        });
        h
    }
    fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            self.frame(vec![]).drop_without_applying_deltas();
            if done(self) {
                return;
            }
            assert!(Instant::now() < deadline, "{what} did not arrive");
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    fn frame(&mut self, events: Vec<egui::Event>) -> egui::FullOutput {
        self.time += 1. / 60.;
        let app = &mut self.app;
        self.ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, self.size)),
                events,
                focused: true,
                time: Some(self.time),
                ..Default::default()
            },
            |ui| app.show(ui),
        )
    }
    fn paint(&mut self) -> Painted {
        let out = self.frame(vec![]);
        let update = out.platform_output.accesskit_update.as_ref().unwrap();
        let rect = |b: egui::accesskit::Rect| {
            egui::Rect::from_min_max(
                egui::pos2(b.x0 as f32, b.y0 as f32),
                egui::pos2(b.x1 as f32, b.y1 as f32),
            )
        };
        let text_of = |id: &egui::accesskit::NodeId| {
            update
                .nodes
                .iter()
                .find(|(n, _)| n == id)
                .and_then(|(_, node)| node.label().or(node.value()).map(str::to_owned))
        };
        let inputs = update
            .nodes
            .iter()
            .filter(|(_, node)| node.role() == Role::TextInput)
            .filter_map(|(id, node)| {
                Some(Input {
                    label: node.labelled_by().first().and_then(text_of),
                    value: node.value()?.to_owned(),
                    rect: rect(node.bounds()?),
                    focused: *id == update.focus,
                    invalid: node.invalid() == Some(egui::accesskit::Invalid::True),
                })
            })
            .collect();
        let mut texts = Vec::new();
        let mut visible_texts = Vec::new();
        let mut text_clips = Vec::new();
        for clipped in &out.shapes {
            if let egui::Shape::Text(text) = &clipped.shape {
                let entry = (
                    text.galley.text().to_owned(),
                    text.galley.rect.translate(text.pos.to_vec2()),
                );
                let ink = text.visual_bounding_rect();
                if clipped.clip_rect.expand(1.).contains_rect(ink) {
                    visible_texts.push((entry.0.clone(), ink));
                }
                text_clips.push((entry.0.clone(), clipped.clip_rect));
                texts.push(entry);
            }
        }
        out.drop_without_applying_deltas();
        Painted {
            inputs,
            texts,
            visible_texts,
            text_clips,
        }
    }
    fn press(&mut self, pos: egui::Pos2) {
        for pressed in [true, false] {
            self.frame(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                },
            ])
            .drop_without_applying_deltas();
        }
        self.frame(vec![]).drop_without_applying_deltas();
    }
    fn key(&mut self, key: egui::Key, modifiers: egui::Modifiers) {
        for pressed in [true, false] {
            self.frame(vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers,
            }])
            .drop_without_applying_deltas();
        }
    }
    fn replace(&mut self, label: &str, text: &str) {
        let pos = self.paint().input(label).rect.center();
        self.press(pos);
        assert!(self.ctx.text_edit_focused(), "{label} focused");
        self.replace_focused(text);
    }
    fn replace_focused(&mut self, text: &str) {
        self.key(egui::Key::A, egui::Modifiers::COMMAND);
        self.frame(vec![egui::Event::Text(text.into())])
            .drop_without_applying_deltas();
    }
}

#[test]
fn box_inspector_fields_are_full_width_with_label_above_and_unit_inside() {
    let mut h = Harness::box_tool();
    let painted = h.paint();
    // The body name spans the Inspector content width (available width).
    let name = painted
        .inputs
        .iter()
        .find(|i| i.value == "Box 1")
        .expect("body name input");
    let content = name.rect;
    for label in NUMERIC {
        let input = painted.input(label);
        assert!(
            (input.rect.left() - content.left()).abs() < 0.5
                && (input.rect.width() - content.width()).abs() < 0.5,
            "{label} input {:?} spans the content width {content:?}",
            input.rect
        );
        let above = painted
            .texts
            .iter()
            .filter(|(t, r)| t == label && r.bottom() <= input.rect.top() + 0.5)
            .map(|(_, r)| *r)
            .find(|r| input.rect.top() - r.bottom() < 12.)
            .unwrap_or_else(|| panic!("{label} label directly above its input"));
        assert!(above.left() >= content.left() - 0.5);
        // The editable value is a plain number; "mm" is painted inside the
        // input at its right edge and is not part of the value.
        assert!(
            input.value.parse::<f64>().is_ok(),
            "{label}: {}",
            input.value
        );
        assert!(!input.value.contains("mm"));
        let unit = painted
            .text_in("mm", input.rect)
            .unwrap_or_else(|| panic!("{label} shows mm inside its input"));
        assert!(
            input.rect.right() - unit.right() < 12.,
            "{label} unit right-aligned"
        );
    }
    // One column: every numeric field sits below the previous one.
    let tops: Vec<f32> = NUMERIC
        .iter()
        .map(|l| painted.input(l).rect.top())
        .collect();
    assert!(tops.windows(2).all(|w| w[0] < w[1]), "{tops:?}");
}

#[test]
fn box_inspector_expression_edit_commits_on_enter_and_escape_keeps_the_tool() {
    let mut h = Harness::box_tool();
    // Escape leaves a focused field without cancelling the tool.
    h.replace("Height along normal", "35");
    h.key(egui::Key::Escape, Default::default());
    h.frame(vec![]).drop_without_applying_deltas();
    assert!(!h.ctx.text_edit_focused());
    assert!(
        h.app.current().sketch.model_active(),
        "Escape kept the tool"
    );
    assert_eq!(h.paint().input("Height along normal").value, "35");
    // An expression typed into the field (no unit text) applies with Enter.
    h.replace("Width along U", "=40 + 2");
    assert_eq!(h.paint().input("Width along U").value, "=40 + 2");
    h.until("expression preview", |h| {
        let p = h.app.current();
        p.sketch.model_can_apply(&p.session, &p.resources)
    });
    h.key(egui::Key::Enter, Default::default());
    h.until("apply", |h| h.app.current().session.revision() > 0);
    let document = h.app.current().session.document();
    let definition = document
        .entities()
        .find_map(|e| model::read_primitive(document, e.id).ok())
        .expect("applied box");
    let model::PrimitiveParameters::Box { size, .. } = definition.parameters else {
        panic!("box parameters");
    };
    let Dimension::Expression { expression } = &size[0] else {
        panic!("width is the typed expression: {:?}", size[0]);
    };
    assert_eq!(expression.text.trim(), "=40 + 2");
    assert_eq!(
        size[2],
        Dimension::Literal {
            value: 35.,
            unit: "mm".into()
        }
    );
}

#[test]
fn box_dimension_error_follows_focus_without_hiding_corner_controls() {
    const GUIDANCE: &str = "Enter a number, a length such as 1 in";
    for size in [SIZE, egui::vec2(1024., 600.)] {
        let mut h = Harness::box_tool_at(size);
        h.paint();
        let viewport = h.app.current().sketch.viewport_rect.expect("viewport");
        let camera = &mut h.app.current_mut().sketch.camera;
        let [x, y, _] = camera.project([100., 60., 20.], viewport);
        camera.pan(viewport.right_bottom() - egui::vec2(4., 4.) - egui::pos2(x, y));
        assert!(h.paint().input("Width").focused);
        let [x, y, _] = h
            .app
            .current()
            .sketch
            .camera
            .project([100., 60., 20.], viewport);
        assert!(
            egui::pos2(x, y).distance(viewport.right_bottom()) < 8.,
            "projected anchor {x}, {y} near {viewport:?}"
        );
        h.replace_focused("abc");
        h.key(egui::Key::Enter, Default::default());

        let check_guidance = |painted: &Painted, in_viewport| {
            let errors: Vec<_> = painted
                .visible_texts
                .iter()
                .filter(|(text, _)| text.contains(GUIDANCE))
                .collect();
            assert_eq!(
                errors.len(),
                1,
                "visible errors at {size:?}: {errors:?}, viewport {viewport:?}, matching shapes: {:?}, clips {:?}, draft {}/{}",
                painted
                    .texts
                    .iter()
                    .filter(|(text, _)| text.contains("Enter") || text.contains("abc"))
                    .collect::<Vec<_>>(),
                painted
                    .text_clips
                    .iter()
                    .filter(|(text, _)| text.contains(GUIDANCE))
                    .collect::<Vec<_>>(),
                painted.input("Width").value,
                painted.input("Width along U").value
            );
            assert_eq!(viewport.contains_rect(errors[0].1), in_viewport);
            assert_eq!(painted.input("Width").value, "abc");
            assert_eq!(painted.input("Width along U").value, "abc");
            assert!(painted.input("Width").invalid);
            assert!(painted.input("Width along U").invalid);
        };
        let painted = h.paint();
        check_guidance(&painted, true);
        assert!(painted.input("Width").focused);
        for label in ["Width", "Depth", "Height"] {
            let input = painted.input(label);
            assert!(
                viewport.contains_rect(input.rect),
                "{label} is inside {viewport:?}"
            );
            assert!(painted.visible_texts.iter().any(|(text, rect)| text == "mm" && input.rect.expand(0.5).contains_rect(*rect)), "{label} has a visible unit suffix");
        }
        assert!(
            painted
                .visible_texts
                .iter()
                .any(|(text, rect)| text == "Done" && viewport.contains_rect(*rect))
        );
        assert!(h.app.current().sketch.model_error().is_none());
        let p = h.app.current();
        assert!(!p.sketch.model_can_apply(&p.session, &p.resources));
        assert_eq!(p.session.revision(), 0);

        h.key(egui::Key::Tab, Default::default());
        assert!(h.paint().input("Depth").focused);
        h.key(egui::Key::Tab, Default::default());
        assert!(h.paint().input("Height").focused);
        h.press(painted.input("Width along U").rect.center());
        let inspector = h.paint();
        assert!(inspector.input("Width along U").focused);
        check_guidance(&inspector, false);
        h.key(egui::Key::Enter, Default::default());
        assert!(h.app.current().sketch.model_error().is_none());
        h.replace("Width along U", "42");
        h.until("corrected native preview", |h| {
            let p = h.app.current();
            p.sketch.model_can_apply(&p.session, &p.resources)
        });
        let corrected = h.paint();
        assert_eq!(corrected.input("Width").value, "42");
        assert_eq!(corrected.input("Width along U").value, "42");
        assert!(
            corrected
                .texts
                .iter()
                .all(|(text, _)| !text.contains(GUIDANCE))
        );
        let done = corrected
            .visible_texts
            .iter()
            .find(|(text, rect)| text == "Done" && viewport.contains_rect(*rect))
            .unwrap()
            .1;
        h.press(done.center());
        let closed = h.paint();
        assert!(
            closed
                .inputs
                .iter()
                .all(|input| input.label.as_deref() != Some("Width"))
        );
        assert_eq!(closed.input("Width along U").value, "42");
        h.app.invoke(Command::Apply, &[], Channel::Ui).unwrap();
        assert_eq!(h.app.current().session.revision(), 1);
    }
}

#[test]
fn box_reports_a_checked_native_failure_once_even_after_manual_preview() {
    let mut h = Harness::box_tool();
    h.replace_focused("0.000001 mm");
    h.app.execute(Command::Preview, &[], Channel::Ui);
    h.until("native minimum feature size failure", |h| {
        h.app
            .current()
            .sketch
            .model_error()
            .is_some_and(|error| error.contains("minimum feature size"))
    });
    let painted = h.paint();
    assert_eq!(
        painted
            .texts
            .iter()
            .filter(|(text, _)| text.contains("minimum feature size"))
            .count(),
        1,
        "kernel error {:?}, shapes {:?}",
        h.app.current().sketch.model_error(),
        painted
            .texts
            .iter()
            .filter(|(text, _)| text.contains("preview") || text.contains("Length"))
            .collect::<Vec<_>>()
    );
    assert!(
        painted
            .texts
            .iter()
            .all(|(text, _)| !text.contains("Enter a length greater than zero"))
    );
    let p = h.app.current();
    assert!(!p.sketch.model_can_apply(&p.session, &p.resources));
    assert_eq!(p.session.revision(), 0);
}
