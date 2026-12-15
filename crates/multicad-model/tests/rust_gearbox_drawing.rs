//! CAD-729: native drawing of the saved, bored and joined gearbox, with no display mesh.
use multicad_core::{
    commands::{Actor, Channel, Session},
    document::EntityId,
    drawings::{
        self, DrawingVector, DrawingView, Page, Scale, VectorCurve, VectorRole, ViewEvaluation,
        ViewKind, ViewSource,
    },
    project_file,
    references::ReferenceFrame,
};
use multicad_model::{Compiler, GeometryBackend};
use std::f64::consts::FRAC_1_SQRT_2;

fn standard_page(parts: &[EntityId], hidden_lines: bool) -> Page {
    let mut page = Page::new("GB-101");
    let a = FRAC_1_SQRT_2;
    let b = 6f64.sqrt().recip();
    for (name, u, v, position_mm) in [
        ("Front", [1., 0., 0.], [0., 0., 1.], [70., 65.]),
        ("Top", [1., 0., 0.], [0., 1., 0.], [70., 145.]),
        ("Right", [0., 1., 0.], [0., 0., 1.], [205., 65.]),
        ("Iso", [a, -a, 0.], [b, b, 2. * b], [205., 145.]),
    ] {
        page.views.push(DrawingView {
            id: EntityId::new(),
            name: name.into(),
            source: ViewSource::Model {
                entities: parts.to_vec(),
            },
            frame: ReferenceFrame {
                origin_mm: [0.; 3],
                u,
                v,
            },
            kind: ViewKind::Projection,
            position_mm,
            scale: Scale {
                numerator: 1,
                denominator: 2,
            },
            hidden_lines,
            tangent_edges: false,
            paper_chord_tolerance_mm: 0.01,
            guide: None,
            equipment_categories: None,
        });
    }
    page
}

fn check_views(selection: &[&str], hidden: bool) {
    let document = project_file::read(
        &mut include_bytes!("fixtures/Gearbox.tcd").as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project
    .document;
    let part = |name: &str| document.entities().find(|e| e.name == name).unwrap().id;
    let [housing, gear, screw] = ["Housing", "Gear 1", "Hardware 1"].map(part);
    let parts: Vec<_> = selection.iter().map(|name| part(name)).collect();
    let page = standard_page(&parts, hidden);
    let mut session = Session::new(document).unwrap();
    let (book, edit) = drawings::prepare_create(
        &session,
        0,
        Actor::local(Channel::Ui),
        "Gearbox",
        Some(page.clone()),
    )
    .unwrap();
    session.commit(edit).unwrap();
    let doc = session.document();
    let rev = session.revision();
    let model = Compiler {
        omit_display: true,
        ..Default::default()
    }
    .compile_with_backend(doc, rev, GeometryBackend::Rust, None)
    .unwrap();
    let sheet = model.drawings(doc, rev, &Default::default()).unwrap();
    let [front, top, right, _iso] = [0, 1, 2, 3].map(|i: usize| {
        let view = &page.views[i];
        let ViewEvaluation::Ready { vectors, .. } = &sheet.views[&view.id] else {
            panic!("{selection:?} {}: {:?}", view.name, sheet.views[&view.id]);
        };
        assert!(
            vectors
                .iter()
                .any(|v| v.source == housing && v.role == VectorRole::Visible)
        );
        if !hidden {
            assert!(vectors.iter().all(|v| v.role != VectorRole::Hidden));
        }
        vectors
    });
    let has = |vectors: &[DrawingVector], source, role| {
        vectors.iter().any(|v| v.source == source && v.role == role)
    };
    // The unoccupied mounting hole retains its exact circular rim.
    assert!(top.iter().any(|v| v.source == housing
        && v.role == VectorRole::Visible
        && matches!(v.curve, VectorCurve::Ellipse { center: [x,y], major_mm, minor_mm, .. }
            if (x - 30.).abs() < 1e-6 && (y - 20.).abs() < 1e-6
            && (major_mm - 1.8).abs() < 1e-6 && (minor_mm - 1.8).abs() < 1e-6)));
    // No riser edge continues into the interior of the six millimetre base.
    for v in front.iter().filter(|v| v.source == housing) {
        if let VectorCurve::Line { a, b } = v.curve
            && (a[0] - b[0]).abs() < 1e-6
            && [40., 50.].iter().any(|x| (a[0].abs() - x).abs() < 1e-6)
        {
            assert!(a[1].min(b[1]) >= 6. - 1e-6, "spurious seam: {a:?} to {b:?}");
        }
    }
    if parts.contains(&gear) {
        // The entire gear sits behind the right riser, but above the plate in front.
        assert!(has(front, gear, VectorRole::Visible));
        assert!(has(top, gear, VectorRole::Visible));
        assert!(!has(right, gear, VectorRole::Visible));
        assert_eq!(has(right, gear, VectorRole::Hidden), hidden);
    }
    if parts.contains(&screw) {
        assert!(has(front, screw, VectorRole::Visible));
        // The modeled shank passes through the base. Its upper end is visible
        // above the plate, while the middle of the shank is hidden in front.
        let mut buried = false;
        for v in front.iter().filter(|v| v.source == screw) {
            if v.preview_mm.iter().any(|p| p[1] > 1e-6 && p[1] < 6. - 1e-6) {
                assert_eq!(v.role, VectorRole::Hidden);
                buried = true;
            }
        }
        assert_eq!(buried, hidden);
    }
    if parts.len() == 4 && hidden {
        let pdf = drawings::pdf::book_pdf(doc, rev, &[(book, page.id)], &sheet).unwrap();
        assert!(pdf.starts_with(b"%PDF-1.4"));
        let rendered = drawings::render::render_page(doc, rev, book, page.id, &sheet).unwrap();
        let data = drawings::dxf::render_dxf(&rendered, 1., 4);
        let reopened = dxf::Drawing::load(&mut std::io::Cursor::new(data.as_bytes())).unwrap();
        for layer in ["VIEW_VISIBLE", "VIEW_HIDDEN"] {
            assert!(reopened.entities().any(|e| e.common.layer == layer));
        }
    }
}

#[test]
fn gearbox_gear_and_screw_each_project_with_the_joined_housing() {
    check_views(&["Housing", "Gear 1"], true);
    check_views(&["Housing", "Hardware 1"], true);
}

#[test]
fn gearbox_standard_views_and_export_share_the_four_finished_parts() {
    for hidden in [false, true] {
        check_views(&["Housing", "Axle", "Gear 1", "Hardware 1"], hidden);
    }
}
