//! Drawing, sheet and view navigation, and part filters in the view inspector.
use super::guided_tests::{box_factory, saved, screen, tagged_document, until};
use super::move_tests::{click_at, context, run};
use super::*;
use multicad_core::{
    drawings::ViewEvaluation,
    project_file::{self, ProjectFile},
};
use std::collections::BTreeSet;

struct Node {
    rect: egui::Rect,
    selected: bool,
    checked: Option<bool>,
    disabled: bool,
}
fn nodes(output: &egui::FullOutput, label: &str) -> Vec<Node> {
    output
        .platform_output
        .accesskit_update
        .as_ref()
        .unwrap()
        .nodes
        .iter()
        .filter(|(_, n)| n.label() == Some(label))
        .filter_map(|(_, n)| {
            let b = n.bounds()?;
            Some(Node {
                rect: egui::Rect::from_min_max(
                    egui::pos2(b.x0 as f32, b.y0 as f32),
                    egui::pos2(b.x1 as f32, b.y1 as f32),
                ),
                // egui reports both a selected row and a ticked box as toggled.
                selected: n.toggled() == Some(egui::accesskit::Toggled::True),
                checked: (n.role() == egui::accesskit::Role::CheckBox)
                    .then(|| n.toggled() == Some(egui::accesskit::Toggled::True)),
                disabled: n.is_disabled(),
            })
        })
        .collect()
}
fn inspector_checkbox(output: &egui::FullOutput, label: &str) -> Node {
    let mut boxes: Vec<_> = nodes(output, label)
        .into_iter()
        .filter(|node| node.checked.is_some())
        .collect();
    assert_eq!(
        boxes.len(),
        1,
        "one checkbox for the selected view: {label}"
    );
    let checkbox = boxes.remove(0);
    assert!(
        checkbox.rect.left() > 900.,
        "checkbox belongs to the inspector"
    );
    checkbox
}
fn click_row(ctx: &egui::Context, editor: &mut DrawingEditor, session: &mut Session, label: &str) {
    let output = run(ctx, editor, session, vec![]);
    let row = tree_row(&output, label);
    output.drop_without_applying_deltas();
    click_at(ctx, editor, session, row.rect.center());
}
fn open_parts_tab(ctx: &egui::Context, editor: &mut DrawingEditor, session: &mut Session) {
    let output = run(ctx, editor, session, vec![]);
    let tab = nodes(&output, "Parts shown")
        .into_iter()
        .find(|node| node.rect.left() > 900.)
        .expect("Parts shown tab in the drawing Inspector");
    assert!(nodes(&output, "Back to sheet").is_empty());
    output.drop_without_applying_deltas();
    click_at(ctx, editor, session, tab.rect.center());
}

/// The one tree row with this label in the left sidebar.
fn tree_row(output: &egui::FullOutput, label: &str) -> Node {
    let mut rows: Vec<_> = nodes(output, label)
        .into_iter()
        .filter(|n| n.rect.left() < 340.)
        .collect();
    assert_eq!(rows.len(), 1, "one tree row {label}");
    rows.remove(0)
}
/// Two tagged blocks, a drawing and the standard views of both.
fn fixture() -> (DrawingEditor, Session, Vec<EntityId>, egui::Context) {
    let (doc, parts, boxes) = tagged_document(&[
        ([200., 50., 80.], &["frame"]),
        ([40., 30., 20.], &["hardware"]),
    ]);
    let mut editor = DrawingEditor::default();
    editor.set_backend_factory(box_factory(boxes));
    let mut session = Session::new(doc).unwrap();
    editor
        .invoke(&mut session, DrawingTool::NewDocument, Channel::Ui)
        .unwrap();
    let ctx = context();
    editor
        .invoke(&mut session, DrawingTool::StandardViews, Channel::Ui)
        .unwrap();
    until(
        &ctx,
        &mut editor,
        &mut session,
        "the standard views",
        |e, _| !e.view_placement_active(),
    );
    settle(&ctx, &mut editor, &mut session);
    editor.clear_view_selection();
    (editor, session, parts, ctx)
}
fn settle(ctx: &egui::Context, editor: &mut DrawingEditor, session: &mut Session) {
    until(ctx, editor, session, "a current preview", |e, s| {
        e.preview_outcome(s).is_some()
    });
}
/// The parts drawn in a view of the current preview.
fn drawn(editor: &DrawingEditor, view: EntityId) -> BTreeSet<EntityId> {
    match editor.feed.result.as_ref().unwrap().views.get(&view) {
        Some(ViewEvaluation::Ready { vectors, .. }) => vectors.iter().map(|v| v.source).collect(),
        _ => BTreeSet::new(),
    }
}
fn view_id(editor: &DrawingEditor, name: &str) -> EntityId {
    editor
        .draft
        .as_ref()
        .unwrap()
        .views
        .iter()
        .find(|v| v.name == name)
        .unwrap()
        .id
}

#[test]
fn the_sidebar_is_a_tree_of_drawings_sheets_and_views() {
    let (mut editor, mut session, _, ctx) = fixture();
    let output = run(&ctx, &mut editor, &mut session, vec![]);
    let book = tree_row(&output, "Drawing 1");
    let sheet = tree_row(&output, "1 · Untitled sheet");
    let views: Vec<_> = ["Front view", "Top view", "Right view", "Iso view"]
        .map(|name| tree_row(&output, name))
        .into();
    // Measure the actual painted text, not just the clickable row bounds.
    let text_left = |name| {
        output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.pos.x < 340. && t.galley.text() == name => Some(t.pos.x),
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing tree text {name}"))
    };
    let left = text_left("Drawing 1");
    assert!((text_left("1 · Untitled sheet") - left - 12.).abs() < 1.);
    for label in ["Front view", "Top view", "Right view", "Iso view"] {
        assert!((text_left(label) - left - 24.).abs() < 1.);
    }
    for label in ["Block 1", "Block 2", "Export as PDF"] {
        assert!(nodes(&output, label).is_empty());
    }
    assert!(
        nodes(&output, "New drawing")
            .iter()
            .all(|node| node.rect.left() > 900.)
    );
    output.drop_without_applying_deltas();
    // Nested by indent and in order: drawing, sheet and its views.
    assert!(book.rect.left() < sheet.rect.left());
    assert!(sheet.rect.left() < views[0].rect.left());
    assert!(book.rect.top() < sheet.rect.top() && sheet.rect.top() < views[0].rect.top());
    for pair in views.windows(2) {
        assert!(pair[0].rect.top() < pair[1].rect.top());
    }
    // The drawing renders view rows with icons: an icon shape precedes each label.
    assert!(
        views
            .iter()
            .all(|v| v.rect.left() > sheet.rect.left() + 10.)
    );
}

#[test]
fn drawing_saved_pose_menu_changes_only_the_selected_view_after_preview_and_apply() {
    use super::{move_tests::settle, tests::view_editor};
    use multicad_core::model::*;
    let (mut editor, mut session, part) = view_editor(false);
    let actor = || Actor::local(Channel::Ui);
    let member = ComponentPlacementRequest::new(part, Default::default());
    session
        .commit(
            prepare_place_component(&session, session.revision(), actor(), &member)
                .unwrap()
                .prepared,
        )
        .unwrap();
    let joint = JointRequest::new(
        member.instance,
        JointParameters {
            kind: JointKind::Slider,
            ..Default::default()
        },
        vec![],
    );
    session
        .commit(
            prepare_joint(&session, session.revision(), actor(), &joint)
                .unwrap()
                .prepared,
        )
        .unwrap();
    let pose = NamedPoseRequest::new(
        "Service position",
        vec![JointPoseValue {
            joint: joint.driver,
            values: JointValues {
                translation: [0., 0., 30.].map(length),
                ..Default::default()
            },
        }],
    );
    session
        .commit(
            prepare_named_pose(&session, session.revision(), actor(), &pose)
                .unwrap()
                .prepared,
        )
        .unwrap();
    editor.sync(&session).unwrap();
    for x in [45., 175.] {
        editor.add_view(drawings::ViewKind::Projection).unwrap();
        let view = editor.draft.as_mut().unwrap().views.last_mut().unwrap();
        view.source = drawings::ViewSource::Model {
            entities: vec![member.instance],
        };
        view.position_mm = [x, 65.];
    }
    let ctx = context();
    ctx.all_styles_mut(|style| style.animation_time = 0.);
    settle(&ctx, &mut editor, &mut session);
    editor
        .invoke(&mut session, DrawingTool::Apply, Channel::Ui)
        .unwrap();
    let page = saved(&session, &editor);
    let id = page.views[1].id;
    editor.selected_view = Some(id);
    settle(&ctx, &mut editor, &mut session);
    let original = session.document().clone();
    let click = |editor: &mut DrawingEditor, session: &mut Session, label: &str| {
        let out = run(&ctx, editor, session, vec![]);
        let position = out
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == label => {
                    Some(t.visual_bounding_rect().center())
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("Missing menu text {label}"));
        out.drop_without_applying_deltas();
        click_at(&ctx, editor, session, position);
    };
    click(&mut editor, &mut session, "Current model position");
    run(&ctx, &mut editor, &mut session, vec![]).drop_without_applying_deltas();
    click(&mut editor, &mut session, "Service position");
    assert_eq!(
        editor.draft.as_ref().unwrap().view_poses,
        [(id, pose.pose)].into()
    );
    assert_eq!(session.document(), &original);
    assert!(!editor.enabled(DrawingTool::Apply, &session));
    assert!(editor.shown_evaluation(&session).is_none());
    settle(&ctx, &mut editor, &mut session);
    editor
        .invoke(&mut session, DrawingTool::Apply, Channel::Ui)
        .unwrap();
    assert_eq!(
        saved(&session, &editor).view_poses,
        [(id, pose.pose)].into()
    );
    editor.add_detail_view(&session).unwrap();
    let detail = editor.selected_view.unwrap();
    assert_eq!(
        editor.draft.as_ref().unwrap().view_poses[&detail],
        pose.pose
    );
    editor
        .invoke(&mut session, DrawingTool::Discard, Channel::Ui)
        .unwrap();
    session.undo(session.revision(), actor()).unwrap();
    assert_eq!(session.document(), &original);
}

#[test]
fn selecting_in_the_tree_selects_on_the_sheet_and_back() {
    let (mut editor, mut session, _, ctx) = fixture();
    let output = run(&ctx, &mut editor, &mut session, vec![]);
    let top = tree_row(&output, "Top view");
    output.drop_without_applying_deltas();
    click_at(&ctx, &mut editor, &mut session, top.rect.center());
    let top_id = view_id(&editor, "Top view");
    assert_eq!(editor.selected_view, Some(top_id));
    let output = run(&ctx, &mut editor, &mut session, vec![]);
    assert!(tree_row(&output, "Top view").selected);
    assert!(!tree_row(&output, "Front view").selected);
    // The inspector opened for that view.
    assert!(
        super::move_tests::texts(&output)
            .iter()
            .any(|t| t == "Parts shown")
    );
    output.drop_without_applying_deltas();
    // Clicking the front view on the sheet selects its tree row.
    let front = editor
        .draft
        .as_ref()
        .unwrap()
        .views
        .iter()
        .find(|v| v.name == "Front view")
        .unwrap()
        .clone();
    let corner = front.paper_point([-100., -40.]);
    let at = screen(&editor, corner);
    click_at(&ctx, &mut editor, &mut session, at);
    assert_eq!(editor.selected_view, Some(front.id));
    let output = run(&ctx, &mut editor, &mut session, vec![]);
    assert!(tree_row(&output, "Front view").selected);
    assert!(!tree_row(&output, "Top view").selected);
    output.drop_without_applying_deltas();
    click_row(&ctx, &mut editor, &mut session, "1 · Untitled sheet");
    assert!(editor.selected_view.is_none());
    let output = run(&ctx, &mut editor, &mut session, vec![]);
    assert!(tree_row(&output, "1 · Untitled sheet").selected);
    assert!(nodes(&output, "Block 1").is_empty());
    output.drop_without_applying_deltas();
}

#[test]
fn sidebar_labels_icons_and_hit_targets_stay_put_through_hover_and_keyboard_selection() {
    const LONG_VIEW: &str = "Top view of the welded support assembly";
    let rows = [
        "Drawing 1",
        "1 · Untitled sheet",
        "Front view",
        LONG_VIEW,
        "Right view",
    ];
    let snapshot = |output: &egui::FullOutput| {
        rows.map(|label| {
            let hit = nodes(output, label)
                .into_iter()
                .filter(|n| n.rect.left() < 340.)
                .min_by(|a, b| a.rect.top().total_cmp(&b.rect.top()))
                .unwrap()
                .rect;
            let text = output
                .shapes
                .iter()
                .find_map(|clipped| match &clipped.shape {
                    egui::Shape::Text(text)
                        if text.galley.text() == label && hit.contains(text.pos) =>
                    {
                        Some((text.pos, text.galley.size()))
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("no sidebar text for {label} at {hit:?}"));
            // The whole row is clickable, including its 20-point icon column.
            assert!(
                (text.0.x - hit.left() - 22.).abs() <= 1.,
                "{label} should start after its icon: {text:?} in {hit:?}"
            );
            let icon_area =
                egui::Rect::from_min_max(hit.min, egui::pos2(hit.left() + 20., hit.bottom()));
            let icons = output
                .shapes
                .iter()
                .filter_map(|clipped| {
                    let area = clipped.shape.visual_bounding_rect();
                    (area.is_positive() && icon_area.contains_rect(area)).then_some(area)
                })
                .collect::<Vec<_>>();
            assert!(!icons.is_empty(), "no icon next to {label}");
            (hit, text, icons)
        })
    };
    let key_events = |key| {
        [true, false].map(|pressed| egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        })
    };

    for (scale, width) in [(1., 224.), (2., 224.), (2., 190.)] {
        let (mut editor, mut session, _, ctx) = fixture();
        editor
            .draft
            .as_mut()
            .unwrap()
            .views
            .iter_mut()
            .find(|view| view.name == "Top view")
            .unwrap()
            .name = LONG_VIEW.into();
        super::tests::publish_editor(&mut editor, &session);
        editor
            .invoke(&mut session, DrawingTool::Apply, Channel::Ui)
            .unwrap();
        editor.selected_view = None;
        ctx.set_pixels_per_point(scale);
        ctx.data_mut(|data| {
            data.insert_persisted(
                egui::Id::new("drawing-sidebar"),
                egui::PanelState {
                    outer_rect: egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width, 850.),
                    ),
                },
            )
        });
        for _ in 0..3 {
            run(
                &ctx,
                &mut editor,
                &mut session,
                vec![egui::Event::PointerGone],
            )
            .drop_without_applying_deltas();
        }
        let output = run(&ctx, &mut editor, &mut session, vec![]);
        let original = snapshot(&output);
        let long = tree_row(&output, LONG_VIEW).rect.center();
        let front = tree_row(&output, "Front view").rect;
        let front = egui::pos2(front.right() - 3., front.center().y);
        output.drop_without_applying_deltas();
        assert_eq!(
            egui::PanelState::load(&ctx, egui::Id::new("drawing-sidebar"))
                .unwrap()
                .outer_rect
                .width(),
            width
        );

        for pointer in [long, front, long] {
            run(
                &ctx,
                &mut editor,
                &mut session,
                vec![egui::Event::PointerMoved(pointer)],
            )
            .drop_without_applying_deltas();
            let output = run(&ctx, &mut editor, &mut session, vec![]);
            let hovered = snapshot(&output);
            output.drop_without_applying_deltas();
            assert_eq!(
                hovered, original,
                "hover moved a row at {scale}× and width {width}"
            );
        }
        click_at(&ctx, &mut editor, &mut session, front);
        let output = run(
            &ctx,
            &mut editor,
            &mut session,
            vec![egui::Event::PointerGone],
        );
        let selected = snapshot(&output);
        let front_selected = tree_row(&output, "Front view").selected;
        output.drop_without_applying_deltas();
        assert_eq!(selected, original);
        assert!(front_selected);

        let mut focused = false;
        for _ in 0..14 {
            let output = run(
                &ctx,
                &mut editor,
                &mut session,
                key_events(egui::Key::Tab).to_vec(),
            );
            let access = output.platform_output.accesskit_update.as_ref().unwrap();
            focused = access
                .nodes
                .iter()
                .any(|(id, node)| *id == access.focus && node.label() == Some(LONG_VIEW));
            let geometry = snapshot(&output);
            output.drop_without_applying_deltas();
            assert_eq!(geometry, original, "keyboard focus moved a row");
            if focused {
                break;
            }
        }
        assert!(focused, "keyboard can reach the wrapped view row");
        let output = run(
            &ctx,
            &mut editor,
            &mut session,
            key_events(egui::Key::Enter).to_vec(),
        );
        output.drop_without_applying_deltas();
        let output = run(&ctx, &mut editor, &mut session, vec![]);
        let result = snapshot(&output);
        let new_selection = tree_row(&output, LONG_VIEW).selected;
        output.drop_without_applying_deltas();
        assert_eq!(result, original);
        assert!(new_selection);
    }
}

#[test]
fn a_view_shows_everything_by_default() {
    let (mut editor, mut session, parts, ctx) = fixture();
    let page = saved(&session, &editor);
    assert!(
        page.part_filters.is_empty(),
        "no filter is stored by default"
    );
    for view in &page.views {
        let listed: BTreeSet<_> = drawings::view_parts(session.document(), view)
            .into_iter()
            .collect();
        assert_eq!(listed, parts.iter().copied().collect());
        assert_eq!(drawn(&editor, view.id), parts.iter().copied().collect());
    }
    click_row(&ctx, &mut editor, &mut session, "Front view");
    open_parts_tab(&ctx, &mut editor, &mut session);
    let output = run(&ctx, &mut editor, &mut session, vec![]);
    assert_eq!(inspector_checkbox(&output, "Block 1").checked, Some(true));
    assert_eq!(inspector_checkbox(&output, "Block 2").checked, Some(true));
    output.drop_without_applying_deltas();
}

#[test]
fn tag_include_and_exclude_filter_what_a_view_draws_as_undoable_edits() {
    let (mut editor, mut session, parts, ctx) = fixture();
    let front = view_id(&editor, "Front view");
    let top = view_id(&editor, "Top view");
    // The front view's Parts shown tab offers each model tag twice.
    click_row(&ctx, &mut editor, &mut session, "Front view");
    open_parts_tab(&ctx, &mut editor, &mut session);
    let output = run(&ctx, &mut editor, &mut session, vec![]);
    let mut frame_chips = nodes(&output, "frame");
    assert_eq!(frame_chips.len(), 2, "include and exclude chips");
    frame_chips.sort_by(|a, b| a.rect.top().total_cmp(&b.rect.top()));
    output.drop_without_applying_deltas();
    // Include "frame": one click, one undoable edit, hardware is not drawn.
    let revision = session.revision();
    click_at(
        &ctx,
        &mut editor,
        &mut session,
        frame_chips[0].rect.center(),
    );
    assert_eq!(session.revision(), revision + 1);
    let filter = saved(&session, &editor)
        .part_filter(front)
        .cloned()
        .unwrap();
    assert_eq!(filter.include_tags, BTreeSet::from(["frame".to_owned()]));
    settle(&ctx, &mut editor, &mut session);
    assert_eq!(drawn(&editor, front), BTreeSet::from([parts[0]]));
    assert_eq!(
        drawn(&editor, top),
        parts.iter().copied().collect(),
        "only this view"
    );
    let output = run(&ctx, &mut editor, &mut session, vec![]);
    assert_eq!(inspector_checkbox(&output, "Block 2").checked, Some(false));
    output.drop_without_applying_deltas();
    session
        .undo(session.revision(), Actor::local(Channel::Ui))
        .unwrap();
    settle(&ctx, &mut editor, &mut session);
    assert!(saved(&session, &editor).part_filters.is_empty());
    assert_eq!(drawn(&editor, front), parts.iter().copied().collect());
    // Exclude "hardware" through the shared command.
    editor
        .set_view_tag_filter(
            &mut session,
            front,
            BTreeSet::new(),
            BTreeSet::from(["hardware".to_owned()]),
        )
        .unwrap();
    settle(&ctx, &mut editor, &mut session);
    assert_eq!(drawn(&editor, front), BTreeSet::from([parts[0]]));
    // Persisted through save and reopen.
    let project = ProjectFile::new(session.document().clone()).unwrap();
    assert!(
        project
            .capabilities()
            .contains(drawings::PART_FILTER_CAPABILITY)
    );
    let mut bytes = vec![];
    project_file::write(&project, &mut bytes, Default::default()).unwrap();
    let reopened = project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap();
    let page = drawings::read(&reopened.project.document, editor.book.unwrap())
        .unwrap()
        .pages
        .remove(0);
    assert_eq!(
        page.part_filter(front).unwrap().exclude_tags,
        BTreeSet::from(["hardware".to_owned()])
    );
    // Editing a part's canonical tags in Model changes what the view shows.
    let prepared = multicad_core::materials::prepare_tags(
        &session,
        session.revision(),
        Actor::local(Channel::Ui),
        &[parts[0]],
        &multicad_core::materials::TagEdit::Add(BTreeSet::from(["hardware".to_owned()])),
    )
    .unwrap();
    session.commit(prepared).unwrap();
    settle(&ctx, &mut editor, &mut session);
    assert!(matches!(
        editor.feed.result.as_ref().unwrap().views.get(&front),
        Some(ViewEvaluation::Unresolved { .. })
    ));
}

#[test]
fn toggling_a_nested_part_in_its_tab_changes_only_the_selected_view_as_one_undo_step() {
    use multicad_core::hierarchy::{self, Action, ContainerKind};
    let (mut editor, mut session, parts, ctx) = fixture();
    let mut prepare = |action| {
        let changes = hierarchy::prepare(
            &session,
            session.revision(),
            Actor::local(Channel::Ui),
            action,
        )
        .unwrap();
        let created = changes.created;
        session.commit(changes.prepared).unwrap();
        created
    };
    let group = prepare(Action::Create {
        kind: ContainerKind::Group,
        name: "Workbench".into(),
        parent: None,
    })
    .unwrap();
    let sub_group = prepare(Action::Create {
        kind: ContainerKind::Group,
        name: "Fixtures".into(),
        parent: Some(group),
    })
    .unwrap();
    prepare(Action::Move {
        entries: vec![parts[1]],
        parent: Some(sub_group),
        before: None,
    });

    let front = view_id(&editor, "Front view");
    click_row(&ctx, &mut editor, &mut session, "Front view");
    let output = run(&ctx, &mut editor, &mut session, vec![]);
    assert!(nodes(&output, "Block 2").is_empty());
    output.drop_without_applying_deltas();
    open_parts_tab(&ctx, &mut editor, &mut session);
    let output = run(&ctx, &mut editor, &mut session, vec![]);
    let toggle = inspector_checkbox(&output, "Block 2");
    let label_x = |label| {
        output
            .shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text) if text.galley.text() == label => Some(text.pos.x),
                _ => None,
            })
            .unwrap()
    };
    assert!(label_x("Workbench") < label_x("Fixtures"));
    assert!(label_x("Fixtures") < label_x("Block 2"));
    output.drop_without_applying_deltas();
    let revision = session.revision();
    let before = session.document().clone();
    click_at(&ctx, &mut editor, &mut session, toggle.rect.center());
    assert_eq!(session.revision(), revision + 1, "one undoable edit");
    let filter = saved(&session, &editor)
        .part_filter(front)
        .cloned()
        .unwrap();
    assert_eq!(filter.hidden, BTreeSet::from([parts[1]]));
    settle(&ctx, &mut editor, &mut session);
    assert_eq!(
        drawn(&editor, front),
        BTreeSet::from([parts[0]]),
        "hidden part not drawn"
    );
    assert_eq!(editor.selected_view, Some(front));
    click_row(&ctx, &mut editor, &mut session, "Top view");
    let output = run(&ctx, &mut editor, &mut session, vec![]);
    assert_eq!(inspector_checkbox(&output, "Block 2").checked, Some(true));
    output.drop_without_applying_deltas();
    click_row(&ctx, &mut editor, &mut session, "Front view");
    let output = run(&ctx, &mut editor, &mut session, vec![]);
    let toggle = inspector_checkbox(&output, "Block 2");
    assert_eq!(toggle.checked, Some(false));
    output.drop_without_applying_deltas();
    // Ticking it again shows it again and stores nothing.
    click_at(&ctx, &mut editor, &mut session, toggle.rect.center());
    assert!(saved(&session, &editor).part_filters.is_empty());
    // Undo twice restores the original page.
    for _ in 0..2 {
        session
            .undo(session.revision(), Actor::local(Channel::Ui))
            .unwrap();
    }
    assert_eq!(session.document(), &before);
    // A part hidden by its tag can be ticked on against the filter.
    editor
        .set_view_tag_filter(
            &mut session,
            front,
            BTreeSet::new(),
            BTreeSet::from(["hardware".to_owned()]),
        )
        .unwrap();
    editor
        .set_part_shown(&mut session, front, parts[1], true)
        .unwrap();
    settle(&ctx, &mut editor, &mut session);
    assert_eq!(drawn(&editor, front), parts.iter().copied().collect());
}

#[test]
fn section_checkboxes_follow_the_sidebar_selection_and_protect_pending_page_edits() {
    let (mut editor, mut session, parts, ctx) = fixture();
    let front = view_id(&editor, "Front view");
    let page = editor.draft.as_mut().unwrap();
    let mut section = page
        .views
        .iter()
        .find(|view| view.id == front)
        .unwrap()
        .clone();
    section.id = EntityId::new();
    section.name = "Section A-A".into();
    section.kind = drawings::ViewKind::Section {
        offset_mm: 10.,
        range: Default::default(),
        window: Default::default(),
    };
    let section_id = section.id;
    page.views.push(section);
    settle(&ctx, &mut editor, &mut session);
    editor
        .invoke(&mut session, DrawingTool::Apply, Channel::Ui)
        .unwrap();
    click_row(&ctx, &mut editor, &mut session, "Section A-A");
    assert_eq!(editor.selected_view, Some(section_id));
    open_parts_tab(&ctx, &mut editor, &mut session);

    editor.draft.as_mut().unwrap().info.title = "Pending title".into();
    let revision = session.revision();
    let output = run(&ctx, &mut editor, &mut session, vec![]);
    let toggle = inspector_checkbox(&output, "Block 2");
    assert!(toggle.disabled);
    output.drop_without_applying_deltas();
    click_at(&ctx, &mut editor, &mut session, toggle.rect.center());
    assert_eq!(session.revision(), revision);
    assert_eq!(editor.draft.as_ref().unwrap().info.title, "Pending title");
    assert!(
        editor
            .draft
            .as_ref()
            .unwrap()
            .part_filter(section_id)
            .is_none()
    );

    editor
        .invoke(&mut session, DrawingTool::Discard, Channel::Ui)
        .unwrap();
    click_row(&ctx, &mut editor, &mut session, "Section A-A");
    let output = run(&ctx, &mut editor, &mut session, vec![]);
    let toggle = inspector_checkbox(&output, "Block 2");
    assert!(!toggle.disabled);
    output.drop_without_applying_deltas();
    click_at(&ctx, &mut editor, &mut session, toggle.rect.center());
    assert_eq!(session.revision(), revision + 1);
    let page = saved(&session, &editor);
    assert_eq!(
        page.part_filter(section_id).unwrap().hidden,
        BTreeSet::from([parts[1]])
    );
    assert!(page.part_filter(front).is_none());
}
