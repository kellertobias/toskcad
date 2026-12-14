use multicad_core::{
    commands::{Actor, Channel, Session},
    document::{Document, EntityId},
    drawings::{self, DrawingView, Page, PageAction, Scale, TextNote, ViewKind, ViewSource},
    exchange::PageRef,
    model::{self, PrimitiveParameters, PrimitiveRequest, length},
};
type Error = Box<dyn std::error::Error>;
pub fn fixture() -> Result<(Session, PageRef), Error> {
    let mut s = Session::new(Document::new("Drawing navigation review")?)?;
    let actor = Actor::local(Channel::Ui);
    let request = PrimitiveRequest::new(
        "Machined plate",
        PrimitiveParameters::Box {
            size: [length(60.), length(40.), length(8.)],
            frame: Default::default(),
        },
    );
    let prepared = model::prepare_primitive(&s, s.revision(), actor.clone(), &request)?;
    s.commit(prepared.prepared)?;
    let part = s
        .document()
        .entities()
        .find(|e| matches!(e.data, multicad_core::document::EntityData::Part { .. }))
        .unwrap()
        .id;
    let mut selected = None;
    for (name, sheets) in [
        (
            "Construction",
            vec![("A1", "Plate overview"), ("A2", "Plate manufacturing")],
        ),
        ("Hardware", vec![("H1", "Fastener schedule")]),
    ] {
        let mut book = None;
        for (number, title) in sheets {
            let mut page = Page::new(number);
            page.info.title = title.into();
            page.info.project = "CAD-226 production export".into();
            page.notes.push(TextNote {
                id: EntityId::new(),
                position_mm: [20., 20.],
                text: format!("{number}: {title} - native plate 60 x 40 x 8 mm"),
            });
            page.views.push(DrawingView {
                id: EntityId::new(),
                name: "Top projection".into(),
                source: ViewSource::Model {
                    entities: vec![part],
                },
                frame: multicad_core::references::ReferenceFrame {
                    origin_mm: [0.; 3],
                    u: [1., 0., 0.],
                    v: [0., 1., 0.],
                },
                kind: ViewKind::Projection,
                position_mm: [90., 90.],
                scale: Scale {
                    numerator: 1,
                    denominator: 1,
                },
                hidden_lines: false,
                tangent_edges: false,
                paper_chord_tolerance_mm: 0.05,
                guide: None,
                equipment_categories: None,
            });
            let page_id = page.id;
            if let Some(id) = book {
                let p =
                    drawings::prepare(&s, s.revision(), actor.clone(), id, PageAction::Add(page))?;
                s.commit(p)?;
            } else {
                let (id, p) =
                    drawings::prepare_create(&s, s.revision(), actor.clone(), name, Some(page))?;
                s.commit(p)?;
                book = Some(id);
                selected.get_or_insert(PageRef {
                    book: id,
                    page: page_id,
                });
            }
        }
    }
    Ok((s, selected.unwrap()))
}
