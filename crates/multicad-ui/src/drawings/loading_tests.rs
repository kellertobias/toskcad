use super::*;
use multicad_core::drawings::{DrawingEvaluation, Orientation, PaperSize};

#[test]
fn paper_dimensions_and_orientation_are_known_before_native_geometry() {
    let mut page = drawings::Page::new("1");
    page.settings.paper = PaperSize::A3;
    page.settings.orientation = Orientation::Landscape;
    assert_eq!(loading::paper_label(&page), "A3 · 420 × 297 mm · Landscape");
    page.settings.paper = PaperSize::Custom {
        width_mm: 123.25,
        height_mm: 210.5,
    };
    page.settings.orientation = Orientation::Portrait;
    assert_eq!(
        loading::paper_label(&page),
        "Custom · 123.25 × 210.5 mm · Portrait"
    );
}

#[test]
fn indeterminate_bar_keeps_moving_during_a_long_generation_without_claiming_a_percentage() {
    let track = egui::Rect::from_min_size(egui::pos2(20., 10.), egui::vec2(280., 5.));
    let frames: Vec<_> = [0., 0.85, 1.7, 21., 85.]
        .map(|t| loading::marquee_rect(track, t))
        .into();
    for frame in &frames {
        assert!(track.contains_rect(*frame));
        assert!((frame.width() - 70.).abs() < 0.0001);
    }
    assert_ne!(frames[0].left(), frames[1].left());
    assert_ne!(frames[3].left(), frames[4].left());
}

fn sheet_text(
    page: &drawings::Page,
    evaluation: Option<&DrawingEvaluation>,
    state: loading::PreviewState<'_>,
) -> String {
    let ctx = egui::Context::default();
    let mut text = String::new();
    for _ in 0..3 {
        let output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1100., 720.),
                )),
                time: Some(21.),
                ..Default::default()
            },
            |ui| {
                canvas::show(
                    ui,
                    &mut canvas::SheetView::default(),
                    page,
                    1,
                    1,
                    evaluation,
                    None,
                    None,
                    None,
                    false,
                    None,
                    None,
                    state,
                );
            },
        );
        text.clear();
        for shape in &output.shapes {
            if let egui::epaint::Shape::Text(t) = &shape.shape {
                text.push_str(t.galley.text());
                text.push('\n');
            }
        }
        output.drop_without_applying_deltas();
    }
    text
}

#[test]
fn a_pending_sheet_shows_its_frame_title_block_and_named_slots_and_stops_loading_on_completion_or_failure()
 {
    let (mut editor, mut session, source) = tests::view_editor(false);
    editor
        .invoke(&mut session, DrawingTool::Projection, Channel::Ui)
        .unwrap();
    let page = editor.draft.as_mut().unwrap();
    page.settings.paper = PaperSize::A3;
    page.settings.orientation = Orientation::Landscape;
    page.info.title = "Workshop elevation".into();
    page.views[0].name = "Front elevation".into();
    page.views[0].source = drawings::ViewSource::Model {
        entities: vec![source],
    };
    let page = page.clone();
    let pending = sheet_text(&page, None, loading::PreviewState::Generating);
    for label in [
        "A3 · 420 × 297 mm",
        "Workshop elevation",
        "Front elevation",
        "View placeholder",
        "Generating drawing…",
        "Preparing 1 drawing view",
    ] {
        assert!(pending.contains(label), "Missing {label:?}: {pending}");
    }
    assert!(!pending.contains('%'));
    assert!(!pending.contains("Native preview pending"));
    assert_eq!(
        pending.matches("Front elevation").count(),
        1,
        "Pending captions must not collide with placeholder labels: {pending}"
    );
    tests::publish_editor(&mut editor, &session);
    assert!(editor.feed.result.is_some());
    assert!(!editor.feed.pending());
    let ready = sheet_text(
        &page,
        editor.feed.result.as_deref(),
        loading::PreviewState::Idle,
    );
    assert!(!ready.contains("Generating drawing"));
    assert!(!ready.contains("View placeholder"));
    let failed = sheet_text(
        &page,
        None,
        loading::PreviewState::Failed("Model could not be rebuilt"),
    );
    assert!(failed.contains("Drawing generation failed"));
    assert!(failed.contains("Model could not be rebuilt"));
    assert!(!failed.contains("Generating drawing"));
    assert!(failed.contains("Workshop elevation"));
}

#[test]
fn both_paper_themes_show_authored_colors_beneath_the_view_outline() {
    use drawings::{VectorCurve, VectorRole, ViewEvaluation};
    use egui::{Color32, Shape, epaint::ColorMode};

    let (mut editor, mut session, source) = tests::view_editor(false);
    editor
        .invoke(&mut session, DrawingTool::Projection, Channel::Ui)
        .unwrap();
    editor.draft.as_mut().unwrap().views[0].source = drawings::ViewSource::Model {
        entities: vec![source],
    };
    tests::publish_editor(&mut editor, &session);
    let page = editor.draft.as_ref().unwrap();
    let evaluation = std::sync::Arc::make_mut(editor.feed.result.as_mut().unwrap());
    let ViewEvaluation::Ready { vectors, .. } =
        evaluation.views.get_mut(&page.views[0].id).unwrap()
    else {
        panic!("Expected a ready projection");
    };
    let [a, b, c, d] = [[0., 0.], [8., 0.], [8., 8.], [0., 8.]];
    let mut pattern = vectors[0].clone();
    pattern.role = VectorRole::Hatch;
    pattern.color_rgb = Some([255, 0, 0]);
    pattern.curve = VectorCurve::Line { a, b: c };
    pattern.preview_mm = vec![a, c];
    vectors.push(pattern.clone());
    for points in [[a, b, c], [a, c, d]] {
        vectors.push(drawings::DrawingVector {
            color_rgb: Some([51, 102, 204]),
            curve: VectorCurve::HatchTriangle { points },
            preview_mm: points.to_vec(),
            ..pattern.clone()
        });
    }

    let mut camera = canvas::SheetView::default();
    for blueprint in [false, true] {
        camera.blueprint = blueprint;
        let ink = camera.palette().ink;
        let output = egui::Context::default().run_ui(Default::default(), |ui| {
            canvas::show(
                ui,
                &mut camera,
                page,
                1,
                1,
                Some(evaluation),
                None,
                None,
                None,
                false,
                None,
                None,
                loading::PreviewState::Idle,
            );
        });
        let is_line = |shape: &Shape, color| {
            matches!(shape, Shape::Path(path)
                if matches!(path.stroke.color, ColorMode::Solid(c) if c == color))
        };
        let blue = Color32::from_rgb(51, 102, 204);
        let layers = output
            .shapes
            .iter()
            .filter_map(|clip| match &clip.shape {
                Shape::Mesh(mesh)
                    if mesh.indices.len() == 6 && mesh.vertices.iter().all(|v| v.color == blue) =>
                {
                    Some("fill")
                }
                Shape::Vec(group) if group.iter().any(|s| is_line(s, Color32::RED)) => {
                    Some("hatch")
                }
                shape if is_line(shape, ink) => Some("outline"),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert!(
            layers.starts_with(&["fill", "hatch", "outline"]),
            "{layers:?}"
        );
        output.drop_without_applying_deltas();
    }
}

#[test]
fn placing_a_view_keeps_the_same_paper_transform_while_its_preview_refreshes() {
    let (mut editor, mut session, _) = tests::view_editor(false);
    editor
        .invoke(&mut session, DrawingTool::AddView, Channel::Ui)
        .unwrap();
    let page = editor.draft.as_ref().unwrap();
    let placement = editor.view_placement.as_ref().unwrap();

    for size in [egui::vec2(1200., 850.), egui::vec2(1024., 600.)] {
        let ctx = egui::Context::default();
        let mut camera = canvas::SheetView::default();
        let mut frame = |state| {
            let mut paper = None;
            ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                    ..Default::default()
                },
                |ui| {
                    paper = canvas::show(
                        ui,
                        &mut camera,
                        page,
                        1,
                        1,
                        None,
                        None,
                        None,
                        None,
                        false,
                        None,
                        Some(placement),
                        state,
                    )
                    .paper;
                },
            )
            .drop_without_applying_deltas();
            paper.unwrap()
        };

        frame(loading::PreviewState::Idle);
        let ready = frame(loading::PreviewState::Idle);
        assert_eq!(frame(loading::PreviewState::Generating), ready);
        assert_eq!(frame(loading::PreviewState::Failed("Preview error")), ready);
        assert_eq!(frame(loading::PreviewState::Idle), ready);
    }
}

#[test]
fn an_unavailable_provider_reports_failure_instead_of_an_endless_generation() {
    let mut feed = evaluation::DrawingFeed::default();
    feed.schedule_page(
        multicad_core::document::Document::new("Unavailable provider").unwrap(),
        0,
        0.,
        EntityId::new(),
        None,
    )
    .unwrap();
    assert!(feed.pending());
    assert!(feed.tick(0.));
    assert!(!feed.pending());
    assert_eq!(
        feed.error.as_deref(),
        Some("Native drawing provider is unavailable")
    );
    assert!(!feed.tick(1.));
}

#[test]
fn site_plan_text_uses_the_exported_left_baselines_and_wrap_positions() {
    use drawings::{
        Annotation, AnnotationKind, DrawingStamp, SourceLabel, TextNote, VectorCurve, VectorRole,
        ViewEvaluation,
        render::{Layer, render_page},
    };

    let (mut editor, mut session, source) = tests::view_editor(false);
    editor
        .invoke(&mut session, DrawingTool::Projection, Channel::Ui)
        .unwrap();
    let mut page = editor.draft.take().unwrap();
    page.info.title = "Planting and access plan".into();
    let view = &mut page.views[0];
    view.name = "Site plan".into();
    view.source = drawings::ViewSource::Model {
        entities: vec![source],
    };
    view.frame.u = [1., 0., 0.];
    view.frame.v = [0., 1., 0.];
    view.position_mm = [112., 100.];
    let view_id = view.id;
    page.notes.extend([
        TextNote {
            id: EntityId::new(),
            position_mm: [156., 50.],
            text: "North gate access".into(),
        },
        TextNote {
            id: EntityId::new(),
            position_mm: [256., 60.],
            text: "Protect existing oak and keep the path clear".into(),
        },
    ]);
    page.annotations.extend([
        Annotation {
            id: EntityId::new(),
            kind: AnnotationKind::Leader {
                points_mm: vec![[29., 116.], [39., 128.], [47., 128.]],
                text: "Existing path\nRetain concrete edge".into(),
            },
        },
        Annotation {
            id: EntityId::new(),
            kind: AnnotationKind::DraftDimension {
                a: [52., 117.],
                b: [57., 140.],
                offset_mm: 6.,
                precision: 1,
                paper_space: false,
            },
        },
    ]);
    let book = editor.book.unwrap();
    let prepared = drawings::prepare(
        &session,
        session.revision(),
        Actor::local(Channel::Ui),
        book,
        PageAction::Replace(page.clone()),
    )
    .unwrap();
    session.commit(prepared).unwrap();

    let corners = [[-40., -24.], [34., -24.], [34., 28.], [-40., 28.]];
    let vectors = (0..corners.len())
        .map(|index| {
            let a = corners[index];
            let b = corners[(index + 1) % corners.len()];
            drawings::DrawingVector {
                color_rgb: None,
                source,
                material_part: source,
                role: VectorRole::Visible,
                curve: VectorCurve::Line { a, b },
                preview_mm: vec![a, b],
                line_width_mm: 0.2,
            }
        })
        .collect();
    let document = session.document();
    let evaluation = DrawingEvaluation {
        stamp: DrawingStamp {
            document: document.id(),
            revision: session.revision(),
            source_hash: multicad_core::project_file::ContentHash::document(document).unwrap(),
        },
        views: [(
            view_id,
            ViewEvaluation::Ready {
                vectors,
                labels: vec![SourceLabel {
                    source,
                    at_mm: [-18., 16.],
                    text: "Existing oak\nRoot protection area".into(),
                }],
                warnings: vec![],
            },
        )]
        .into(),
        dimension_points: Default::default(),
        dimension_edges: Default::default(),
        annotations: Default::default(),
        model_weld_symbols: Default::default(),
    };

    let exported = render_page(document, session.revision(), book, page.id, &evaluation).unwrap();
    let expected = exported.texts.iter().filter(|text| {
        matches!(
            text.layer,
            Layer::Note | Layer::Leader | Layer::Dimension | Layer::ViewLabel
        )
    });
    let ctx = egui::Context::default();
    let mut paper = None;
    let output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1440., 980.),
            )),
            ..Default::default()
        },
        |ui| {
            paper = canvas::show(
                ui,
                &mut canvas::SheetView::default(),
                &page,
                1,
                1,
                Some(&evaluation),
                None,
                None,
                None,
                false,
                None,
                None,
                loading::PreviewState::Idle,
            )
            .paper;
        },
    );
    let (paper, scale) = paper.unwrap();
    let painted: Vec<_> = output
        .shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            egui::Shape::Text(text) => Some(text),
            _ => None,
        })
        .flat_map(|text| {
            text.galley.rows.iter().filter_map(|row| {
                let glyph = row.glyphs.first()?;
                let line: String = row.glyphs.iter().map(|glyph| glyph.chr).collect();
                let rotation = egui::emath::Rot2::from_angle(text.angle);
                let baseline = text.pos + rotation * (row.pos.to_vec2() + glyph.pos.to_vec2());
                Some((line, (baseline - paper.min) / scale, text.angle))
            })
        })
        .collect();
    output.drop_without_applying_deltas();

    for text in expected.clone() {
        let (_, baseline, angle) = painted
            .iter()
            .find(|(row, _, _)| row == &text.text)
            .unwrap_or_else(|| {
                panic!(
                    "The drawing canvas did not paint {:?} as one row",
                    text.text
                )
            });
        let want = egui::vec2(text.at[0] as f32, text.at[1] as f32);
        assert!(
            (*baseline - want).length() < 0.05,
            "{:?} was drawn at {baseline:?} mm but exported at {want:?} mm",
            text.text
        );
        assert!(
            (*angle - (text.angle_deg as f32).to_radians()).abs() < 1e-5,
            "{:?} rotated differently on screen and in the PDF",
            text.text
        );
    }

    let wrapped: Vec<_> = expected
        .clone()
        .filter(|text| text.layer == Layer::Note && text.at[0] == 256.)
        .collect();
    assert!(
        wrapped.len() >= 2,
        "the long note wraps at its authored left edge"
    );
    assert_eq!(wrapped[0].text, "Protect existing oak");
    assert!(wrapped.iter().all(|text| !text.text.starts_with(' ')));
}
