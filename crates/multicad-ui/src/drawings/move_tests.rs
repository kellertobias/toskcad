//! CAD-437: placed views move by dragging them on the sheet, and Apply page
//! is a live control only while page edits are pending. Driven through the
//! real editor frame with headless pointer input.
use super::tests::{publish_editor, view_editor};
use super::*;
use multicad_core::project_file::{self, ProjectFile};

pub(super) fn run(
    ctx: &egui::Context,
    editor: &mut DrawingEditor,
    session: &mut Session,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1200., 850.),
            )),
            focused: true,
            events,
            ..Default::default()
        },
        |ui| editor.show(ui, session),
    )
}
pub(super) fn texts(output: &egui::FullOutput) -> Vec<String> {
    output
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Text(t) => Some(t.galley.text().to_owned()),
            _ => None,
        })
        .collect()
}
pub(super) fn frame(
    ctx: &egui::Context,
    editor: &mut DrawingEditor,
    session: &mut Session,
    events: Vec<egui::Event>,
) -> Vec<String> {
    let output = run(ctx, editor, session, events);
    let shown = texts(&output);
    output.drop_without_applying_deltas();
    shown
}
/// Accessible controls with this label, as (enabled, center).
pub(super) fn controls(output: &egui::FullOutput, label: &str) -> Vec<(bool, egui::Pos2)> {
    output
        .platform_output
        .accesskit_update
        .as_ref()
        .expect("accesskit enabled")
        .nodes
        .iter()
        .filter(|(_, n)| n.label() == Some(label))
        .filter_map(|(_, n)| {
            let b = n.bounds()?;
            Some((
                !n.is_disabled(),
                egui::pos2(((b.x0 + b.x1) / 2.) as f32, ((b.y0 + b.y1) / 2.) as f32),
            ))
        })
        .collect()
}
pub(super) fn context() -> egui::Context {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    crate::theme::configure(&ctx);
    ctx
}
pub(super) fn press(pressed: bool, at: egui::Pos2) -> egui::Event {
    egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    }
}
pub(super) fn click_at(
    ctx: &egui::Context,
    editor: &mut DrawingEditor,
    session: &mut Session,
    at: egui::Pos2,
) {
    for pressed in [true, false] {
        frame(
            ctx,
            editor,
            session,
            vec![egui::Event::PointerMoved(at), press(pressed, at)],
        );
    }
}
/// Run frames until the page preview is current or the budget is spent.
pub(super) fn settle(ctx: &egui::Context, editor: &mut DrawingEditor, session: &mut Session) {
    for _ in 0..40 {
        frame(ctx, editor, session, vec![]);
        if editor.preview_outcome(session).is_some() {
            break;
        }
        publish_editor(editor, session);
    }
    frame(ctx, editor, session, vec![]);
}
/// Press at `from`, move in small steps by `by` screen points, release.
pub(super) fn drag(
    ctx: &egui::Context,
    editor: &mut DrawingEditor,
    session: &mut Session,
    from: egui::Pos2,
    by: egui::Vec2,
) {
    frame(
        ctx,
        editor,
        session,
        vec![egui::Event::PointerMoved(from), press(true, from)],
    );
    for step in 1..=8 {
        let at = from + by * (step as f32 / 8.);
        frame(ctx, editor, session, vec![egui::Event::PointerMoved(at)]);
    }
    frame(ctx, editor, session, vec![press(false, from + by)]);
}
fn screen(editor: &DrawingEditor, mm: [f64; 2]) -> egui::Pos2 {
    let (paper, scale) = editor.last_paper.expect("paper drawn");
    paper.min + egui::vec2(mm[0] as f32, mm[1] as f32) * scale
}
fn saved(session: &Session, editor: &DrawingEditor) -> drawings::Page {
    drawings::read(session.document(), editor.book.unwrap())
        .unwrap()
        .pages
        .into_iter()
        .find(|p| Some(p.id) == editor.selected)
        .unwrap()
}
fn position(page: &drawings::Page, id: EntityId) -> [f64; 2] {
    page.views.iter().find(|v| v.id == id).unwrap().position_mm
}
/// A saved projection at `position` drawing the test line (0,0)–(600,400)
/// model mm at 1:10, so it covers 60 × 40 paper mm up and right of it.
fn placed(
    editor: &mut DrawingEditor,
    session: &mut Session,
    source: EntityId,
    position: [f64; 2],
) -> EntityId {
    editor.add_view(drawings::ViewKind::Projection).unwrap();
    let view = editor.draft.as_mut().unwrap().views.last_mut().unwrap();
    view.source = drawings::ViewSource::Model {
        entities: vec![source],
    };
    view.position_mm = position;
    view.scale = drawings::Scale {
        numerator: 1,
        denominator: 10,
    };
    let id = view.id;
    publish_editor(editor, session);
    editor
        .invoke(session, DrawingTool::Apply, Channel::Ui)
        .unwrap();
    id
}

#[test]
fn dragging_a_placed_view_moves_it_as_one_undo_step_that_survives_save_and_reopen() {
    let (mut editor, mut session, source) = view_editor(false);
    let id = placed(&mut editor, &mut session, source, [80., 120.]);
    let ctx = context();
    settle(&ctx, &mut editor, &mut session);
    let before = session.document().clone();
    let revision = session.revision();
    // Grab the drawn line and move 32 × 20 paper mm, clear of snap guides.
    let (_, scale) = editor.last_paper.unwrap();
    let grab = screen(&editor, [110., 100.]);
    drag(
        &ctx,
        &mut editor,
        &mut session,
        grab,
        egui::vec2(32., 20.) * scale,
    );
    settle(&ctx, &mut editor, &mut session);
    let moved = position(&saved(&session, &editor), id);
    assert!(
        (moved[0] - 112.).abs() < 0.6 && (moved[1] - 140.).abs() < 0.6,
        "Dragging the view must move its saved anchor, got {moved:?}"
    );
    assert_eq!(session.revision(), revision + 1, "One canonical edit");
    assert!(!editor.dirty(), "The move is applied, not left as a draft");
    // The new position survives save and reopen.
    let project = ProjectFile::new(session.document().clone()).unwrap();
    let mut bytes = vec![];
    project_file::write(&project, &mut bytes, Default::default()).unwrap();
    let reopened = project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap();
    let book = drawings::read(&reopened.project.document, editor.book.unwrap()).unwrap();
    assert_eq!(position(&book.pages[0], id), moved);
    // One Undo restores the original placement.
    session
        .undo(session.revision(), Actor::local(Channel::Ui))
        .unwrap();
    assert_eq!(session.document(), &before);
    settle(&ctx, &mut editor, &mut session);
    assert_eq!(position(editor.draft.as_ref().unwrap(), id), [80., 120.]);
    // A plain click still selects the view without moving it.
    let at = screen(&editor, [110., 100.]);
    click_at(&ctx, &mut editor, &mut session, at);
    assert_eq!(editor.selected_view, Some(id));
    assert_eq!(session.document(), &before);
}

#[test]
fn projected_views_stay_aligned_with_their_base_while_dragging() {
    let (mut editor, mut session, source) = view_editor(false);
    let front = placed(&mut editor, &mut session, source, [40., 170.]);
    let top = placed(&mut editor, &mut session, source, [40., 90.]);
    // Top shares the front's right axis: it is projected from the front.
    let page = editor.draft.as_mut().unwrap();
    page.views[0].frame.v = [0., 0., 1.];
    page.projections.push(drawings::ProjectedView {
        view: top,
        base: front,
    });
    publish_editor(&mut editor, &session);
    editor
        .invoke(&mut session, DrawingTool::Apply, Channel::Ui)
        .unwrap();
    let ctx = context();
    settle(&ctx, &mut editor, &mut session);
    let (_, scale) = editor.last_paper.unwrap();
    // Dragging the projected view sideways keeps it in the front's column.
    let grab = screen(&editor, [70., 70.]);
    drag(
        &ctx,
        &mut editor,
        &mut session,
        grab,
        egui::vec2(50., 10.) * scale,
    );
    settle(&ctx, &mut editor, &mut session);
    let page = saved(&session, &editor);
    let t = position(&page, top);
    assert!((t[0] - 40.).abs() < 1e-9, "Top left its column: {t:?}");
    assert!(
        (t[1] - 100.).abs() < 0.6,
        "Top slides along its free axis: {t:?}"
    );
    // Dragging the base carries the projected view along.
    let grab = screen(&editor, [70., 150.]);
    drag(
        &ctx,
        &mut editor,
        &mut session,
        grab,
        egui::vec2(30., -5.) * scale,
    );
    settle(&ctx, &mut editor, &mut session);
    let page = saved(&session, &editor);
    let (f, t) = (position(&page, front), position(&page, top));
    assert!(
        (f[0] - 70.).abs() < 0.6 && (f[1] - 165.).abs() < 0.6,
        "{f:?}"
    );
    assert_eq!(t[0], f[0], "Projection keeps the base column");
    assert!((t[1] - 95.).abs() < 0.6, "{t:?}");
}

#[test]
fn middle_drag_pans_the_sheet_without_moving_views_or_recording_undo() {
    let (mut editor, mut session, source) = view_editor(false);
    let front = placed(&mut editor, &mut session, source, [80., 160.]);
    let top = placed(&mut editor, &mut session, source, [80., 80.]);
    let page = editor.draft.as_mut().unwrap();
    page.views[0].frame.v = [0., 0., 1.];
    page.projections.push(drawings::ProjectedView {
        view: top,
        base: front,
    });
    publish_editor(&mut editor, &session);
    editor
        .invoke(&mut session, DrawingTool::Apply, Channel::Ui)
        .unwrap();

    // Reopen the authored sheet with a clean Undo history.
    let before = session.document().clone();
    let mut session = Session::new(before.clone()).unwrap();
    let ctx = context();
    settle(&ctx, &mut editor, &mut session);
    assert_eq!(editor.preview_outcome(&session), Some(Ok(2)));
    let original_page = saved(&session, &editor);
    let revision = session.revision();
    let middle = |pressed, pos| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Middle,
        pressed,
        modifiers: Default::default(),
    };

    for (gesture, from, by) in [
        ("blank paper", [30., 105.], egui::vec2(12., -8.)),
        ("on the front geometry", [110., 140.], egui::vec2(-8., 10.)),
        // The pointer starts outside the front view bounds and travels
        // across the front geometry's original screen position.
        (
            "across the front view edge",
            [74., 140.],
            egui::vec2(52., 0.),
        ),
    ] {
        let (paper, scale) = editor.last_paper.unwrap();
        let from = screen(&editor, from);
        let by = by * scale;
        frame(
            &ctx,
            &mut editor,
            &mut session,
            vec![egui::Event::PointerMoved(from), middle(true, from)],
        );
        for fraction in [0.5, 1.] {
            let delta = by * fraction;
            let output = run(
                &ctx,
                &mut editor,
                &mut session,
                vec![egui::Event::PointerMoved(from + delta)],
            );
            let (current, current_scale) = editor.last_paper.unwrap();
            assert!(
                (current.min - paper.min - delta).length() < 0.1,
                "{gesture}"
            );
            assert_eq!(current_scale, scale, "{gesture}");
            let [a, b] = [[80., 160.], [140., 120.]].map(|at| screen(&editor, at));
            let front_is_painted_in_place = output.shapes.iter().any(|entry| {
                let egui::Shape::Path(path) = &entry.shape else {
                    return false;
                };
                path.points
                    .as_slice()
                    .windows(2)
                    .any(|line| line[0].distance(a) < 0.1 && line[1].distance(b) < 0.1)
            });
            output.drop_without_applying_deltas();
            assert!(
                front_is_painted_in_place,
                "The front view drifted during {gesture}"
            );
            assert!(
                editor.view_drag.is_none(),
                "{gesture} started moving a view"
            );
        }
        frame(
            &ctx,
            &mut editor,
            &mut session,
            vec![middle(false, from + by)],
        );
        assert_eq!(saved(&session, &editor), original_page, "{gesture}");
        assert_eq!(session.document(), &before, "{gesture}");
        assert_eq!(session.revision(), revision, "{gesture}");
        assert!(!session.can_undo() && !session.can_redo(), "{gesture}");
    }

    let grab = screen(&editor, [110., 140.]);
    let (_, scale) = editor.last_paper.unwrap();
    drag(
        &ctx,
        &mut editor,
        &mut session,
        grab,
        egui::vec2(24., -8.) * scale,
    );
    settle(&ctx, &mut editor, &mut session);
    let moved = saved(&session, &editor);
    let (f, t) = (position(&moved, front), position(&moved, top));
    assert!(
        (f[0] - 104.).abs() < 0.6 && (f[1] - 152.).abs() < 0.6,
        "{f:?}"
    );
    assert_eq!(t[0], f[0], "Projection keeps the front view column");
    assert!((t[1] - 72.).abs() < 0.6, "{t:?}");
    assert_eq!(moved.projections, original_page.projections);
    assert_eq!(session.revision(), revision + 1);
    session
        .undo(session.revision(), Actor::local(Channel::Ui))
        .unwrap();
    assert_eq!(session.document(), &before);
    assert!(!session.can_undo(), "Only the left drag was undoable");
}

fn alignment_guides(output: &egui::FullOutput) -> Vec<[egui::Pos2; 2]> {
    output
        .shapes
        .iter()
        .filter_map(|entry| match entry.shape {
            egui::Shape::LineSegment { points, stroke }
                if stroke.color == super::views::SNAP_GUIDE_COLOR =>
            {
                Some(points)
            }
            _ => None,
        })
        .collect()
}

fn drag_to_guides(
    ctx: &egui::Context,
    editor: &mut DrawingEditor,
    session: &mut Session,
    from_mm: [f64; 2],
    delta_mm: [f64; 2],
    guides_mm: [Option<f64>; 2],
) {
    let from = screen(editor, from_mm);
    let to = screen(editor, std::array::from_fn(|i| from_mm[i] + delta_mm[i]));
    frame(
        ctx,
        editor,
        session,
        vec![egui::Event::PointerMoved(from), press(true, from)],
    );
    for step in 1..=4 {
        let at = from.lerp(to, step as f32 / 4.);
        frame(ctx, editor, session, vec![egui::Event::PointerMoved(at)]);
    }
    let output = run(ctx, editor, session, vec![]);
    let guides = alignment_guides(&output);
    output.drop_without_applying_deltas();
    assert_eq!(
        guides.len(),
        guides_mm.iter().flatten().count(),
        "{guides:?}"
    );
    if let Some(x) = guides_mm[0] {
        let x = screen(editor, [x, 0.]).x;
        assert!(
            guides
                .iter()
                .any(|line| line.iter().all(|p| (p.x - x).abs() < 0.1))
        );
    }
    if let Some(y) = guides_mm[1] {
        let y = screen(editor, [0., y]).y;
        assert!(
            guides
                .iter()
                .any(|line| line.iter().all(|p| (p.y - y).abs() < 0.1))
        );
    }
    let output = run(ctx, editor, session, vec![press(false, to)]);
    let released = alignment_guides(&output);
    output.drop_without_applying_deltas();
    assert!(
        released.is_empty(),
        "Guides outlasted the drag: {released:?}"
    );
}

#[test]
fn drawing_view_snaps_its_right_edge_and_bottom_to_fractional_view_anchors() {
    let (mut editor, mut session, source) = view_editor(false);
    let moving = placed(&mut editor, &mut session, source, [40., 145.]);
    let reference = placed(&mut editor, &mut session, source, [160.037, 105.021]);
    editor.draft.as_mut().unwrap().views[1].scale = drawings::Scale {
        numerator: 1,
        denominator: 9,
    };
    publish_editor(&mut editor, &session);
    editor
        .invoke(&mut session, DrawingTool::Apply, Channel::Ui)
        .unwrap();
    let original = session.document().clone();
    let mut session = Session::new(original.clone()).unwrap();
    let ctx = context();
    settle(&ctx, &mut editor, &mut session);
    assert_eq!(editor.preview_outcome(&session), Some(Ok(2)));

    // At 1:10 the moving right edge is anchor +60 and its bottom is its
    // anchor. The reference center is 200 model mm above its own anchor.
    let left = 160.037;
    let center = 105.021 - 200. / 9.;
    let expected = [left - 60., center];
    let revision = session.revision();
    drag_to_guides(
        &ctx,
        &mut editor,
        &mut session,
        [70., 125.],
        [expected[0] - 40. + 1.2, expected[1] - 145. - 0.8],
        [Some(left), Some(center)],
    );
    let page = saved(&session, &editor);
    let at = position(&page, moving);
    assert!(
        (at[0] - expected[0]).abs() < 1e-8 && (at[1] - expected[1]).abs() < 1e-8,
        "{at:?}"
    );
    assert_eq!(position(&page, reference), [160.037, 105.021]);
    assert_eq!(session.revision(), revision + 1);

    let project = ProjectFile::new(session.document().clone()).unwrap();
    let mut bytes = vec![];
    project_file::write(&project, &mut bytes, Default::default()).unwrap();
    let reopened = project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap();
    let book = drawings::read(&reopened.project.document, editor.book.unwrap()).unwrap();
    assert_eq!(position(&book.pages[0], moving), at);
    session
        .undo(session.revision(), Actor::local(Channel::Ui))
        .unwrap();
    assert_eq!(session.document(), &original);
    assert!(!session.can_undo(), "The snap is a single undoable move");
}

#[test]
fn drawing_view_snaps_to_the_printable_left_margin_and_sheet_centerline() {
    let (mut editor, mut session, source) = view_editor(false);
    let id = placed(&mut editor, &mut session, source, [75., 155.]);
    let ctx = context();
    settle(&ctx, &mut editor, &mut session);
    let page = saved(&session, &editor);
    let left = page.settings.margin_mm;
    let center = page.settings.dimensions()[1] * 0.5;
    drag_to_guides(
        &ctx,
        &mut editor,
        &mut session,
        [105., 135.],
        [left - 75. + 1.4, center + 20. - 155. - 1.3],
        [Some(left), Some(center)],
    );
    let at = position(&saved(&session, &editor), id);
    assert!(
        (at[0] - left).abs() < 1e-8 && (at[1] - center - 20.).abs() < 1e-8,
        "{at:?}"
    );
}

#[test]
fn projected_drawing_view_snaps_only_along_its_free_axis() {
    let (mut editor, mut session, source) = view_editor(false);
    let front = placed(&mut editor, &mut session, source, [40., 165.]);
    let top = placed(&mut editor, &mut session, source, [40., 105.]);
    placed(&mut editor, &mut session, source, [101.25, 151.117]);
    let page = editor.draft.as_mut().unwrap();
    page.views[0].frame.v = [0., 0., 1.];
    page.views[2].scale = drawings::Scale {
        numerator: 1,
        denominator: 9,
    };
    page.projections.push(drawings::ProjectedView {
        view: top,
        base: front,
    });
    publish_editor(&mut editor, &session);
    editor
        .invoke(&mut session, DrawingTool::Apply, Channel::Ui)
        .unwrap();
    let ctx = context();
    settle(&ctx, &mut editor, &mut session);
    let center = 151.117 - 200. / 9.;
    // The top's right edge is within snap tolerance of the reference's
    // left edge. Only the free Y axis may show a guide or change position.
    drag_to_guides(
        &ctx,
        &mut editor,
        &mut session,
        [70., 85.],
        [1.0, center - 105. + 0.6],
        [None, Some(center)],
    );
    let page = saved(&session, &editor);
    let at = position(&page, top);
    assert_eq!(at[0], 40.);
    assert!((at[1] - center).abs() < 1e-8, "{at:?}");
    assert_eq!(position(&page, front), [40., 165.]);
    assert_eq!(
        page.projections,
        vec![drawings::ProjectedView {
            view: top,
            base: front
        }]
    );
}

#[test]
fn apply_page_is_shown_only_for_pending_edits_and_confirms_what_it_applied() {
    let (mut editor, mut session, _) = view_editor(false);
    let ctx = context();
    settle(&ctx, &mut editor, &mut session);
    // Nothing pending: no Apply page control at all, live or dead.
    let output = run(&ctx, &mut editor, &mut session, vec![]);
    assert!(
        controls(&output, "Apply page").is_empty(),
        "Apply page must not be offered without pending page settings"
    );
    output.drop_without_applying_deltas();
    // A pending paper change shows a live Apply page and says what is pending.
    editor.draft.as_mut().unwrap().settings.paper = drawings::PaperSize::A3;
    let output = run(&ctx, &mut editor, &mut session, vec![]);
    let apply = controls(&output, "Apply page");
    assert_eq!(apply.len(), 1, "One Apply page control");
    assert!(apply[0].0, "Apply page is enabled for a valid pending edit");
    assert!(
        texts(&output)
            .iter()
            .any(|t| t.contains("Unapplied page edits"))
    );
    output.drop_without_applying_deltas();
    let revision = session.revision();
    click_at(&ctx, &mut editor, &mut session, apply[0].1);
    let shown = frame(&ctx, &mut editor, &mut session, vec![]);
    assert_eq!(session.revision(), revision + 1);
    assert_eq!(
        saved(&session, &editor).settings.paper,
        drawings::PaperSize::A3
    );
    assert!(
        shown.iter().any(|t| t.contains("Page applied")),
        "Apply page gives visible feedback: {shown:?}"
    );
    let output = run(&ctx, &mut editor, &mut session, vec![]);
    assert!(controls(&output, "Apply page").is_empty());
    output.drop_without_applying_deltas();
}
