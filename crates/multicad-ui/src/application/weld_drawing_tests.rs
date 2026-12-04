use super::{super::drawing_flow_tests as native, *};
use crate::drawings::DrawingTool;
use multicad_core::{
    drawings::{
        self, AnnotationKind, DrawingView, Page, Scale, ViewKind, ViewSource, WeldSide,
        render::{Layer, PageRender, render_page},
    },
    references::ReferenceFrame,
};

fn project() -> (Document, EntityId, EntityId, [EntityId; 2]) {
    let mut session = Session::new(document()).unwrap();
    let stock = session
        .document()
        .entities()
        .find(|entity| entity.name == "SHS 40×40×2")
        .unwrap()
        .id;
    let members @ [a, b, c, d] = joint_members(
        &mut session,
        stock,
        [
            ("Left rail", [0., 0., 0.], [180., 0., 0.]),
            ("Left return", [180., 0., 0.], [180., 140., 0.]),
            ("Right rail", [420., 0., 0.], [600., 0., 0.]),
            ("Right return", [600., 0., 0.], [600., 140., 0.]),
        ],
    );
    let actor = || Actor::local(Channel::Ui);
    let connections =
        [("Left saved joint", [a, b]), ("Right saved joint", [c, d])].map(|(name, members)| {
            (
                name.into(),
                model::ConnectionDefinition {
                    members,
                    kind: ConnectionKind::Miter,
                    gap: None,
                    trim_to_stock: false,
                },
            )
        });
    let prepared =
        model::prepare_connections(&session, session.revision(), actor(), &connections).unwrap();
    session.commit(prepared).unwrap();
    let mut page = Page::new("W-01");
    page.info.title = "Framing weld details".into();
    let scale = Scale {
        numerator: 1,
        denominator: 4,
    };
    page.settings.scale = scale;
    let views = [("Frame plan", 67.), ("Reference plan", 124.)].map(|(name, y)| DrawingView {
        id: EntityId::new(),
        name: name.into(),
        source: ViewSource::Model {
            entities: members.to_vec(),
        },
        frame: ReferenceFrame {
            origin_mm: [310., 50., 0.],
            u: [1., 0., 0.],
            v: [0., 1., 0.],
        },
        kind: ViewKind::Projection,
        position_mm: [145., y],
        scale,
        hidden_lines: false,
        tangent_edges: false,
        paper_chord_tolerance_mm: 0.01,
        guide: None,
        equipment_categories: None,
    });
    let ids = views.each_ref().map(|view| view.id);
    page.views = views.into();
    let page_id = page.id;
    let (book, prepared) = drawings::prepare_create(
        &session,
        session.revision(),
        actor(),
        "Frame sheets",
        Some(page),
    )
    .unwrap();
    session.commit(prepared).unwrap();
    (session.document().clone(), book, page_id, ids)
}

fn add_weld(h: &mut Harness, joint: &str, side: &str) -> EntityId {
    h.click_label("Joint");
    h.click_label("Edit a saved joint");
    click_joint_menu_option(h, joint);
    h.click_label("Add weld");
    h.click_label(side);
    apply(h);
    settle_view(h);
    let document = h.app.current().session.document();
    model::welds(document)
        .find(|weld| {
            let source = model::read_weld(document, weld.id).unwrap();
            document.get(source.connection).unwrap().name == joint
        })
        .unwrap()
        .id
}

fn reorder_welds(h: &mut Harness, first: &str, second: &str) {
    h.click_label("Weld schedule");
    h.frame(vec![]);
    let output = h.render(vec![]);
    let nodes = &output
        .platform_output
        .accesskit_update
        .as_ref()
        .unwrap()
        .nodes;
    let [from, to] = [first, second].map(|mark| {
        let label = format!("Reorder {mark}");
        let bounds = nodes
            .iter()
            .find_map(|(_, node)| {
                (node.label() == Some(&label))
                    .then(|| node.bounds())
                    .flatten()
            })
            .unwrap_or_else(|| panic!("missing {label}"));
        egui::pos2(
            ((bounds.x0 + bounds.x1) * 0.5) as f32,
            ((bounds.y0 + bounds.y1) * 0.5) as f32,
        )
    });
    output.drop_without_applying_deltas();
    drag_member_handle(h, from, to - egui::vec2(0., 2.));
    let labels = h.texts();
    assert!(labels.contains(&format!("1. {first}")));
    assert!(labels.contains(&format!("2. {second}")));
    apply(h);
    settle_view(h);
}

fn edit_direction(h: &mut Harness, weld: EntityId) {
    let name = h
        .app
        .current()
        .session
        .document()
        .get(weld)
        .unwrap()
        .name
        .clone();
    h.click_label("Metal");
    h.click_label("Weld joint");
    h.click_label("New weld");
    click_joint_menu_option(h, &name);
    h.click_label("Both");
    apply(h);
    settle_view(h);
}

fn apply_weld_visibility(h: &mut Harness) {
    h.click_label("Weld symbols");
    let revision = h.revision();
    h.until("an applicable drawing view setting", |app| {
        let project = app.current();
        project
            .drawings
            .enabled(DrawingTool::Apply, &project.session)
    });
    h.click_label("Apply page");
    assert_eq!(h.revision(), revision + 1);
}

fn checked_weld_page(
    h: &Harness,
    book: EntityId,
    page: EntityId,
    views: [EntityId; 2],
    expected: &[(EntityId, WeldSide)],
) -> PageRender {
    let project = h.app.current();
    let document = project.session.document();
    let stored = drawings::read(document, book).unwrap().pages.remove(0);
    assert_eq!(stored.id, page);
    assert!(stored.annotations.is_empty(), "callouts stay model-defined");
    assert_eq!(
        stored.weld_symbol_views.contains(&views[0]),
        !expected.is_empty()
    );
    assert!(!stored.weld_symbol_views.contains(&views[1]));
    let evaluated = native::native_drawing_evaluation(document, h.revision()).unwrap();
    assert!(!evaluated.model_weld_symbols.contains_key(&views[1]));
    let actual: Vec<_> = evaluated
        .model_weld_symbols
        .get(&views[0])
        .into_iter()
        .flatten()
        .map(|symbol| {
            let AnnotationKind::Weld { side, .. } = symbol.kind else {
                panic!("expected a generated weld symbol")
            };
            (symbol.id, side)
        })
        .collect();
    assert_eq!(actual, expected);
    let rendered = render_page(document, h.revision(), book, page, &evaluated).unwrap();
    assert_eq!(
        rendered.texts.iter().any(|text| text.layer == Layer::Weld),
        !expected.is_empty()
    );
    for (index, (id, _)) in expected.iter().enumerate() {
        let mark = model::read_weld(document, *id).unwrap().mark;
        let label = format!("· {}. {mark}", index + 1);
        assert!(
            rendered
                .texts
                .iter()
                .any(|text| text.layer == Layer::Weld && text.text.ends_with(&label))
        );
    }
    rendered
}

fn check_weld_labels_on_sheet(h: &mut Harness, first: &str, second: &str, shown: bool) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let labels = [format!("· 1. {first}"), format!("· 2. {second}")];
    loop {
        let painted = h.texts();
        if labels
            .iter()
            .all(|label| painted.iter().any(|text| text.ends_with(label)) == shown)
        {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "weld labels {labels:?} shown={shown}: {painted:?}"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[test]
fn drawings_updates_3d_weld_direction_and_sequence_and_can_hide_the_callouts() {
    let (document, book, page, views) = project();
    let mut h = Harness::new(document);
    h.app.set_drawing_backends(std::sync::Arc::new(|| {
        Box::new(native::NativeDrawingFixture::default())
    }));
    h.ctx.all_styles_mut(|style| style.animation_time = 0.);
    settle_view(&mut h);
    h.click_label("Metal");
    let left = add_weld(&mut h, "Left saved joint", "Arrow side");
    let right = add_weld(&mut h, "Right saved joint", "Other side");
    reorder_welds(&mut h, "W2", "W1");
    assert_eq!(
        model::weld_schedule_order(h.app.current().session.document()).unwrap(),
        Some(vec![right, left])
    );

    h.click_label("Drawings");
    h.click_label("Frame plan");
    apply_weld_visibility(&mut h);
    let initial = checked_weld_page(
        &h,
        book,
        page,
        views,
        &[(right, WeldSide::Other), (left, WeldSide::Arrow)],
    );
    check_weld_labels_on_sheet(&mut h, "W2", "W1", true);

    h.click_label("Model");
    edit_direction(&mut h, right);
    reorder_welds(&mut h, "W1", "W2");
    h.click_label("Drawings");
    h.click_label("Frame plan");
    let updated = checked_weld_page(
        &h,
        book,
        page,
        views,
        &[(left, WeldSide::Arrow), (right, WeldSide::Both)],
    );
    check_weld_labels_on_sheet(&mut h, "W1", "W2", true);
    let pdf = |plan| drawings::pdf::render_pdf(&[plan], "Frame weld drawing");
    assert_ne!(pdf(initial), pdf(updated.clone()));

    apply_weld_visibility(&mut h);
    let hidden = checked_weld_page(&h, book, page, views, &[]);
    check_weld_labels_on_sheet(&mut h, "W1", "W2", false);
    assert!(
        hidden
            .polylines
            .iter()
            .all(|line| line.layer != Layer::Weld)
    );
    assert_ne!(pdf(hidden), pdf(updated.clone()));
    assert_eq!(
        model::weld_schedule_order(h.app.current().session.document()).unwrap(),
        Some(vec![left, right])
    );
    assert_eq!(
        model::read_weld(h.app.current().session.document(), right)
            .unwrap()
            .side,
        WeldSide::Both
    );

    apply_weld_visibility(&mut h);
    let restored = checked_weld_page(
        &h,
        book,
        page,
        views,
        &[(left, WeldSide::Arrow), (right, WeldSide::Both)],
    );
    check_weld_labels_on_sheet(&mut h, "W1", "W2", true);
    assert_eq!(pdf(restored), pdf(updated));
}
