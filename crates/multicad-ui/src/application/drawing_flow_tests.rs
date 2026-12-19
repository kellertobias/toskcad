//! CAD-436: the first correct front view takes New drawing, Add model view and one
//! click on the sheet, through the full application and its ribbon.
use super::ui_harness::Harness;
use super::*;
use crate::drawings::guided_tests::{box_factory, boxed_document};

#[test]
fn first_front_view_takes_new_drawing_add_view_and_one_sheet_click() {
    // A 120 × 40 × 60 mm block: its front view is 120 wide and 60 high.
    let (document, parts, boxes) = boxed_document(&[[120., 40., 60.]]);
    let mut h = Harness::new(document);
    h.app.set_drawing_backends(box_factory(boxes));
    h.app
        .invoke(Command::Mode(Mode::Drawings), &[], Channel::Ui)
        .unwrap();
    h.frame(vec![]);
    let start = h.revision();
    // 1. New drawing, the one action on the empty sheet area.
    h.click_label("New drawing");
    assert_eq!(h.revision(), start + 1);
    // 2. Add model view in the ribbon.
    h.click_label("Add model view");
    h.until("the fitted front view", |app| {
        app.current()
            .drawings
            .next_step_hint()
            .is_some_and(|hint| hint.starts_with("Click the sheet to place the front view"))
    });
    assert_eq!(h.revision(), start + 1, "Nothing applied before the click");
    // 3. One click on the sheet.
    let at = h.app.current().drawings.sheet_point([110., 85.]).unwrap();
    h.click_at(at);
    h.until("the applied front view", |app| {
        !app.current().drawings.view_placement_active()
    });
    assert_eq!(
        h.revision(),
        start + 2,
        "One edit for the page, one for the view"
    );
    let document = h.app.current().session.document();
    let book = multicad_core::drawings::books(document).next().unwrap();
    let page = &multicad_core::drawings::read(document, book).unwrap().pages[0];
    assert_eq!(page.views.len(), 1);
    let view = &page.views[0];
    assert_eq!((view.frame.u, view.frame.v), ([1., 0., 0.], [0., 0., 1.]));
    assert_eq!(
        view.source,
        multicad_core::drawings::ViewSource::Model { entities: parts }
    );
    // Centered on the block: x 60, z 30 are the front view's center.
    assert_eq!(view.frame.origin_mm, [60., 0., 30.]);
    // The largest standard scale that fits A4 beside the title block.
    assert_eq!(multicad_core::drawings::scale_text(view.scale), "2:1");
    // Placed where clicked, nudged so the 240 × 120 mm view stays printable.
    let layout = multicad_core::drawings::layout_page(page, 1, 1).unwrap();
    let [x0, y0, x1, y1] = layout.printable_mm;
    let [x, y] = view.position_mm;
    assert!(x - 120. >= x0 - 1e-6 && x + 120. <= x1 + 1e-6, "{x}");
    assert!(y - 60. >= y0 - 1e-6 && y + 60. <= y1 + 1e-6, "{y}");
    assert!(
        (y - 85.).abs() < 0.5,
        "Kept the clicked height where it fits"
    );
    assert!(!h.app.current().drawings.dirty());
}

#[derive(Default)]
pub(super) struct NativeDrawingFixture {
    reply: Option<crate::drawings::DrawingReply>,
}

pub(super) fn native_drawing_evaluation(
    document: &Document,
    revision: u64,
) -> Result<multicad_core::drawings::DrawingEvaluation, multicad_model::ModelError> {
    multicad_model::Compiler {
        omit_display: true,
        ..Default::default()
    }
    .compile(document, revision)?
    .drawings(document, revision, &Default::default())
}

impl crate::drawings::DrawingBackend for NativeDrawingFixture {
    fn request(
        &mut self,
        document: &Document,
        stamp: multicad_core::drawings::DrawingStamp,
    ) -> Result<(), String> {
        stamp.check(document, stamp.revision)?;
        let result = native_drawing_evaluation(document, stamp.revision)
            .map(std::sync::Arc::new)
            .map_err(|error| error.to_string());
        self.reply = Some(crate::drawings::DrawingReply { stamp, result });
        Ok(())
    }

    fn request_page(
        &mut self,
        document: &Document,
        stamp: multicad_core::drawings::DrawingStamp,
        page: EntityId,
    ) -> Result<(), String> {
        stamp.check(document, stamp.revision)?;
        let result = multicad_model::Compiler {
            omit_display: true,
            ..Default::default()
        }
        .compile(document, stamp.revision)
        .and_then(|model| {
            model.drawing_page_preview(document, stamp.revision, &Default::default(), page)
        })
        .map(std::sync::Arc::new)
        .map_err(|error| error.to_string());
        self.reply = Some(crate::drawings::DrawingReply { stamp, result });
        Ok(())
    }

    fn poll(&mut self) -> Option<crate::drawings::DrawingReply> {
        self.reply.take()
    }
}

fn native_drawing_sheet() -> (Harness, EntityId) {
    use multicad_core::model::{
        PrimitiveFrame, PrimitiveParameters, PrimitiveRequest, length, prepare_primitive,
    };
    let mut session = Session::new(Document::new("Drawing toolbar review").unwrap()).unwrap();
    let block = PrimitiveRequest::new(
        "Reference block",
        PrimitiveParameters::Box {
            size: [60., 40., 30.].map(length),
            frame: PrimitiveFrame::default(),
        },
    );
    let prepared = prepare_primitive(&session, 0, Actor::local(Channel::Ui), &block).unwrap();
    session.commit(prepared.prepared).unwrap();
    let mut h = Harness::with_size(session.document().clone(), egui::vec2(1360., 860.));
    h.app.set_drawing_backends(std::sync::Arc::new(|| {
        Box::new(NativeDrawingFixture::default())
    }));
    h.ctx.all_styles_mut(|style| style.animation_time = 0.);
    h.click_label("Drawings");
    h.click_label("New drawing");
    assert_eq!(h.revision(), 1);
    (h, block.body)
}

fn toolbar_caption(h: &mut Harness, caption: &str) -> egui::Rect {
    let output = h.render(vec![]);
    let text = output
        .shapes
        .iter()
        .find_map(|clipped| match &clipped.shape {
            egui::Shape::Text(text) if text.galley.text() == caption => {
                let rect = text.visual_bounding_rect();
                (rect.top() < 154. && clipped.clip_rect.expand(1.).contains_rect(rect))
                    .then_some(rect)
            }
            _ => None,
        });
    output.drop_without_applying_deltas();
    text.unwrap_or_else(|| panic!("{caption} should be visible in the main ribbon"))
}

fn wait_and_apply_page(h: &mut Harness) {
    use crate::drawings::DrawingTool;
    let revision = h.revision();
    h.until(
        "an applicable drawing edit with current native views",
        |app| {
            let project = app.current();
            project
                .drawings
                .enabled(DrawingTool::Apply, &project.session)
        },
    );
    h.click_label("Apply page");
    assert_eq!(h.revision(), revision + 1);
}

fn saved_drawing(h: &Harness) -> multicad_core::drawings::Page {
    use multicad_core::drawings;
    let project = h.app.current();
    let page = project.drawings.selected_page().unwrap();
    drawings::read(project.session.document(), page.book)
        .unwrap()
        .pages
        .into_iter()
        .find(|candidate| candidate.id == page.page)
        .unwrap()
}

fn click_current_drawing_sidebar_sheet(h: &mut Harness) {
    let page = saved_drawing(h);
    let title = if page.info.title.trim().is_empty() {
        "Untitled sheet"
    } else {
        &page.info.title
    };
    let pending = if h.app.current().drawings.dirty() {
        " •"
    } else {
        ""
    };
    h.click_label(&format!("{} · {title}{pending}", page.number));
}

fn click_paper(h: &mut Harness, point: [f64; 2]) {
    h.click_at(h.app.current().drawings.sheet_point(point).unwrap());
    h.frame(vec![]);
}

fn scaled_dimension_view(
    h: &mut Harness,
    up: [f64; 3],
    entities: Vec<EntityId>,
) -> multicad_core::drawings::DrawingView {
    use multicad_core::drawings;

    h.click_label("Add model view");
    h.until("the native projection", |app| {
        app.current()
            .drawings
            .next_step_hint()
            .is_some_and(|hint| hint.starts_with("Click the sheet to place the front view"))
    });
    click_paper(h, [115., 110.]);
    h.until("the committed front view", |app| {
        !app.current().drawings.view_placement_active()
    });
    let sheet = h.app.current().drawings.selected_page().unwrap();
    let mut page = saved_drawing(h);
    let front = &mut page.views[0];
    front.scale = drawings::Scale {
        numerator: 1,
        denominator: 2,
    };
    front.frame.origin_mm = [0.; 3];
    front.frame.v = up;
    front.position_mm = [115., 110.];
    front.source = drawings::ViewSource::Model { entities };
    let view = front.clone();
    let session = &mut h.app.current_mut().session;
    let tx = drawings::prepare(
        session,
        session.revision(),
        Actor::local(Channel::Ui),
        sheet.book,
        drawings::PageAction::Replace(page),
    )
    .unwrap();
    session.commit(tx).unwrap();
    h.frame(vec![]);
    wait_for_dimension_view(h);
    view
}

fn wait_for_dimension_view(h: &mut Harness) {
    h.until("current native drawing", |app| {
        let project = app.current();
        project.drawings.preview_outcome(&project.session) == Some(Ok(1))
    });
}

fn evaluated_model_dimension(h: &Harness, expected: f64) -> multicad_core::drawings::Annotation {
    use multicad_core::drawings;
    let page = saved_drawing(h);
    let annotation = page.annotations.last().expect("committed annotation");
    let session = &h.app.current().session;
    let evaluated = native_drawing_evaluation(session.document(), session.revision()).unwrap();
    let drawings::AnnotationEvaluation::Ready { graphic } = &evaluated.annotations[&annotation.id]
    else {
        panic!("the committed model dimension should resolve: {annotation:?}")
    };
    assert!((graphic.value - expected).abs() < 1e-8, "{graphic:?}");
    annotation.clone()
}

#[test]
fn sheet_dimension_uses_paper_geometry_without_a_model_view() {
    use multicad_core::{drawings, project_file};

    let mut h = Harness::new(Document::new("Paper dimension review").unwrap());
    h.click_label("Drawings");
    h.click_label("New drawing");
    sheet_widget(&mut h, "Model length", false);
    h.type_into_field("Model length", "4");
    wait_and_apply_page(&mut h);
    assert_eq!(saved_drawing(&h).settings.scale.denominator, 4);
    let click = |h: &mut Harness, point| {
        h.click_at(h.app.current().drawings.sheet_point(point).unwrap());
        h.frame(vec![]);
    };
    h.click_label("Drafting");
    h.click_label("Sheet line");
    click(&mut h, [30., 60.]);
    click(&mut h, [54., 92.]);
    wait_and_apply_page(&mut h);
    let base = saved_drawing(&h);
    assert!(base.views.is_empty());
    assert_eq!(base.annotations.len(), 1);

    h.click_label("Common");
    assert!(
        toolbar_caption(&mut h, "Model dimension").left()
            < toolbar_caption(&mut h, "Sheet dimension").left()
    );
    h.click_label("Sheet dimension");
    let revision = h.revision();
    click(&mut h, [30.5, 59.5]);
    click(&mut h, [54.5, 92.5]);
    let preview_position = h.app.current().drawings.sheet_point([51.5, 69.]).unwrap();
    let preview = h.render(vec![egui::Event::PointerMoved(preview_position)]);
    for point in [[30., 60.], [54., 92.]] {
        let screen = h.app.current().drawings.sheet_point(point).unwrap();
        assert!(preview.shapes.iter().any(|entry| matches!(
            &entry.shape,
            egui::Shape::Circle(circle) if circle.center.distance(screen) < 0.1
        )));
    }
    assert!(preview.shapes.iter().any(|entry| matches!(
        &entry.shape, egui::Shape::Text(text) if text.galley.text() == "40.0"
    )));
    preview.drop_without_applying_deltas();
    assert!(!h.app.current().drawings.dirty());
    assert_eq!(h.revision(), revision);
    click(&mut h, [51.5, 69.]);
    assert_eq!(h.revision(), revision + 1);
    let first = saved_drawing(&h).annotations[1].clone();
    assert!(matches!(
        first.kind,
        drawings::AnnotationKind::DraftDimension {
            a: [30., 60.],
            b: [54., 92.],
            paper_space: true,
            ..
        }
    ));
    assert!(h.texts().iter().any(|text| text == "40.0"));
    h.app.invoke(Command::Undo, &[], Channel::Ui).unwrap();
    assert_eq!(saved_drawing(&h).annotations, base.annotations);
    h.app.invoke(Command::Redo, &[], Channel::Ui).unwrap();
    assert_eq!(saved_drawing(&h).annotations[1], first);

    h.click_label("Sheet dimension");
    let revision = h.revision();
    click(&mut h, [66., 76.]);
    click(&mut h, [78., 92.]);
    click(&mut h, [91., 81.]);
    assert_eq!(h.revision(), revision + 1);
    let saved = saved_drawing(&h);
    assert_eq!(saved.annotations.len(), 3);
    assert_eq!(saved.annotations[1], first);
    let drawings::AnnotationKind::DraftDimension {
        a, b, paper_space, ..
    } = saved.annotations[2].kind
    else {
        panic!("second sheet dimension")
    };
    assert!(paper_space);
    assert_eq!(a, [66., 76.]);
    assert_eq!(b, [78., 92.]);

    let current = h.app.current();
    let sheet = current.drawings.selected_page().unwrap();
    let file = project_file::ProjectFile::new(current.session.document().clone()).unwrap();
    assert!(
        file.capabilities()
            .contains(drawings::PAPER_DIMENSION_CAPABILITY)
    );
    let mut bytes = vec![];
    project_file::write(&file, &mut bytes, Default::default()).unwrap();
    let reopened = project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project
    .document;
    assert_eq!(
        drawings::read(&reopened, sheet.book).unwrap().pages,
        [saved]
    );
    let evaluation = native_drawing_evaluation(&reopened, 0).unwrap();
    let rendered =
        drawings::render::render_page(&reopened, 0, sheet.book, sheet.page, &evaluation).unwrap();
    let dxf = drawings::dxf::render_dxf(&rendered, 1., 4);
    let pdf = drawings::pdf::render_pdf(&[rendered], "Paper dimension");
    let pdf = String::from_utf8_lossy(&pdf);
    for value in ["40.0", "20.0"] {
        assert!(pdf.contains(&format!("({value})")));
        assert!(dxf.lines().any(|line| line == value));
    }
    assert!(!pdf.contains("(160.0)"));
}

#[test]
fn model_dimension_measures_native_corners_on_the_sheet_and_exports_from_saved_source() {
    use multicad_core::{drawings, inspection, project_file};

    let (mut h, part) = native_drawing_sheet();
    let view = scaled_dimension_view(&mut h, [0., 0., 1.], vec![part]);
    let sheet = h.app.current().drawings.selected_page().unwrap();
    let revision = h.revision();
    let original = h.app.current().session.document().clone();
    assert_eq!(inspection::pins(&original).count(), 0);
    let [a, b] = [[0., 0., 0.], [60., 0., 0.]]
        .map(|world| view.paper_point(drawings::view_coordinates(&view, world)));
    assert_eq!(b[0] - a[0], 30.);
    let click = |h: &mut Harness, point| {
        h.click_at(h.app.current().drawings.sheet_point(point).unwrap());
        h.frame(vec![]);
    };
    h.click_label("Model dimension");
    assert_eq!(h.app.mode, Mode::Drawings);
    assert!(h.texts().iter().any(|text| text == "Measure"));
    click(&mut h, a);
    h.key(egui::Key::Escape);
    let project = h.app.current();
    assert!(
        project
            .drawings
            .enabled(crate::drawings::DrawingTool::DraftCircle, &project.session),
        "Escape should close the dimension tool and re-enable drafting"
    );
    assert!(!h.app.current().drawings.dirty());
    assert_eq!(h.revision(), revision);
    assert_eq!(h.app.current().session.document(), &original);

    h.click_label("Model dimension");
    click(&mut h, a);
    click(&mut h, a);
    assert_eq!(h.revision(), revision);
    click(&mut h, b);
    assert!(h.texts().iter().any(|text| text == "60.000 mm"));
    assert!(!h.app.current().drawings.dirty());
    assert_eq!(h.revision(), revision);
    click(&mut h, [5., 5.]);
    assert!(!h.app.current().drawings.dirty());
    assert_eq!(h.revision(), revision);
    click(&mut h, [(a[0] + b[0]) * 0.5, a[1] + 15.]);
    assert!(!h.app.current().drawings.dirty());
    assert_eq!(h.revision(), revision + 1);
    let page = saved_drawing(&h);
    let [annotation] = page.annotations.as_slice() else {
        panic!("one dimension")
    };
    let drawings::AnnotationKind::Dimension {
        view: owner,
        measure,
        offset_mm,
        ..
    } = &annotation.kind
    else {
        panic!("associated model dimension")
    };
    assert!((offset_mm + 15.).abs() < 1e-4);
    assert_eq!(*owner, view.id);
    let drawings::DimensionMeasure::Linear { a, b, direction } = measure.as_ref() else {
        panic!("linear dimension")
    };
    assert_eq!(*direction, drawings::LinearDirection::TrueLength);
    assert_eq!([a.source, b.source], [part, part]);
    assert_ne!(a.intent.id, b.intent.id);

    let project = h.app.current();
    assert_eq!(inspection::pins(project.session.document()).count(), 0);
    let file = project_file::ProjectFile::new(project.session.document().clone()).unwrap();
    assert!(
        file.capabilities()
            .contains(drawings::TRUE_LENGTH_CAPABILITY)
    );
    let mut bytes = vec![];
    project_file::write(&file, &mut bytes, Default::default()).unwrap();
    let reopened = project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project
    .document;
    assert_eq!(
        drawings::read(&reopened, sheet.book)
            .unwrap()
            .pages
            .as_slice(),
        std::slice::from_ref(&page)
    );
    let evaluated = native_drawing_evaluation(&reopened, 0).unwrap();
    let drawings::AnnotationEvaluation::Ready { graphic } = &evaluated.annotations[&annotation.id]
    else {
        panic!("current native dimension after reopening")
    };
    assert_eq!(graphic.value, 60.);
    let rendered =
        drawings::render::render_page(&reopened, 0, sheet.book, sheet.page, &evaluated).unwrap();
    let pdf = drawings::pdf::render_pdf(&[rendered], "Measurement drawing");
    assert!(String::from_utf8_lossy(&pdf).contains("(60.000)"));

    let [a, b] = [a, b].map(|reference| {
        let mut reference = reference.clone();
        reference.intent.id = EntityId::new();
        reference
    });
    let request = inspection::PinRequest::new("Plate width", inspection::MeasurementQuery { a, b });
    let session = &mut h.app.current_mut().session;
    let prepared = inspection::prepare_pin(
        session,
        session.revision(),
        Actor::local(Channel::Ui),
        &request,
    )
    .unwrap();
    session.commit(prepared).unwrap();
    h.frame(vec![]);
    h.click_label("Model dimension");
    assert!(!h.app.current().drawings.dirty());
    h.click_label("Use pinned measurement");
    h.click_label("Aligned");
    assert!(h.app.current().drawings.dirty());
    wait_and_apply_page(&mut h);
    assert_eq!(saved_drawing(&h).annotations.len(), 2);
}

#[test]
fn model_dimension_places_perpendicular_distance_in_both_pick_orders_and_a_third_pick_angle() {
    use multicad_core::drawings;

    let (mut h, part) = native_drawing_sheet();
    let view = scaled_dimension_view(&mut h, [0., 0., 1.], vec![part]);
    let on_paper = |world| view.paper_point(drawings::view_coordinates(&view, world));
    let corner = on_paper([0., 0., 30.]);
    let edge_midpoint = on_paper([30., 0., 0.]);
    assert_eq!(edge_midpoint[1] - corner[1], 15.);
    let base = saved_drawing(&h);
    for pair in [[corner, edge_midpoint], [edge_midpoint, corner]] {
        wait_for_dimension_view(&mut h);
        h.click_label("Model dimension");
        let revision = h.revision();
        pair.into_iter().for_each(|at| click_paper(&mut h, at));
        assert_eq!(h.revision(), revision);
        let placement = [95., 103.];
        let at = h.app.current().drawings.sheet_point(placement).unwrap();
        let preview = h.render(vec![egui::Event::PointerMoved(at)]);
        let placed_preview = preview.shapes.iter().any(|entry| {
            matches!(&entry.shape, egui::Shape::Text(text) if text.galley.text() == "30.000")
        });
        preview.drop_without_applying_deltas();
        assert!(
            placed_preview,
            "the perpendicular dimension follows the cursor"
        );
        assert_eq!(h.revision(), revision);
        click_paper(&mut h, placement);
        assert_eq!(h.revision(), revision + 1);
        let annotation = evaluated_model_dimension(&h, 30.);
        let drawings::AnnotationKind::Dimension {
            view: owner,
            measure,
            ..
        } = annotation.kind
        else {
            panic!("expected a persistent model dimension")
        };
        assert_eq!(owner, view.id);
        assert!(matches!(
            measure.as_ref(),
            drawings::DimensionMeasure::Perpendicular { .. }
        ));
        assert!(
            measure
                .references()
                .iter()
                .all(|reference| reference.source == part)
        );
        h.app.invoke(Command::Undo, &[], Channel::Ui).unwrap();
        assert_eq!(saved_drawing(&h), base);
        h.frame(vec![]);
    }

    wait_for_dimension_view(&mut h);
    h.click_label("Model dimension");
    let revision = h.revision();
    click_paper(&mut h, on_paper([60., 0., 0.]));
    click_paper(&mut h, on_paper([0., 0., 0.]));
    let at = h.app.current().drawings.sheet_point(corner).unwrap();
    h.frame(vec![egui::Event::PointerMoved(at)]);
    assert!(
        h.texts()
            .iter()
            .any(|label| label.contains("Click to choose angle"))
    );
    click_paper(&mut h, corner);
    assert_eq!(
        h.revision(),
        revision,
        "the third reference selects, rather than places, the angle"
    );
    assert_eq!(saved_drawing(&h), base);
    let placement = [92., 123.];
    let at = h.app.current().drawings.sheet_point(placement).unwrap();
    let preview = h.render(vec![egui::Event::PointerMoved(at)]);
    let shows_angle = preview.shapes.iter().any(|entry| {
        matches!(&entry.shape, egui::Shape::Text(text) if text.galley.text().starts_with("90") && text.galley.text().ends_with('°'))
    });
    preview.drop_without_applying_deltas();
    assert!(
        shows_angle,
        "the angle previews while the pointer is over blank paper"
    );
    assert_eq!(h.revision(), revision);
    click_paper(&mut h, placement);
    assert_eq!(h.revision(), revision + 1);
    let annotation = evaluated_model_dimension(&h, 90.);
    assert!(
        matches!(annotation.kind, drawings::AnnotationKind::Dimension { measure, .. }
        if matches!(measure.as_ref(), drawings::DimensionMeasure::ThreePointAngle { .. }))
    );
}

#[test]
fn model_dimension_places_circle_diameter_radius_and_center_to_line() {
    use multicad_core::{
        drawings,
        model::{PrimitiveFrame, PrimitiveParameters, PrimitiveRequest, length, prepare_primitive},
    };

    let (mut h, box_part) = native_drawing_sheet();
    let cylinder = PrimitiveRequest::new(
        "Circular reference",
        PrimitiveParameters::Cylinder {
            radius: length(10.),
            height: length(30.),
            frame: PrimitiveFrame {
                origin: [90., 25., 0.].map(length),
                ..Default::default()
            },
        },
    );
    let session = &mut h.app.current_mut().session;
    let prepared = prepare_primitive(
        session,
        session.revision(),
        Actor::local(Channel::Ui),
        &cylinder,
    )
    .unwrap();
    session.commit(prepared.prepared).unwrap();
    h.frame(vec![]);
    let view = scaled_dimension_view(&mut h, [0., 1., 0.], vec![box_part, cylinder.body]);
    let on_paper = |world| view.paper_point(drawings::view_coordinates(&view, world));
    let center = on_paper([90., 25., 30.]);
    let rim = on_paper([100., 25., 30.]);
    assert_eq!(rim[0] - center[0], 5.);
    let placement = [186., 82.];

    for (mode, expected) in [("Diameter", 20.), ("Radius", 10.)] {
        wait_for_dimension_view(&mut h);
        h.click_label("Model dimension");
        let revision = h.revision();
        click_paper(&mut h, rim);
        assert!(h.texts().iter().any(|label| label == "Diameter"));
        assert!(h.texts().iter().any(|label| label == "Radius"));
        assert!(!h.texts().iter().any(|label| label == "Hole callout"));
        if mode == "Radius" {
            h.click_label(mode);
        }
        assert_eq!(h.revision(), revision);
        click_paper(&mut h, placement);
        assert_eq!(h.revision(), revision + 1);
        let annotation = evaluated_model_dimension(&h, expected);
        let drawings::AnnotationKind::Dimension { measure, .. } = annotation.kind else {
            panic!("expected a persistent radial dimension")
        };
        let references = measure.references();
        assert_eq!(references.len(), 1);
        assert_eq!(references[0].source, cylinder.body);
    }

    wait_for_dimension_view(&mut h);
    h.click_label("Model dimension");
    let revision = h.revision();
    click_paper(&mut h, on_paper([60., 25., 30.]));
    click_paper(&mut h, center);
    assert_eq!(h.revision(), revision);
    click_paper(&mut h, [151., 126.]);
    assert_eq!(h.revision(), revision + 1);
    let annotation = evaluated_model_dimension(&h, 30.);
    let drawings::AnnotationKind::Dimension { measure, .. } = annotation.kind else {
        panic!("expected an associative center-to-line dimension")
    };
    assert!(matches!(
        measure.as_ref(),
        drawings::DimensionMeasure::Perpendicular { .. }
    ));
    let mut sources = measure
        .references()
        .iter()
        .map(|reference| reference.source)
        .collect::<Vec<_>>();
    sources.sort();
    let mut expected = [box_part, cylinder.body];
    expected.sort();
    assert_eq!(sources, expected);
}

#[test]
fn sheet_dimension_places_drafting_circle_and_center_to_line_in_paper_units() {
    use multicad_core::drawings;

    let mut h = Harness::new(Document::new("Paper geometry dimensions").unwrap());
    h.click_label("Drawings");
    h.click_label("New drawing");
    sheet_widget(&mut h, "Model length", false);
    h.type_into_field("Model length", "4");
    wait_and_apply_page(&mut h);
    h.click_label("Drafting");
    h.click_label("Sheet line");
    click_paper(&mut h, [30., 60.]);
    click_paper(&mut h, [70., 60.]);
    wait_and_apply_page(&mut h);
    h.click_label("Sheet circle");
    click_paper(&mut h, [52., 90.]);
    click_paper(&mut h, [62., 90.]);
    wait_and_apply_page(&mut h);
    h.click_label("Common");
    let base = saved_drawing(&h);
    assert!(base.views.is_empty());
    assert_eq!(base.settings.scale.denominator, 4);

    h.click_label("Sheet dimension");
    let revision = h.revision();
    click_paper(&mut h, [62., 90.]);
    assert_eq!(h.revision(), revision);
    click_paper(&mut h, [85., 92.]);
    assert_eq!(h.revision(), revision + 1);
    let page = saved_drawing(&h);
    let annotation = page.annotations.last().unwrap();
    assert!(matches!(
        annotation.kind,
        drawings::AnnotationKind::SheetDimension { .. }
    ));
    let graphic = drawings::sheet_graphic(annotation);
    assert!((graphic.value - 20.).abs() < 1e-10);
    assert!(graphic.text.starts_with('Ø'));

    h.click_label("Sheet dimension");
    let revision = h.revision();
    click_paper(&mut h, [48., 60.]);
    click_paper(&mut h, [52., 90.]);
    assert_eq!(h.revision(), revision);
    click_paper(&mut h, [86., 70.]);
    assert_eq!(h.revision(), revision + 1);
    let page = saved_drawing(&h);
    let annotation = page.annotations.last().unwrap();
    let drawings::AnnotationKind::DraftDimension {
        a,
        b,
        offset_mm,
        precision,
        paper_space: true,
    } = annotation.kind
    else {
        panic!("paper-space perpendicular dimension");
    };
    assert_eq!([a, b], [[52., 90.], [52., 60.]]);
    let graphic = drawings::sheet_dimension(&page, a, b, offset_mm, precision, true);
    assert_eq!(graphic.value, 30.);
}

#[test]
fn drawing_inspector_replays_sheet_and_view_setup_at_native_widths() {
    use multicad_core::drawings::{PaperSize, Scale};

    for (size, width) in [
        (egui::vec2(1360., 860.), 270.),
        (egui::vec2(1024., 600.), 180.),
    ] {
        let (mut h, _) = native_drawing_sheet();
        h.ctx.data_mut(|data| {
            data.insert_persisted(
                egui::Id::new("drawing-inspector"),
                egui::PanelState {
                    outer_rect: egui::Rect::from_min_max(
                        egui::pos2(size.x - width, 0.),
                        size.to_pos2(),
                    ),
                },
            );
        });
        h.resize(size);
        assert!(h.texts().iter().any(|text| text == "Sheet settings"));
        let (_, paper, _) = sheet_widget(&mut h, "Paper size", false);
        h.click_at(paper.center());
        h.click_label("A3");
        let (_, margin, _) = sheet_widget(&mut h, "Printable margin", false);
        h.type_into_field("Printable margin", "235");
        assert!(
            h.texts()
                .iter()
                .any(|text| text.contains("or less for this paper"))
        );
        assert_eq!(sheet_widget(&mut h, "Printable margin", false).1, margin);
        h.type_into_field("Printable margin", "11");
        let apply = if width < 200. { "Apply" } else { "Apply page" };
        h.click_label(apply);
        assert_eq!(saved_drawing(&h).settings.paper, PaperSize::A3);

        h.click_label("Add model view");
        h.until("the native projection preview", |app| {
            app.current()
                .drawings
                .next_step_hint()
                .is_some_and(|hint| hint.starts_with("Click the sheet to place the front view"))
        });
        h.click_at(h.app.current().drawings.sheet_point([115., 105.]).unwrap());
        h.until("the placed front view", |app| {
            !app.current().drawings.view_placement_active()
        });
        let view = saved_drawing(&h).views.remove(0);
        h.click_label(&view.name);
        h.frame(vec![]);
        assert!(h.texts().iter().any(|text| text == "Model view"));
        let name = sheet_widget(&mut h, "View name", false).1;
        let paint = h.render(vec![]);
        let glyph = paint
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text)
                    if text.galley.text() == view.name
                        && name.contains_rect(text.visual_bounding_rect()) =>
                {
                    Some(text.visual_bounding_rect())
                }
                _ => None,
            })
            .expect("view name rendered inside the field");
        paint.drop_without_applying_deltas();
        assert!((glyph.center().y - name.center().y).abs() <= 2.);
        h.type_into_field("View name", "Machined top");
        assert!(h.ctx.text_edit_focused());
        let focused = h.render(vec![]);
        let focus_stroke = h.ctx.style_of(h.ctx.theme()).visuals.selection.stroke;
        assert!(focused.shapes.iter().any(|entry| matches!(
            &entry.shape,
            egui::Shape::Rect(rect)
                if rect.stroke == focus_stroke && rect.rect.center().distance(name.center()) < 2.
        )));
        focused.drop_without_applying_deltas();
        let orientation = sheet_widget(&mut h, "Orientation", false).1;
        h.click_at(orientation.center());
        h.click_label("Top (+Z)");
        let scale = sheet_widget(&mut h, "View scale (paper : model)", false).1;
        h.click_at(scale.center());
        h.click_label("1:2");
        assert!(h.app.current().drawings.dirty());
        click_current_drawing_sidebar_sheet(&mut h);
        h.frame(vec![]);
        assert!(h.texts().iter().any(|text| text == "Sheet settings"));
        h.until("the changed native drawing preview", |app| {
            let project = app.current();
            project
                .drawings
                .enabled(crate::drawings::DrawingTool::Apply, &project.session)
        });
        h.click_label(apply);
        let sheet = saved_drawing(&h);
        assert_eq!(sheet.settings.margin_mm, 11.);
        assert_eq!(sheet.views[0].id, view.id);
        assert_eq!(sheet.views[0].name, "Machined top");
        assert_eq!(sheet.views[0].frame.v, [0., 1., 0.]);
        assert_eq!(
            sheet.views[0].scale,
            Scale {
                numerator: 1,
                denominator: 2
            }
        );
    }
}

#[test]
fn title_block_double_click_edits_the_printed_cell_at_standard_and_compact_sizes() {
    use multicad_core::{drawings, project_file};

    fn cell_on_sheet(h: &Harness, name: &str) -> egui::Rect {
        let layout = drawings::layout_page(&saved_drawing(h), 1, 1).unwrap();
        let [x0, y0, x1, y1] = layout
            .title_cells
            .iter()
            .find(|cell| cell.label == name)
            .unwrap()
            .rect_mm;
        let [min, max] =
            [[x0, y0], [x1, y1]].map(|point| h.app.current().drawings.sheet_point(point).unwrap());
        egui::Rect::from_min_max(min, max)
    }

    fn click_cell(h: &mut Harness, name: &str, count: usize) {
        let point = cell_on_sheet(h, name).center();
        for _ in 0..count {
            h.click_at(point);
        }
        h.frame(vec![]);
    }

    fn assert_inline(h: &mut Harness, field: &str, value: &str, witness: [egui::Pos2; 2]) {
        assert!(h.app.current().drawings.title_edit_open(), "{field}");
        assert!(h.ctx.text_edit_focused(), "{field}");
        let cell = cell_on_sheet(h, field);
        let output = h.render(vec![]);
        let access = output.platform_output.accesskit_update.as_ref().unwrap();
        let (_, focused) = access
            .nodes
            .iter()
            .find(|(id, _)| *id == access.focus)
            .unwrap();
        assert!(matches!(
            focused.role(),
            egui::accesskit::Role::TextInput | egui::accesskit::Role::MultilineTextInput
        ));
        assert_eq!(focused.value().unwrap_or(""), value);
        let name = if field == "Drawn by" { "Author" } else { field };
        assert!(
            focused.label() == Some(name)
                || access.nodes.iter().any(|(id, node)| {
                    focused.labelled_by().contains(id)
                        && node.label().or(node.value()) == Some(name)
                }),
            "the focused text input has the accessible name {name}"
        );
        let bounds = focused.bounds().expect("inline title field bounds");
        let input = egui::Rect::from_min_max(
            egui::pos2(bounds.x0 as f32, bounds.y0 as f32),
            egui::pos2(bounds.x1 as f32, bounds.y1 as f32),
        );
        let overlap = input.intersect(cell);
        assert!(
            input.is_positive() && overlap.is_positive(),
            "{field}: {input:?} misses {cell:?}"
        );
        assert!(
            (input.left() - cell.left()).abs() <= 6. && cell.expand(2.).contains(input.center()),
            "{field}: {input:?} does not align with {cell:?}"
        );
        assert!(!access.nodes.iter().any(|(_, node)| matches!(
            node.role(),
            egui::accesskit::Role::Dialog | egui::accesskit::Role::AlertDialog
        )));
        assert!(!output.shapes.iter().any(|clipped| matches!(&clipped.shape,
            egui::Shape::Text(text) if text.galley.text() == "Edit title block")));
        assert!(
            output.shapes.iter().any(|clipped| {
                let egui::Shape::Path(path) = &clipped.shape else {
                    return false;
                };
                path.points.windows(2).any(|line| {
                    witness.into_iter().zip(line).all(|(expected, drawn)| {
                        drawn.distance(expected) < 0.2 && clipped.clip_rect.contains(*drawn)
                    }) || witness
                        .into_iter()
                        .rev()
                        .zip(line)
                        .all(|(expected, drawn)| {
                            drawn.distance(expected) < 0.2 && clipped.clip_rect.contains(*drawn)
                        })
                })
            }),
            "the native projection remains visible away from the editor"
        );
        output.drop_without_applying_deltas();
    }

    fn replace_inline(h: &mut Harness, value: &str) {
        let select_all = |pressed| egui::Event::Key {
            key: egui::Key::A,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        };
        h.frame(vec![select_all(true)]);
        h.frame(vec![select_all(false), egui::Event::Text(value.into())]);
    }

    for (size, width) in [
        (egui::vec2(1360., 860.), 270.),
        (egui::vec2(1024., 600.), 180.),
    ] {
        let (mut h, part) = native_drawing_sheet();
        h.ctx.data_mut(|data| {
            data.insert_persisted(
                egui::Id::new("drawing-inspector"),
                egui::PanelState {
                    outer_rect: egui::Rect::from_min_max(
                        egui::pos2(size.x - width, 0.),
                        size.to_pos2(),
                    ),
                },
            )
        });
        h.resize(size);
        let view = scaled_dimension_view(&mut h, [0., 0., 1.], vec![part]);
        if width < 200. {
            let anchor = h.app.current().drawings.sheet_point([148.5, 105.]).unwrap();
            let unzoomed = cell_on_sheet(&h, "Title").width();
            h.frame(vec![
                egui::Event::PointerMoved(anchor),
                egui::Event::Zoom(1.08),
            ]);
            assert!(cell_on_sheet(&h, "Title").width() > unzoomed * 1.05);
        }
        let witness = [[0., 0., 30.], [60., 0., 30.]].map(|world| {
            h.app
                .current()
                .drawings
                .sheet_point(view.paper_point(drawings::view_coordinates(&view, world)))
                .unwrap()
        });
        let start = h.revision();
        assert!(saved_drawing(&h).info.project.is_empty());
        for label in ["Units / scale", "Sheet"] {
            click_cell(&mut h, label, 2);
            assert!(!h.app.current().drawings.title_edit_open(), "{label}");
        }
        click_cell(&mut h, "Project", 1);
        assert!(!h.app.current().drawings.title_edit_open());
        click_cell(&mut h, "Project", 1);
        assert_inline(&mut h, "Project", "", witness);
        replace_inline(&mut h, "Oak project");
        assert_eq!(h.revision(), start);
        h.key(egui::Key::Enter);
        assert_eq!(h.revision(), start + 1);
        assert_eq!(saved_drawing(&h).info.project, "Oak project");
        wait_for_dimension_view(&mut h);
        // Placing the fixture projection selects it. Inline editing leaves
        // that selection alone; page metadata belongs to Sheet settings.
        assert!(h.texts().iter().any(|text| text == "Model view"));
        click_current_drawing_sidebar_sheet(&mut h);
        assert!(h.texts().iter().any(|text| text == "Sheet settings"));
        let (inspector, _, _) = sheet_widget(&mut h, "Project", false);
        let cell = cell_on_sheet(&h, "Project");
        let output = h.render(vec![]);
        assert!(
            output
                .platform_output
                .accesskit_update
                .as_ref()
                .unwrap()
                .nodes
                .iter()
                .any(|(id, node)| *id == inspector && node.value() == Some("Oak project"))
        );
        assert!(output.shapes.iter().any(|clipped| matches!(&clipped.shape, egui::Shape::Text(text)
            if text.galley.text() == "Oak project" && cell.contains(text.visual_bounding_rect().center()))));
        output.drop_without_applying_deltas();

        let previous_title = saved_drawing(&h).info.title;
        click_cell(&mut h, "Title", 2);
        assert_inline(&mut h, "Title", &previous_title, witness);
        replace_inline(&mut h, "Workshop plans");
        assert_eq!(h.revision(), start + 1);
        h.key(egui::Key::Enter);
        assert_eq!(h.revision(), start + 2);
        assert_eq!(saved_drawing(&h).info.title, "Workshop plans");
        h.app.invoke(Command::Undo, &[], Channel::Ui).unwrap();
        assert_eq!(saved_drawing(&h).info.title, previous_title);
        assert_eq!(saved_drawing(&h).info.project, "Oak project");
        h.app.invoke(Command::Redo, &[], Channel::Ui).unwrap();
        wait_for_dimension_view(&mut h);

        let revision = h.revision();
        click_cell(&mut h, "Project", 2);
        assert_inline(&mut h, "Project", "Oak project", witness);
        replace_inline(&mut h, "Rejected project");
        h.key(egui::Key::Escape);
        assert!(!h.app.current().drawings.title_edit_open());
        assert_eq!(h.revision(), revision);
        assert_eq!(saved_drawing(&h).info.project, "Oak project");

        click_cell(&mut h, "Drawn by", 2);
        assert_inline(&mut h, "Drawn by", "", witness);
        replace_inline(&mut h, "A. Maker");
        h.key(egui::Key::Enter);
        assert_eq!(h.revision(), revision + 1);
        assert_eq!(saved_drawing(&h).info.author, "A. Maker");
        wait_for_dimension_view(&mut h);

        if width >= 200. {
            let revision = h.revision();
            sheet_widget(&mut h, "Title", false);
            h.type_into_field("Title", "Workshop plans draft");
            assert!(h.app.current().drawings.dirty());
            click_cell(&mut h, "Revision", 2);
            assert_inline(&mut h, "Revision", "", witness);
            replace_inline(&mut h, "B2");
            h.key(egui::Key::Enter);
            assert_eq!(h.revision(), revision);
            assert!(saved_drawing(&h).info.revision.is_empty());
            wait_and_apply_page(&mut h);
            assert_eq!(saved_drawing(&h).info.revision, "B2");
        }

        let saved = saved_drawing(&h);
        let expected_title = if width >= 200. {
            "Workshop plans draft"
        } else {
            "Workshop plans"
        };
        assert_eq!(saved.info.title, expected_title);
        let project = h.app.current();
        let mut bytes = vec![];
        project_file::write(
            &project_file::ProjectFile::new(project.session.document().clone()).unwrap(),
            &mut bytes,
            Default::default(),
        )
        .unwrap();
        let reopened = project_file::read(
            &mut bytes.as_slice(),
            Default::default(),
            &project_file::supported_capabilities(),
        )
        .unwrap()
        .project
        .document;
        let sheet = project.drawings.selected_page().unwrap();
        assert_eq!(
            drawings::read(&reopened, sheet.book).unwrap().pages,
            [saved]
        );
        let evaluated = native_drawing_evaluation(&reopened, 0).unwrap();
        let rendered =
            drawings::render::render_page(&reopened, 0, sheet.book, sheet.page, &evaluated)
                .unwrap();
        let pdf = drawings::pdf::render_pdf(&[rendered], "Title block check");
        let contents = String::from_utf8_lossy(&pdf);
        assert!(contents.contains("(Oak project)") && contents.contains("(A. Maker)"));
        assert!(contents.contains(&format!("({expected_title})")));
        assert!(contents.contains("(Units / scale)") && contents.contains("(Sheet)"));
        assert!(!contents.contains("(Projection)") && !contents.contains("(First angle)"));
        assert!(!contents.contains("Rejected project"));
    }
}

#[test]
fn blank_paper_sheet_tree_and_escape_clear_only_the_selected_drawing_view() {
    let (mut h, _) = native_drawing_sheet();
    h.click_label("Add model view");
    h.until("a native model view ready for paper placement", |app| {
        app.current()
            .drawings
            .next_step_hint()
            .is_some_and(|hint| hint.starts_with("Click the sheet to place the front view"))
    });
    h.click_at(h.app.current().drawings.sheet_point([105., 90.]).unwrap());
    h.until("the placed model projection", |app| {
        !app.current().drawings.view_placement_active()
    });
    let projection = saved_drawing(&h).views.remove(0);
    let before = h.app.current().session.document().clone();
    let sheet = h.app.current().drawings.selected_page();
    let revision = h.revision();

    let sheet_row = |h: &mut Harness, expect_selected| {
        let output = h.render(vec![]);
        let (position, selected) = output
            .platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .find_map(|(_, node)| {
                let bounds = node.bounds()?;
                (node.label() == Some(&projection.name) && bounds.x1 < 340.).then_some((
                    egui::pos2(
                        ((bounds.x0 + bounds.x1) * 0.5) as f32,
                        ((bounds.y0 + bounds.y1) * 0.5) as f32,
                    ),
                    node.toggled() == Some(egui::accesskit::Toggled::True),
                ))
            })
            .expect("the accessible view row in the left sidebar");
        let view = h
            .app
            .current()
            .drawings
            .sheet_point(projection.position_mm)
            .unwrap();
        let canvas_highlight = output.shapes.iter().any(|entry| matches!(
            &entry.shape, egui::Shape::Rect(rect)
                if rect.stroke.color == egui::Color32::from_rgb(30, 110, 180) && rect.rect.contains(view)
        ));
        output.drop_without_applying_deltas();
        assert_eq!(selected, expect_selected);
        assert_eq!(canvas_highlight, expect_selected);
        assert_eq!(h.app.current().drawings.selected_page(), sheet);
        position
    };
    let blank =
        |h: &mut Harness| h.click_at(h.app.current().drawings.sheet_point([3., 3.]).unwrap());
    blank(&mut h);
    sheet_row(&mut h, false);
    h.click_label("Show title block");
    assert!(h.app.current().drawings.dirty());

    h.click_at(
        h.app
            .current()
            .drawings
            .sheet_point(projection.position_mm)
            .unwrap(),
    );
    sheet_row(&mut h, true);
    blank(&mut h);
    let row = sheet_row(&mut h, false);
    assert!(h.texts().iter().any(|text| text == "Paper and scale"));

    h.click_at(row);
    sheet_row(&mut h, true);
    click_current_drawing_sidebar_sheet(&mut h);
    let row = sheet_row(&mut h, false);
    assert!(h.texts().iter().any(|text| text == "Paper and scale"));

    h.click_at(row);
    sheet_row(&mut h, true);
    h.key(egui::Key::Escape);
    sheet_row(&mut h, false);
    assert!(h.texts().iter().any(|text| text == "Paper and scale"));
    assert!(h.app.current().drawings.dirty());
    assert_eq!(h.revision(), revision);
    assert_eq!(h.app.current().session.document(), &before);
    wait_and_apply_page(&mut h);
    assert!(!saved_drawing(&h).settings.title_block);
}

#[test]
fn fitted_drawings_show_the_complete_paper_and_the_same_top_model_edge_as_pdf() {
    use multicad_core::drawings::{
        self, Orientation, PaperSize, Scale,
        pdf::{PT_PER_MM, render_pdf},
        render::{Layer, render_page},
    };

    for (paper, orientation, resized) in [
        (
            PaperSize::A4,
            Orientation::Portrait,
            egui::vec2(1024., 600.),
        ),
        (
            PaperSize::A4,
            Orientation::Landscape,
            egui::vec2(1024., 600.),
        ),
        (
            PaperSize::Custom {
                width_mm: 1000.,
                height_mm: 2000.,
            },
            Orientation::Portrait,
            egui::vec2(1024., 360.),
        ),
    ] {
        let (mut h, _) = native_drawing_sheet();
        h.click_label("Add model view");
        h.until("a native model view ready for paper placement", |app| {
            app.current()
                .drawings
                .next_step_hint()
                .is_some_and(|hint| hint.starts_with("Click the sheet to place the front view"))
        });
        h.click_at(h.app.current().drawings.sheet_point([105., 90.]).unwrap());
        h.until("the placed model projection", |app| {
            !app.current().drawings.view_placement_active()
        });
        let sheet = h.app.current().drawings.selected_page().unwrap();
        let project = h.app.current_mut();
        let mut book = drawings::read(project.session.document(), sheet.book).unwrap();
        let page = book
            .pages
            .iter_mut()
            .find(|page| page.id == sheet.page)
            .unwrap();
        page.settings.paper = paper;
        page.settings.orientation = orientation;
        page.views[0].scale = Scale {
            numerator: 1,
            denominator: 1,
        };
        page.views[0].position_mm = [68., page.settings.margin_mm + 18.];
        let edits = drawings::replace_edits(project.session.document(), sheet.book, &book).unwrap();
        project
            .session
            .apply(multicad_core::commands::Request {
                expected_revision: project.session.revision(),
                actor: Actor::local(Channel::Ui),
                label: "Place a checked model edge near the top margin".into(),
                edits,
            })
            .unwrap();
        h.until("the current native view near the top", |app| {
            let project = app.current();
            project
                .drawings
                .preview_outcome(&project.session)
                .is_some_and(|result| result == Ok(1))
        });
        let session = &h.app.current().session;
        let evaluation = native_drawing_evaluation(session.document(), session.revision()).unwrap();
        let rendered = render_page(
            session.document(),
            session.revision(),
            sheet.book,
            sheet.page,
            &evaluation,
        )
        .unwrap();
        let line = rendered
            .polylines
            .iter()
            .filter(|line| {
                line.layer == Layer::Visible
                    && line.points.len() == 2
                    && (line.points[0][1] - line.points[1][1]).abs() < 1e-6
            })
            .min_by(|a, b| a.points[0][1].total_cmp(&b.points[0][1]))
            .unwrap();
        assert!(
            line.points[0][1] < 30.,
            "native view should have a line near the top"
        );
        let witness = [line.points[0], line.points[1]];
        let pdf = render_pdf(std::slice::from_ref(&rendered), "Fitted drawing");
        let pdf = String::from_utf8_lossy(&pdf);
        let expected = witness.map(|[x, y]| [x * PT_PER_MM, (rendered.size_mm[1] - y) * PT_PER_MM]);
        let terms = pdf.split_whitespace().collect::<Vec<_>>();
        assert!(
            terms.windows(6).any(|window| {
                window[2] == "m"
                    && window[5] == "l"
                    && [window[0], window[1], window[3], window[4]]
                        .iter()
                        .zip(expected.into_iter().flatten())
                        .all(|(term, value)| {
                            term.parse::<f64>()
                                .is_ok_and(|number| (number - value).abs() <= 0.001)
                        })
            }),
            "the PDF must contain the same near-top line"
        );

        let bounds = |h: &mut Harness| {
            let output = h.render(vec![]);
            let (paper, canvas) = output
                .shapes
                .iter()
                .find_map(|clipped| match &clipped.shape {
                    egui::Shape::Rect(rect) if rect.fill == egui::Color32::from_gray(250) => {
                        Some((rect.rect, clipped.clip_rect))
                    }
                    _ => None,
                })
                .expect("the painted paper");
            let fit = output
                .platform_output
                .accesskit_update
                .as_ref()
                .and_then(|update| {
                    update.nodes.iter().find_map(|(_, node)| {
                        (node.label() == Some("Fit sheet"))
                            .then(|| node.bounds())
                            .flatten()
                    })
                })
                .map(|bounds| {
                    egui::Rect::from_min_max(
                        egui::pos2(bounds.x0 as f32, bounds.y0 as f32),
                        egui::pos2(bounds.x1 as f32, bounds.y1 as f32),
                    )
                })
                .expect("the accessible Fit sheet control");
            let hint = output
                .shapes
                .iter()
                .find_map(|clipped| match &clipped.shape {
                    egui::Shape::Rect(rect)
                        if rect.fill == egui::Color32::from_rgba_unmultiplied(20, 30, 45, 230) =>
                    {
                        Some(rect.rect)
                    }
                    _ => None,
                });
            let scale = paper.width() / rendered.size_mm[0] as f32;
            let expected = witness.map(|[x, y]| paper.min + egui::vec2(x as f32, y as f32) * scale);
            let visible = output.shapes.iter().any(|entry| {
                let egui::Shape::Path(path) = &entry.shape else {
                    return false;
                };
                path.points.windows(2).any(|pair| {
                    expected.into_iter().zip(pair).all(|(at, drawn)| {
                        at.distance(*drawn) <= 0.2 && entry.clip_rect.contains(*drawn)
                    })
                })
            });
            output.drop_without_applying_deltas();
            (paper, canvas, fit, hint, visible)
        };
        let check_fit = |h: &mut Harness| {
            let (paper, canvas, fit, hint, top_content) = bounds(h);
            assert!(
                canvas.contains_rect(paper),
                "{orientation:?} paper {paper:?} exceeds usable canvas {canvas:?}"
            );
            let ribbon = egui::PanelState::load(&h.ctx, egui::Id::new("ribbon")).unwrap();
            let command = egui::PanelState::load(&h.ctx, egui::Id::new("command-entry")).unwrap();
            assert!((canvas.top() - ribbon.outer_rect.bottom()).abs() <= 16.);
            assert!((canvas.bottom() - command.outer_rect.top()).abs() <= 16.);
            assert!(
                canvas.contains_rect(fit)
                    && canvas.right() - fit.center().x < 52.
                    && canvas.bottom() - fit.center().y < 52.,
                "Fit sheet {fit:?} should overlay the bottom-right of {canvas:?}"
            );
            assert!(
                !paper.intersects(fit),
                "Fit sheet {fit:?} covers paper {paper:?}"
            );
            assert!(
                hint.is_none_or(|hint| !paper.intersects(hint)),
                "Drawing hint {hint:?} covers paper {paper:?}"
            );
            assert!(
                top_content,
                "the native model edge near the top must be painted within the clip"
            );
            paper
        };
        check_fit(&mut h);
        h.resize(resized);
        let fitted = check_fit(&mut h);
        if resized.y >= 600. {
            h.click_at(h.app.current().drawings.sheet_point([68., 28.]).unwrap());
            assert!(h.texts().iter().any(|text| text == "Parts shown"));
            h.click_label("Blueprint");
            assert!(h.app.preferences().drawing_blueprint);
            assert!(h.texts().iter().any(|text| text == "Parts shown"));
            assert_eq!(
                h.app.current().drawings.selected_page().as_ref(),
                Some(&sheet)
            );
            h.click_label("Light");
            assert!(!h.app.preferences().drawing_blueprint);
            check_fit(&mut h);
            click_current_drawing_sidebar_sheet(&mut h);
            check_fit(&mut h);
        }
        let revision = h.revision();
        h.frame(vec![
            egui::Event::PointerMoved(fitted.center()),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                delta: egui::vec2(0., 3.),
                modifiers: egui::Modifiers::NONE,
                phase: egui::TouchPhase::Move,
            },
        ]);
        let zoomed = bounds(&mut h).0;
        assert!(zoomed.width() > fitted.width() * 1.4);

        let start = fitted.center();
        let delta = egui::vec2(18., 23.);
        h.frame(vec![egui::Event::PointerButton {
            pos: start,
            button: egui::PointerButton::Middle,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        }]);
        h.frame(vec![egui::Event::PointerMoved(start + delta)]);
        h.frame(vec![egui::Event::PointerButton {
            pos: start + delta,
            button: egui::PointerButton::Middle,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        let panned = bounds(&mut h).0;
        assert!((panned.center() - zoomed.center() - delta).length() < 0.1);
        assert!((panned.width() - zoomed.width()).abs() < 0.1);
        let before = h.app.current().session.document().clone();
        h.click_label("Blueprint");
        let output = h.render(vec![]);
        assert!(
            output
                .shapes
                .iter()
                .any(|s| matches!(&s.shape,egui::Shape::Rect(r)
            if r.rect == panned && r.fill == egui::Color32::from_rgb(48,116,164)))
        );
        output.drop_without_applying_deltas();
        let session = &h.app.current().session;
        assert_eq!(session.document(), &before);
        let after = render_page(
            session.document(),
            session.revision(),
            sheet.book,
            sheet.page,
            &evaluation,
        )
        .unwrap();
        assert_eq!(
            render_pdf(&[after], "Fitted drawing"),
            render_pdf(std::slice::from_ref(&rendered), "Fitted drawing")
        );
        h.click_label("Light");
        assert_eq!(bounds(&mut h).0, panned);
        h.click_label("Fit sheet");
        assert_eq!(check_fit(&mut h), fitted);
        assert_eq!(h.revision(), revision);
    }
}

#[test]
fn common_toolbar_builds_native_views_and_annotations_before_changing_the_sheet() {
    use crate::drawings::DrawingTool;
    use multicad_core::drawings::{
        AnnotationKind, PaperSize, VectorRole, ViewEvaluation, ViewKind, ViewSource,
    };

    let (mut h, block) = native_drawing_sheet();
    assert!(saved_drawing(&h).views.is_empty());
    let model_view = toolbar_caption(&mut h, "Add model view");
    let detail = toolbar_caption(&mut h, "Detail view");
    let note = toolbar_caption(&mut h, "Text note");
    let setup = toolbar_caption(&mut h, "Page setup");
    assert!(setup.center().x > model_view.center().x);
    assert!(setup.center().x > detail.center().x);
    assert!(setup.center().x > note.center().x);
    let project = h.app.current();
    assert!(
        !project
            .drawings
            .enabled(DrawingTool::Detail, &project.session)
    );
    let revision = h.revision();
    let error = h
        .app
        .invoke(Command::Drawing(DrawingTool::Detail), &[], Channel::Ui)
        .unwrap_err();
    assert!(error.contains("Select a model view"), "{error}");
    assert_eq!(h.revision(), revision);

    h.click_label("Add model view");
    h.until("a native model view ready for paper placement", |app| {
        app.current()
            .drawings
            .next_step_hint()
            .is_some_and(|hint| hint.starts_with("Click the sheet to place the front view"))
    });
    let placement = h.app.current().drawings.sheet_point([105., 90.]).unwrap();
    h.click_at(placement);
    h.until("the placed model projection", |app| {
        !app.current().drawings.view_placement_active()
    });
    let projection = saved_drawing(&h).views.remove(0);
    assert_eq!(projection.kind, ViewKind::Projection);
    assert_eq!(
        projection.source,
        ViewSource::Model {
            entities: vec![block]
        }
    );

    let project = h.app.current();
    assert!(
        project
            .drawings
            .enabled(DrawingTool::Detail, &project.session)
    );
    h.click_label("Detail view");
    wait_and_apply_page(&mut h);
    let page = saved_drawing(&h);
    assert_eq!(page.views.len(), 2);
    let detail = &page.views[1];
    assert!(matches!(detail.kind, ViewKind::Detail { .. }));
    assert_eq!(detail.source, projection.source);
    assert_eq!(detail.frame, projection.frame);
    let evaluated =
        native_drawing_evaluation(h.app.current().session.document(), h.revision()).unwrap();
    assert!(matches!(
        evaluated.views.get(&detail.id),
        Some(ViewEvaluation::Ready { vectors, .. })
            if vectors.iter().any(|vector| vector.role == VectorRole::Visible)
    ));

    h.click_label("Text note");
    h.frame(vec![]);
    assert!(h.ctx.text_edit_focused());
    let message = "Deburr the marked edge";
    h.frame(vec![egui::Event::Text(message.into())]);
    let location = h.app.current().drawings.sheet_point([35., 35.]).unwrap();
    h.click_at(location);
    h.click_label("Add note");
    wait_and_apply_page(&mut h);
    let page = saved_drawing(&h);
    assert_eq!(page.notes.len(), 1);
    assert_eq!(page.notes[0].text, message);

    h.click_label("Leader");
    wait_and_apply_page(&mut h);
    h.click_label("Sheet dimension");
    let revision = h.revision();
    for point in [[32., 142.], [62., 142.]] {
        click_paper(&mut h, point);
    }
    assert_eq!(h.revision(), revision);
    click_paper(&mut h, [46., 160.]);
    assert_eq!(h.revision(), revision + 1);
    h.click_label("Table");
    wait_and_apply_page(&mut h);
    let page = saved_drawing(&h);
    assert!(
        matches!(page.annotations.as_slice(), [leader, dimension, table] if
        matches!(leader.kind, AnnotationKind::Leader { .. })
        && matches!(dimension.kind, AnnotationKind::DraftDimension { paper_space: true, .. })
        && matches!(table.kind, AnnotationKind::Table { schedule: None, .. }))
    );

    h.click_label(&projection.name);
    h.click_label("Schedule table");
    assert!(h.texts().iter().any(|text| text == "Place on page"));
    let revision = h.revision();
    h.click_label("Close");
    assert_eq!(h.revision(), revision);
    assert!(!h.app.current().drawings.dirty());

    h.click_label("Page setup");
    let (_, settings, enabled) = sheet_widget(&mut h, "Paper size", false);
    assert!(enabled);
    h.click_at(settings.center());
    h.click_label("A3");
    wait_and_apply_page(&mut h);
    let resized = saved_drawing(&h);
    assert_eq!(resized.settings.paper, PaperSize::A3);
    assert_eq!(resized.views, page.views);
    assert_eq!(resized.notes, page.notes);
    assert_eq!(resized.annotations, page.annotations);
}

#[test]
fn sheet_settings_edit_new_and_saved_pages_with_a_reachable_apply() {
    use multicad_core::drawings::{self, Orientation, PaperSize, Projection, Scale};
    use multicad_core::project_file;

    let bytes = include_bytes!("../../../../examples/front-panel.tcd");
    let fixture = project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project;
    for size in [egui::vec2(1360., 860.), egui::vec2(1024., 600.)] {
        for saved in [false, true] {
            let source = if saved {
                fixture.document.clone()
            } else {
                Document::new("Drawing settings").unwrap()
            };
            let mut h = Harness::with_size(source, size);
            h.app.current_mut().resources = if saved {
                fixture.resources.clone()
            } else {
                Default::default()
            };
            h.app
                .invoke(Command::Mode(Mode::Drawings), &[], Channel::Ui)
                .unwrap();
            let narrow = size.x == 1024.;
            if narrow {
                h.ctx.data_mut(|data| {
                    data.insert_persisted(
                        egui::Id::new("drawing-inspector"),
                        egui::PanelState {
                            outer_rect: egui::Rect::from_min_max(
                                egui::pos2(size.x - 180., 0.),
                                size.to_pos2(),
                            ),
                        },
                    )
                });
            }
            h.frame(vec![]);
            if !saved {
                h.click_label("New drawing");
            } else {
                h.click_label("FP-101 · Front panel: assembled views");
            }
            h.frame(vec![]);
            let page_ref = h.app.current().drawings.selected_page().unwrap();
            let before = drawings::read(h.app.current().session.document(), page_ref.book)
                .unwrap()
                .pages
                .into_iter()
                .find(|p| p.id == page_ref.page)
                .unwrap();
            assert_eq!(
                before.settings.paper,
                if saved { PaperSize::A3 } else { PaperSize::A4 }
            );
            if saved {
                assert_eq!(before.number, "FP-101");
            }
            let revision = h.revision();

            for label in ["Paper size", "Orientation", "Projection"] {
                assert!(sheet_widget(&mut h, label, false).2);
            }
            for (label, value) in [
                ("Paper size", "A2"),
                ("Orientation", "Portrait"),
                ("Projection", "Third angle"),
            ] {
                let control = sheet_widget(&mut h, label, false).1;
                h.click_at(control.center());
                h.click_label(value);
            }
            assert!(
                h.texts()
                    .iter()
                    .any(|text| text == "A2 · 420 × 594 mm · Portrait")
            );
            let paper = sheet_widget(&mut h, "Paper size", false).1;
            h.click_at(paper.center());
            h.click_label("Custom");
            let custom_width = if saved { "440" } else { "240" };
            let custom_height = if saved { "625" } else { "340" };
            for (label, value) in [
                ("Custom width", custom_width),
                ("Custom height", custom_height),
                ("Paper length", "2"),
                ("Model length", "3"),
            ] {
                let (_, rect, _) = sheet_widget(&mut h, label, false);
                let out = h.render(vec![]);
                assert!(out.shapes.iter().any(|paint| matches!(&paint.shape, egui::Shape::Text(text) if text.galley.text() == "mm" && rect.contains_rect(text.visual_bounding_rect()) && paint.clip_rect.expand(1.).contains_rect(text.visual_bounding_rect()))), "{label} unit at {size:?}");
                out.drop_without_applying_deltas();
                h.type_into_field(label, value);
            }
            let paper = sheet_widget(&mut h, "Paper size", false).1;
            h.click_at(paper.center());
            h.click_label("Custom");
            assert!(
                h.texts().iter().any(|text| text
                    == &format!("Custom · {custom_width} × {custom_height} mm · Portrait"))
            );

            sheet_widget(&mut h, "Printable margin", false);
            h.type_into_field("Printable margin", "230");
            assert!(
                h.texts()
                    .iter()
                    .any(|text| text.contains("or less for this paper"))
            );
            let apply = if narrow { "Apply" } else { "Apply page" };
            let discard = if narrow { "Discard" } else { "Discard edits" };
            let (_, apply_rect, enabled) = sheet_widget(&mut h, apply, true);
            assert!(!enabled);
            let (_, discard_rect, enabled) = sheet_widget(&mut h, discard, true);
            assert!(enabled);
            h.click_at(apply_rect.center());
            assert_eq!(h.revision(), revision);
            h.type_into_field("Printable margin", "12");
            assert_eq!(sheet_widget(&mut h, apply, true).1, apply_rect);
            assert_eq!(sheet_widget(&mut h, discard, true).1, discard_rect);
            assert!(
                h.texts()
                    .iter()
                    .all(|text| !text.contains("or less for this paper"))
            );

            let (_, page_number, _) = sheet_widget(&mut h, "Page number", false);
            h.click_at(page_number.center());
            for pressed in [true, false] {
                h.frame(vec![egui::Event::Key {
                    key: egui::Key::Tab,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: egui::Modifiers::SHIFT,
                }]);
            }
            let (help_id, help_rect, _) = sheet_widget(&mut h, "Drawing information help", true);
            let out = h.render(vec![]);
            assert_eq!(
                out.platform_output.accesskit_update.as_ref().unwrap().focus,
                help_id
            );
            out.drop_without_applying_deltas();
            assert!(
                h.texts()
                    .iter()
                    .any(|text| text.starts_with("Project and title can wrap in the title block"))
            );
            h.key(egui::Key::Escape);
            h.click_at(help_rect.center());
            h.frame(vec![]);
            assert!(
                h.texts()
                    .iter()
                    .any(|text| text.starts_with("Project and title can wrap in the title block"))
            );
            h.key(egui::Key::Escape);
            sheet_widget(&mut h, "Title", false);
            h.type_into_field("Title", "Updated panel drawing");
            assert_eq!(h.revision(), revision);
            assert_eq!(sheet_widget(&mut h, apply, true).1, apply_rect);
            assert_eq!(sheet_widget(&mut h, discard, true).1, discard_rect);
            assert!(sheet_widget(&mut h, apply, true).2);
            let out = h.render(vec![]);
            assert!(out.shapes.iter().any(|paint| matches!(&paint.shape, egui::Shape::Text(text) if text.galley.text().contains("one undoable edit") && paint.clip_rect.expand(1.).contains_rect(text.visual_bounding_rect()))), "the Apply consequence is legible at {size:?}");
            out.drop_without_applying_deltas();
            h.click_at(apply_rect.center());
            assert_eq!(h.revision(), revision + 1);

            let project = &h.app.current();
            let document = project.session.document();
            let saved_page = drawings::read(document, page_ref.book)
                .unwrap()
                .pages
                .into_iter()
                .find(|p| p.id == page_ref.page)
                .unwrap();
            assert_eq!(
                saved_page.settings.paper,
                PaperSize::Custom {
                    width_mm: custom_width.parse().unwrap(),
                    height_mm: custom_height.parse().unwrap()
                }
            );
            assert_eq!(saved_page.settings.orientation, Orientation::Portrait);
            assert_eq!(saved_page.settings.projection, Projection::ThirdAngle);
            assert_eq!(
                saved_page.settings.scale,
                Scale {
                    numerator: 2,
                    denominator: 3
                }
            );
            assert_eq!(saved_page.settings.margin_mm, 12.);
            assert_eq!(saved_page.info.title, "Updated panel drawing");
            assert_eq!(saved_page.views, before.views);
            assert_eq!(saved_page.info.author, before.info.author);
            let mut buffer = Vec::new();
            project_file::write(
                &project_file::ProjectFile {
                    document: document.clone(),
                    resources: project.resources.clone(),
                    recovery: None,
                },
                &mut buffer,
                Default::default(),
            )
            .unwrap();
            let reopened = project_file::read(
                &mut buffer.as_slice(),
                Default::default(),
                &project_file::supported_capabilities(),
            )
            .unwrap();
            assert!(
                drawings::read(&reopened.project.document, page_ref.book)
                    .unwrap()
                    .pages
                    .contains(&saved_page)
            );
        }
    }
}

fn sheet_widget(
    h: &mut Harness,
    name: &str,
    action: bool,
) -> (egui::accesskit::NodeId, egui::Rect, bool) {
    let role = egui::accesskit::Role::Label;
    for _ in 0..16 {
        let out = h.render(vec![]);
        let inspector = egui::PanelState::load(&h.ctx, egui::Id::new("drawing-inspector"))
            .unwrap()
            .outer_rect;
        let update = out.platform_output.accesskit_update.as_ref().unwrap();
        let caption = update
            .nodes
            .iter()
            .find(|(_, n)| n.role() == role && n.value() == Some(name))
            .map(|(id, _)| id);
        let widget = update.nodes.iter().find_map(|(id, n)| {
            let b = n.bounds()?;
            let rect = egui::Rect::from_min_max(
                egui::pos2(b.x0 as f32, b.y0 as f32),
                egui::pos2(b.x1 as f32, b.y1 as f32),
            );
            (rect.center().x > inspector.left()
                && if action {
                    n.label() == Some(name)
                } else {
                    caption.is_some_and(|id| n.labelled_by().contains(id))
                })
            .then_some((*id, rect, !n.is_disabled()))
        });
        let body_clip = out
            .shapes
            .iter()
            .map(|entry| entry.clip_rect)
            .filter(|clip| {
                clip.left() >= inspector.left()
                    && clip.right() <= inspector.right() + 1.
                    && clip.top() >= inspector.top() + 30.
                    && clip.height() > 80.
            })
            .max_by(|a, b| a.height().total_cmp(&b.height()));
        out.drop_without_applying_deltas();
        let body = if action {
            inspector.shrink(2.)
        } else {
            body_clip.unwrap_or_else(|| inspector.shrink(2.))
        };
        if let Some(widget) = widget
            && body.contains_rect(widget.1)
        {
            return widget;
        }
        let amount = if widget.is_some_and(|(_, rect, _)| rect.top() < body.top()) {
            90.
        } else {
            -90.
        };
        h.frame(vec![
            egui::Event::PointerMoved(body.center()),
            egui::Event::MouseWheel {
                phase: egui::TouchPhase::Move,
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0., amount),
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        for _ in 0..5 {
            h.frame(vec![]);
        }
    }
    panic!("{name} never became reachable in the sheet inspector")
}

#[test]
fn command_paper_model_references_measure_true_distance_on_scaled_view() {
    let (mut h, part) = native_drawing_sheet();
    scaled_dimension_view(&mut h, [0., 0., 1.], vec![part]);
    let revision = h.revision();
    let issue = |h: &mut Harness, line: &str| {
        h.app.submit_line(line.into());
        assert!(!h.app.message_error, "{line} {}", h.app.message);
    };
    issue(&mut h, "drawing-dimension");
    issue(&mut h, "paper references");
    let list = h.app.message.clone();
    let point = |pos: &str| {
        list.lines()
            .find(|line| line.contains("Point") && line.contains(pos))
            .unwrap_or_else(|| panic!("{list}"))
            .split_whitespace()
            .next()
            .unwrap()
    };
    h.app.submit_line("paper ref 0".into());
    assert!(h.app.message_error);
    for pos in ["[0.0, 0.0, 0.0]", "[60.0, 0.0, 0.0]"] {
        issue(&mut h, &format!("paper ref {}", point(pos)));
    }
    issue(&mut h, "paper 130 127");
    assert_eq!(h.revision(), revision + 1);
    evaluated_model_dimension(&h, 60.);
}

#[test]
fn hole_callout_uses_drilled_rim_in_scaled_view() {
    use multicad_core::{
        drawings,
        model::{self, length},
    };
    let (mut session, [panel]) = super::frame_tests::wood_joint_panels(
        18.,
        [("Plate", model::PanelPlane::Xy, [0.; 3], 100., 75.)],
    );
    let op = model::prepare_machining(
        &session,
        session.revision(),
        Actor::local(Channel::Ui),
        "Bore",
        &model::MachiningDefinition {
            generated_by: None,
            face: model::MachiningFace::Top,
            targets: vec![panel],
            suppressed: false,
            kind: model::MachiningKind::Drill {
                holes: vec![[50., 40.].map(length)],
                diameter: length(20.),
                depth: Some(length(12.)),
            },
        },
    )
    .unwrap();
    session.commit(op.model.prepared).unwrap();
    let mut h = Harness::with_size(session.document().clone(), egui::vec2(1360., 860.));
    h.app.set_drawing_backends(std::sync::Arc::new(|| {
        Box::new(NativeDrawingFixture::default())
    }));
    h.ctx.all_styles_mut(|style| style.animation_time = 0.);
    h.click_label("Drawings");
    h.click_label("New drawing");
    let view = scaled_dimension_view(&mut h, [0., 1., 0.], vec![panel]);
    let rim = view.paper_point(drawings::view_coordinates(&view, [60., 40., 18.]));
    h.click_label("Model dimension");
    let before = h.revision();
    click_paper(&mut h, rim);
    h.click_label("Hole callout");
    assert!(h.texts().iter().any(|label| label == "Ø20 12 DEEP"));
    assert_eq!(h.revision(), before);
    click_paper(&mut h, [171., 69.]);
    let annotation = evaluated_model_dimension(&h, 20.);
    assert_eq!(h.revision(), before + 1);
    assert!(
        matches!(annotation.kind,drawings::AnnotationKind::Dimension{measure,..} if matches!(measure.as_ref(),drawings::DimensionMeasure::HoleCallout{..}))
    );

    // Invalidate only the feature identity. Even an identical rim must not
    // silently discharge a detached callout.
    let mut page = saved_drawing(&h);
    let drawings::AnnotationKind::Dimension { measure, .. } = &mut page.annotations[0].kind else {
        unreachable!()
    };
    let drawings::DimensionMeasure::HoleCallout { feature, .. } = measure.as_mut() else {
        unreachable!()
    };
    *feature = EntityId::new();
    let book = h.app.current().drawings.selected_page().unwrap().book;
    let s = &mut h.app.current_mut().session;
    s.commit(
        drawings::prepare(
            s,
            s.revision(),
            Actor::local(Channel::Ui),
            book,
            drawings::PageAction::Replace(page),
        )
        .unwrap(),
    )
    .unwrap();
    h.frame(vec![]);
    wait_for_dimension_view(&mut h);
    h.click_label("Dimension 1");
    h.click_label("Reattach callout");
    h.frame(vec![]);
    assert!(
        h.texts().iter().any(|label| label == "Pick a hole rim"),
        "{:?}",
        h.texts()
    );
    click_paper(&mut h, rim);
    assert!(
        h.texts().iter().any(|label| label == "Ø20 12 DEEP"),
        "{:?}",
        h.texts()
    );
    click_paper(&mut h, [171., 69.]);
    assert_eq!(evaluated_model_dimension(&h, 20.).id, annotation.id);
    assert_eq!(saved_drawing(&h).annotations.len(), 1);
}
