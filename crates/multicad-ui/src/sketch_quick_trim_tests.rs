//! Quick trim through the real canvas (CAD-456): hover preview, click to
//! remove a span or a whole uncrossed curve, eraser strokes, and Undo.
use super::*;
use crate::sketch_operations::OperationTool;
use multicad_core::constraint_sketch::CurveKind;
use std::time::{Duration, Instant};

struct Host {
    ctx: egui::Context,
    editor: SketchEditor,
    session: Session,
    sketch: EntityId,
}
/// Line endpoints of the current canonical source, sorted.
type Lines = Vec<[[i64; 2]; 2]>;

impl Host {
    /// A horizontal line from x 0 to 40 crossed by verticals at x 10 and 30,
    /// and a separate line at y 20 that nothing crosses, in the Select tool.
    fn select() -> Self {
        let (sketch, edits) = Source::create(Datum::Xy, "Quick trim").unwrap();
        let document = Document::new("Quick trim").unwrap().edited(&edits).unwrap();
        let mut source = Source::read(&document, sketch).unwrap().0;
        for [a, b] in [
            [[0., 0.], [40., 0.]],
            [[10., -10.], [10., 10.]],
            [[30., -10.], [30., 10.]],
            [[0., 20.], [20., 20.]],
        ] {
            let a = source.add_point(a);
            let b = source.add_point(b);
            source.add_line(a, b);
        }
        let document = document
            .edited(&source.replace(&document, sketch).unwrap())
            .unwrap();
        let session = Session::new(document).unwrap();
        let mut editor = SketchEditor::default();
        editor
            .open_at(session.document(), sketch, session.revision())
            .unwrap();
        editor.camera.scale = 10.;
        editor.camera.target = [20., 5., 0.];
        let mut host = Self {
            ctx: egui::Context::default(),
            editor,
            session,
            sketch,
        };
        host.settle();
        host.frame(vec![]);
        host
    }
    /// The same sketch with Trim open.
    fn new() -> Self {
        let mut host = Self::select();
        host.editor.begin_operation(OperationTool::Trim).unwrap();
        host.frame(vec![]);
        host
    }
    fn settle(&mut self) {
        self.editor
            .sketch_evaluation
            .sync(self.session.document(), self.session.revision(), None);
        let deadline = Instant::now() + Duration::from_secs(10);
        while self.editor.sketch_evaluation.pending() {
            self.editor.sketch_evaluation.poll();
            assert!(Instant::now() < deadline, "Sketch worker timed out");
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(self.editor.sketch_evaluation.current(self.sketch).is_some());
    }
    fn frame(&mut self, events: Vec<egui::Event>) -> egui::CursorIcon {
        self.settle();
        let (editor, session) = (&mut self.editor, &mut self.session);
        let output = self.ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1200., 800.))),
                focused: true,
                events,
                ..Default::default()
            },
            |ui| editor.canvas(ui, session, true, None, false),
        );
        let cursor = output.platform_output.cursor_icon;
        output.drop_without_applying_deltas();
        cursor
    }
    fn screen(&self, p: [f64; 2]) -> Pos2 {
        let s = self.editor.camera.project(
            Datum::Xy.frame().point(p).map(|v| v as f32),
            self.editor.viewport_rect.unwrap(),
        );
        Pos2::new(s[0], s[1])
    }
    fn button(pos: Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }
    fn click(&mut self, p: [f64; 2]) {
        let pos = self.screen(p);
        self.frame(vec![egui::Event::PointerMoved(pos)]);
        self.frame(vec![Self::button(pos, true)]);
        self.frame(vec![Self::button(pos, false)]);
        self.frame(vec![]);
    }
    /// Press at `path[0]`, move through every point, release at the end.
    fn drag(&mut self, path: &[[f64; 2]]) {
        let first = self.screen(path[0]);
        self.frame(vec![egui::Event::PointerMoved(first)]);
        self.frame(vec![Self::button(first, true)]);
        for p in &path[1..] {
            let pos = self.screen(*p);
            // Small moves, so every frame sees the latest solution.
            self.frame(vec![egui::Event::PointerMoved(pos)]);
        }
        let last = self.screen(*path.last().unwrap());
        self.frame(vec![Self::button(last, false)]);
        for _ in 0..4 {
            self.frame(vec![]);
        }
    }
    fn lines(&self) -> Lines {
        let source = Source::read_for_evaluation(
            self.session.document(),
            self.sketch,
            self.session.revision(),
            None,
        )
        .unwrap()
        .0;
        let at = |id: EntityId| {
            let p = source
                .sketch
                .points
                .iter()
                .find(|p| p.id == id)
                .unwrap()
                .position_mm;
            [p[0].round() as i64, p[1].round() as i64]
        };
        let mut lines: Lines = source
            .sketch
            .curves
            .iter()
            .filter_map(|c| match c.kind {
                CurveKind::Line { start: a, end: b } => {
                    let mut l = [at(a), at(b)];
                    l.sort();
                    Some(l)
                }
                _ => None,
            })
            .collect();
        lines.sort();
        lines
    }
}
fn original() -> Lines {
    let mut lines = vec![
        [[0, 0], [40, 0]],
        [[10, -10], [10, 10]],
        [[30, -10], [30, 10]],
        [[0, 20], [20, 20]],
    ];
    lines.sort();
    lines
}

#[test]
fn trim_is_active_with_an_arrow_pointer_and_previews_the_span_in_red() {
    let mut h = Host::new();
    assert!(h.editor.quick_trim_active(&h.session));
    let pos = h.screen([20., 0.]);
    h.frame(vec![egui::Event::PointerMoved(pos)]);
    let cursor = h.frame(vec![]);
    assert_eq!(cursor, egui::CursorIcon::Default);
    let Some((_, _, _, Some(quick_trim::Removal::Span(points)))) = &h.editor.quick_trim.hover
    else {
        panic!("no span preview: {:?}", h.editor.quick_trim.hover);
    };
    let xs: Vec<i64> = points.iter().map(|p| p[0].round() as i64).collect();
    assert_eq!((xs.iter().min(), xs.iter().max()), (Some(&10), Some(&30)));
    assert_eq!(h.lines(), original(), "hovering changes nothing");
}

#[test]
fn a_click_removes_the_span_between_crossings_and_undo_restores_it() {
    let mut h = Host::new();
    let before = h.session.revision();
    h.click([20., 0.]);
    assert_eq!(h.session.revision(), before + 1, "{}", h.editor.message);
    let mut expected = vec![
        [[0, 0], [10, 0]],
        [[30, 0], [40, 0]],
        [[10, -10], [10, 10]],
        [[30, -10], [30, 10]],
        [[0, 20], [20, 20]],
    ];
    expected.sort();
    assert_eq!(h.lines(), expected);
    assert!(h.editor.message.starts_with("Trimmed the line"));
    // Trim stays open for the next pick.
    assert!(h.editor.quick_trim_active(&h.session));
    let revision = h.session.revision();
    h.session.undo(revision, Actor::local(Channel::Ui)).unwrap();
    assert_eq!(h.lines(), original());
}

#[test]
fn a_click_on_an_uncrossed_line_removes_it_whole() {
    let mut h = Host::new();
    let before = h.session.revision();
    h.click([10., 20.]);
    assert_eq!(h.session.revision(), before + 1, "{}", h.editor.message);
    let mut expected = original();
    expected.retain(|l| *l != [[0, 20], [20, 20]]);
    assert_eq!(h.lines(), expected);
    assert!(h.editor.message.starts_with("Removed the line"));
    let revision = h.session.revision();
    h.session.undo(revision, Actor::local(Channel::Ui)).unwrap();
    assert_eq!(h.lines(), original());
}

#[test]
fn dragging_across_lines_erases_each_span_it_touches_as_its_own_undo_step() {
    let mut h = Host::new();
    let before = h.session.revision();
    let path: Vec<[f64; 2]> = (0..=40).map(|x| [x as f64, 5.]).collect();
    h.drag(&path);
    assert_eq!(h.session.revision(), before + 2, "{}", h.editor.message);
    let mut expected = vec![
        [[0, 0], [40, 0]],
        [[10, -10], [10, 0]],
        [[30, -10], [30, 0]],
        [[0, 20], [20, 20]],
    ];
    expected.sort();
    assert_eq!(h.lines(), expected);
    for _ in 0..2 {
        let revision = h.session.revision();
        h.session.undo(revision, Actor::local(Channel::Ui)).unwrap();
    }
    assert_eq!(h.lines(), original());
}

#[test]
fn sketches_with_splines_keep_the_explicit_trim_form() {
    let mut h = Host::new();
    let mut source = Source::read(h.session.document(), h.sketch).unwrap().0;
    let poles = [[0., 30.], [5., 40.], [15., 40.], [20., 30.]]
        .into_iter()
        .map(|p| source.add_point(p))
        .collect();
    source
        .sketch
        .curves
        .push(multicad_core::constraint_sketch::Curve {
            id: EntityId::new(),
            construction: false,
            kind: CurveKind::BSpline {
                poles,
                basis: multicad_core::constraint_sketch::SplineBasis::open_uniform(3, 4).unwrap(),
            },
        });
    let edits = source.replace(h.session.document(), h.sketch).unwrap();
    commit(&mut h.session, "Add spline", edits, Channel::Ui).unwrap();
    h.frame(vec![]);
    assert!(!h.editor.quick_trim_active(&h.session));
}

/// Curve ids of the selection whose lines match `lines`, for assertions.
fn selected_lines(h: &Host) -> Lines {
    let source =
        Source::read_for_evaluation(h.session.document(), h.sketch, h.session.revision(), None)
            .unwrap()
            .0;
    let at = |id: EntityId| {
        let p = source
            .sketch
            .points
            .iter()
            .find(|p| p.id == id)
            .unwrap()
            .position_mm;
        [p[0].round() as i64, p[1].round() as i64]
    };
    let mut lines: Lines = source
        .sketch
        .curves
        .iter()
        .filter(|c| h.editor.constraints.selection().contains(&c.id))
        .filter_map(|c| match c.kind {
            CurveKind::Line { start, end } => {
                let mut l = [at(start), at(end)];
                l.sort();
                Some(l)
            }
            _ => None,
        })
        .collect();
    lines.sort();
    lines
}

impl Host {
    fn drag_with(&mut self, from: [f64; 2], to: [f64; 2], modifiers: egui::Modifiers) {
        let (a, b) = (self.screen(from), self.screen(to));
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers,
        };
        self.frame(vec![egui::Event::PointerMoved(a)]);
        self.frame(vec![button(a, true)]);
        for k in 1..=8 {
            self.frame(vec![egui::Event::PointerMoved(a.lerp(b, k as f32 / 8.))]);
        }
        self.frame(vec![button(b, false)]);
        self.frame(vec![]);
    }
}

#[test]
fn dragging_right_selects_curves_inside_the_box_and_changes_nothing() {
    let mut h = Host::select();
    let revision = h.session.revision();
    // Covers both verticals completely; the long horizontal pokes out.
    h.drag_with([5., -12.], [35., 12.], egui::Modifiers::NONE);
    assert_eq!(
        selected_lines(&h),
        vec![[[10, -10], [10, 10]], [[30, -10], [30, 10]]],
        "{}",
        h.editor.message
    );
    assert!(h.editor.message.contains("window selection"));
    assert_eq!(h.session.revision(), revision);
    assert_eq!(h.lines(), original());
}

#[test]
fn dragging_left_selects_every_curve_the_box_touches() {
    let mut h = Host::select();
    h.drag_with([35., 12.], [5., -12.], egui::Modifiers::NONE);
    assert_eq!(
        selected_lines(&h),
        vec![
            [[0, 0], [40, 0]],
            [[10, -10], [10, 10]],
            [[30, -10], [30, 10]]
        ],
        "{}",
        h.editor.message
    );
    assert!(h.editor.message.contains("crossing selection"));
}

#[test]
fn shift_box_adds_to_the_selection_and_a_plain_box_replaces_it() {
    let mut h = Host::select();
    h.drag_with([5., -12.], [15., 12.], egui::Modifiers::NONE);
    assert_eq!(selected_lines(&h), vec![[[10, -10], [10, 10]]]);
    h.drag_with([-2., 18.], [22., 22.], egui::Modifiers::SHIFT);
    assert_eq!(
        selected_lines(&h),
        vec![[[0, 20], [20, 20]], [[10, -10], [10, 10]]]
    );
    h.drag_with([25., -12.], [35., 12.], egui::Modifiers::NONE);
    assert_eq!(selected_lines(&h), vec![[[30, -10], [30, 10]]]);
}
