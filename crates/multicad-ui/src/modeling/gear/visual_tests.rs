//! CAD-394 gear diagrams: every family is drawn as itself and its callouts
//! edit the same staged recipe fields.
use super::*;
use multicad_core::commands::Session;

fn session() -> Session {
    Session::new(Document::new("Gear diagrams").unwrap()).unwrap()
}

fn panel(s: &Session) -> GearPanel {
    GearPanel::new(
        GearRequest::new(
            "Diagram gear",
            multicad_core::model::GearParameters::default(),
        ),
        s.parameters().clone(),
        false,
    )
    .unwrap()
}

fn schematic(p: &GearPanel, paired: bool) -> diagram::Diagram {
    p.schematic(paired)
}

#[test]
fn every_supported_family_draws_its_own_diagram_with_only_visible_callouts() {
    let s = session();
    let mut seen = vec![];
    for family in GearFamily::ALL.into_iter().filter(|f| f.supported()) {
        let mut p = panel(&s);
        p.select_family(family);
        let d = schematic(&p, false);
        let fields: Vec<Key> = p.linked_fields(false).into_iter().map(|(k, _)| k).collect();
        assert!(d.callouts.len() >= 3, "{family:?} dimensions its recipe");
        for key in d.keys() {
            assert!(fields.contains(&key));
        }
        assert!(
            d.keys().contains(&visual::FIELDS[0]),
            "{family:?} names its pitch input"
        );
        assert!(
            !seen.contains(&d),
            "{family:?} reuses another family's drawing"
        );
        seen.push(d);
        // A pair hides the per-member mate inputs, and their callouts.
        let paired = schematic(&p, true);
        for key in [visual::WORM_MATE, visual::BEVEL_MATE] {
            assert!(!paired.keys().contains(&key));
        }
    }
    let mut p = panel(&s);
    p.select_family(GearFamily::Helical);
    let right = schematic(&p, false);
    assert!(
        right.keys().contains(&visual::FIELDS[4]),
        "helix angle is dimensioned"
    );
    p.hand = GearHand::Left;
    assert_ne!(schematic(&p, false), right, "hand changes the tooth traces");
    p.select_family(GearFamily::DoubleHelical);
    assert!(
        schematic(&p, false).keys().contains(&visual::FIELDS[5]),
        "center gap"
    );
    p.select_family(GearFamily::Spur);
    let spur = schematic(&p, false);
    assert!(
        !spur.keys().contains(&visual::FIELDS[4]),
        "spur has no helix"
    );
    p.select_pitch_input(GearPitchInput::DiametralPitch);
    let dp = schematic(&p, false);
    let label = |d: &diagram::Diagram| {
        d.callouts
            .iter()
            .find(|c| c.key == visual::FIELDS[0])
            .unwrap()
            .name
            .clone()
    };
    assert_eq!(label(&spur), "Module");
    assert_eq!(label(&dp), "Diametral pitch");
}

struct Painted {
    texts: Vec<(String, egui::Rect)>,
    shapes: Vec<egui::epaint::ClippedShape>,
    buttons: Vec<(String, egui::Rect)>,
}
fn frame(
    ctx: &egui::Context,
    p: &mut GearPanel,
    s: &Session,
    width: f32,
    events: Vec<egui::Event>,
) -> Painted {
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(width, 3600.),
            )),
            focused: true,
            events,
            ..Default::default()
        },
        |ui| {
            let _ = p.show(ui, s.document(), true, PreviewState::Idle);
        },
    );
    let texts = output
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Text(t) => Some((
                t.galley.text().to_owned(),
                egui::Rect::from_min_size(t.pos, t.galley.size()),
            )),
            _ => None,
        })
        .collect();
    let buttons = output
        .platform_output
        .accesskit_update
        .iter()
        .flat_map(|update| &update.nodes)
        .filter_map(|(_, node)| {
            use egui::accesskit::{Action, Role};
            if node.role() != Role::Button
                || node.is_disabled()
                || !node.supports_action(Action::Focus)
                || !node.supports_action(Action::Click)
            {
                return None;
            }
            let bounds = node.bounds()?;
            Some((
                node.label()?.to_owned(),
                egui::Rect::from_min_max(
                    egui::pos2(bounds.x0 as f32, bounds.y0 as f32),
                    egui::pos2(bounds.x1 as f32, bounds.y1 as f32),
                ),
            ))
        })
        .collect();
    let shapes = std::mem::take(&mut output.shapes);
    output.drop_without_applying_deltas();
    Painted {
        texts,
        shapes,
        buttons,
    }
}
fn click(pos: egui::Pos2) -> Vec<egui::Event> {
    [true, false]
        .into_iter()
        .flat_map(|pressed| {
            [
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                },
            ]
        })
        .collect()
}
fn find(p: &Painted, prefix: &str) -> Option<egui::Rect> {
    p.texts
        .iter()
        .find(|(t, _)| t.starts_with(prefix))
        .map(|(_, r)| *r)
}

#[derive(PartialEq, Eq)]
enum ThumbnailMark {
    Path(Vec<[i32; 2]>, bool),
    Circle([i32; 2], i32),
}

fn painted_thumbnail(painted: &Painted, thumbnail: egui::Rect) -> Vec<ThumbnailMark> {
    let eighth_points = |value: f32| (value * 8.).round() as i32;
    let local = |point: egui::Pos2| {
        let delta = point - thumbnail.min;
        [eighth_points(delta.x), eighth_points(delta.y)]
    };
    painted
        .shapes
        .iter()
        .filter(|clipped| {
            clipped.clip_rect.min.distance(thumbnail.min) < 0.75
                && clipped.clip_rect.max.distance(thumbnail.max) < 0.75
                && clipped
                    .clip_rect
                    .contains_rect(clipped.shape.visual_bounding_rect())
        })
        .filter_map(|clipped| match &clipped.shape {
            egui::Shape::Circle(circle) => Some(ThumbnailMark::Circle(
                local(circle.center),
                eighth_points(circle.radius),
            )),
            egui::Shape::LineSegment { points, .. } => {
                Some(ThumbnailMark::Path(points.map(local).into(), false))
            }
            egui::Shape::Path(path) => Some(ThumbnailMark::Path(
                path.points.iter().copied().map(local).collect(),
                path.closed,
            )),
            _ => None,
        })
        .collect()
}

fn visible_family_thumbnail(
    popup: &Painted,
    label: &str,
    width: f32,
) -> Option<(Vec<ThumbnailMark>, egui::Pos2)> {
    let (_, row) = popup.buttons.iter().find(|(name, _)| name == label)?;
    let text_is_visible = popup.shapes.iter().any(|clipped| {
        if let egui::Shape::Text(text) = &clipped.shape
            && text.galley.text() == label
        {
            let rect = egui::Rect::from_min_size(text.pos, text.galley.size());
            row.contains_rect(rect) && clipped.clip_rect.contains_rect(rect)
        } else {
            false
        }
    });
    let thumbnail = egui::Rect::from_center_size(
        egui::pos2(row.left() + 6. + 33., row.center().y),
        egui::vec2(66., 44.),
    );
    if !text_is_visible || thumbnail.left() < 0. || thumbnail.right() > width {
        return None;
    }
    let signature = painted_thumbnail(popup, thumbnail);
    (!signature.is_empty()).then_some((signature, thumbnail.center()))
}

fn scroll_family_popup(
    ctx: &egui::Context,
    p: &mut GearPanel,
    s: &Session,
    width: f32,
    at: egui::Pos2,
    delta: f32,
) -> Painted {
    frame(
        ctx,
        p,
        s,
        width,
        vec![
            egui::Event::PointerMoved(at),
            egui::Event::MouseWheel {
                phase: egui::TouchPhase::Move,
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0., delta),
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    for _ in 0..12 {
        frame(ctx, p, s, width, vec![]);
    }
    frame(ctx, p, s, width, vec![])
}

#[test]
fn family_popup_paints_eight_distinct_choices_and_keeps_helical_details_linked() {
    let s = session();
    for width in [220., 460.] {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut p = panel(&s);
        frame(&ctx, &mut p, &s, width, vec![]);
        let closed = frame(&ctx, &mut p, &s, width, vec![]);
        let spur = closed
            .texts
            .iter()
            .find(|(text, _)| text == "Spur")
            .unwrap()
            .1;
        assert!(find(&closed, "∠ Helix").is_none());
        frame(&ctx, &mut p, &s, width, click(spur.center()));
        frame(&ctx, &mut p, &s, width, vec![]);
        let mut popup = frame(&ctx, &mut p, &s, width, vec![]);

        let mut art = vec![];
        let (_, mut pointer) = visible_family_thumbnail(&popup, "Spur", width)
            .expect("the first family row and thumbnail are visible");
        for family in GearFamily::ALL {
            let label = family.label();
            let previous_row = popup
                .buttons
                .iter()
                .find(|(name, _)| name == label)
                .map(|(_, row)| *row);
            let (signature, at) = if let Some(visible) =
                visible_family_thumbnail(&popup, label, width)
            {
                visible
            } else {
                popup = scroll_family_popup(&ctx, &mut p, &s, width, pointer, -360.);
                let visible = visible_family_thumbnail(&popup, label, width).unwrap_or_else(|| {
                    let row = popup.buttons.iter().find(|(name, _)| name == label).map(|(_, row)| *row);
                    let clips = popup.shapes.iter().filter_map(|shape| {
                        row.filter(|row| row.intersects(shape.clip_rect) && shape.clip_rect.width() <= 67.)
                            .map(|_| shape.clip_rect)
                    }).collect::<Vec<_>>();
                    panic!("missing visible label or painted artwork for {label:?} at {width} points after scrolling: row {row:?}, artwork clips {clips:?}");
                });
                if let Some(previous_row) = previous_row {
                    assert!(
                        visible.1.y < previous_row.center().y,
                        "the clipped row must move into view"
                    );
                }
                visible
            };
            assert!(
                !art.contains(&signature),
                "{label:?} repeats another thumbnail"
            );
            art.push(signature);
            pointer = at;
        }
        assert_eq!(art.len(), 8);

        if visible_family_thumbnail(&popup, "Helical", width).is_none() {
            popup = scroll_family_popup(&ctx, &mut p, &s, width, pointer, 360.);
        }
        let (_, helical) = visible_family_thumbnail(&popup, "Helical", width)
            .expect("the Helical thumbnail is in view before choosing it");
        frame(&ctx, &mut p, &s, width, click(helical));
        assert_eq!(p.family, GearFamily::Helical);
        frame(&ctx, &mut p, &s, width, vec![]);
        let selected = frame(&ctx, &mut p, &s, width, vec![]);
        assert!(
            !selected
                .buttons
                .iter()
                .any(|(label, _)| label == "Worm gearing")
        );
        assert!(
            selected
                .texts
                .iter()
                .any(|(label, _)| label == "Helix angle")
        );
        let helix = find(&selected, "∠ Helix ").expect("linked Helix diagram callout");
        frame(&ctx, &mut p, &s, width, click(helix.center()));
        frame(&ctx, &mut p, &s, width, vec![]);
        frame(
            &ctx,
            &mut p,
            &s,
            width,
            diagram::harness::replace_text("22"),
        );
        let edited = frame(&ctx, &mut p, &s, width, vec![egui::Event::PointerGone]);
        assert_eq!(p.link.active(), Some(visual::FIELDS[4]));
        assert_eq!(p.fields[4].text, "22");
        assert_eq!(
            p.request(s.document(), true)
                .unwrap()
                .parameters
                .helix_angle,
            angle(22.)
        );
        let highlight = ctx.global_style().visuals.selection.stroke.color;
        assert!(
            edited.shapes.iter().any(|clipped| {
                matches!(&clipped.shape, egui::Shape::Text(text)
                if text.galley.text() == "∠ Helix 22°" && text.fallback_color == highlight)
            }),
            "the focused Helix angle is emphasized on the diagram at {width} points"
        );
    }
}

#[test]
fn family_tiles_and_face_width_callout_edit_the_staged_recipe() {
    let s = session();
    for width in [220., 460.] {
        let ctx = egui::Context::default();
        let mut p = panel(&s);
        frame(&ctx, &mut p, &s, width, vec![]);
        let painted = frame(&ctx, &mut p, &s, width, vec![]);
        let reveal = find(&painted, "Browse gear family diagrams").expect("family diagrams");
        frame(&ctx, &mut p, &s, width, click(reveal.center()));
        for _ in 0..10 {
            frame(&ctx, &mut p, &s, width, vec![]);
        }
        let painted = frame(&ctx, &mut p, &s, width, vec![]);
        let helical = find(&painted, "Helical").expect("helical tile");
        frame(&ctx, &mut p, &s, width, click(helical.center()));
        assert_eq!(p.family, GearFamily::Helical);
        frame(&ctx, &mut p, &s, width, vec![]);
        let painted = frame(&ctx, &mut p, &s, width, vec![]);
        assert!(
            find(&painted, "∠ Helix").is_some(),
            "diagram follows the family"
        );
        let face = find(&painted, "Face width ").expect("face callout");
        assert!(
            face.left() >= 0. && face.right() <= width,
            "unclipped at {width}"
        );
        frame(&ctx, &mut p, &s, width, click(face.center()));
        frame(&ctx, &mut p, &s, width, vec![]);
        frame(
            &ctx,
            &mut p,
            &s,
            width,
            vec![
                egui::Event::Key {
                    key: egui::Key::A,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::COMMAND,
                },
                egui::Event::Text("13".into()),
            ],
        );
        assert_eq!(p.fields[3].text, "13");
        let painted = frame(&ctx, &mut p, &s, width, vec![]);
        assert!(find(&painted, "Face width 13 mm").is_some());
    }
}

#[test]
fn tolerances_are_collapsed_retained_and_revealed_by_validation() {
    let s = session();
    let ctx = egui::Context::default();
    let mut p = panel(&s);
    p.fields[7].set_literal(0.04, "mm");
    let request = p.request(s.document(), true).unwrap();
    frame(&ctx, &mut p, &s, 360., vec![]);
    let painted = frame(&ctx, &mut p, &s, 360., vec![]);
    assert!(find(&painted, "Design backlash per gear").is_none());
    assert!(find(&painted, "Backlash, clearance and root · backlash 0.04 mm").is_some());
    assert_eq!(p.request(s.document(), true).unwrap(), request);
    p.fields[9].text = "=".into();
    // A revealed group animates open over a few frames.
    for _ in 0..10 {
        frame(&ctx, &mut p, &s, 360., vec![]);
    }
    let painted = frame(&ctx, &mut p, &s, 360., vec![]);
    assert_eq!(p.link.invalid, Some(visual::FIELDS[9]));
    assert!(find(&painted, "Root fillet / module").is_some());
}
