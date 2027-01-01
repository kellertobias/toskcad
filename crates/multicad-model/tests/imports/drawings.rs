//! Drawings from a populated KiCad import. The ordinary projected and section
//! views must agree with the saved model, even without the linked files.
use super::{actor, board_fixture, commit_with_backend, near};
use multicad_core::{
    drawings::*, model::imports::prepare_kicad_import, references::ReferenceFrame,
};
use multicad_model::{Compiler, GeometryBackend};
use std::collections::BTreeSet;

#[test]
fn populated_kicad_views_and_cutaways_preserve_component_sizes_and_placements() {
    let mut session = super::Session::new(super::Document::new("KiCad").unwrap()).unwrap();
    let (_, _, import) = board_fixture(GeometryBackend::Rust);
    let p = prepare_kicad_import(&session, 0, actor(), &import).unwrap();
    let component = |name| {
        p.components
            .iter()
            .find(|(r, _, _)| r == name)
            .unwrap()
            .1
            .body
    };
    let (board, u1, j1, r1) = (
        p.board.body,
        component("U1"),
        component("J1"),
        component("R1"),
    );
    commit_with_backend(&mut session, p.model, GeometryBackend::Rust);
    let mut page = Page::new("PCB-1");
    page.settings.paper = PaperSize::A3;
    let add = |name: &str, position_mm, kind: ViewKind, v| DrawingView {
        id: multicad_core::document::EntityId::new(),
        name: name.into(),
        source: ViewSource::Model {
            entities: whole_model(session.document()),
        },
        frame: ReferenceFrame {
            origin_mm: [0.; 3],
            u: [1., 0., 0.],
            v,
        },
        kind,
        position_mm,
        scale: Scale {
            numerator: 1,
            denominator: 1,
        },
        hidden_lines: false,
        tangent_edges: false,
        paper_chord_tolerance_mm: 0.01,
        guide: None,
        equipment_categories: None,
    };
    let front = [0., 0., 1.];
    let section = |range| ViewKind::Section {
        offset_mm: 20.,
        range,
        window: SectionWindow::default(),
    };
    let top = add("Top", [40., 240.], ViewKind::Projection, [0., 1., 0.]);
    let side = add("Front", [40., 150.], ViewKind::Projection, front);
    let cut = add(
        "U1 only",
        [40., 100.],
        section(SectionRange::SectionOnly),
        front,
    );
    let behind = add(
        "U1 and beyond",
        [40., 60.],
        section(SectionRange::Unlimited),
        front,
    );
    let mut iso = add(
        "Isometric",
        [220., 240.],
        ViewKind::Projection,
        [6f64.sqrt().recip(), 6f64.sqrt().recip(), 2. / 6f64.sqrt()],
    );
    iso.frame.u = [2f64.sqrt().recip(), -2f64.sqrt().recip(), 0.];
    let mut right = add("Right", [275., 150.], ViewKind::Projection, front);
    right.frame.u = [0., 1., 0.];
    right.hidden_lines = true;
    let ids = [top.id, side.id, cut.id, behind.id, iso.id, right.id];
    page.views.extend([top, side, cut, behind, iso, right]);
    page.set_part_shown(session.document(), ids[5], r1, false)
        .unwrap();
    let (book, prepared) = prepare_create(
        &session,
        session.revision(),
        actor(),
        "Board fit",
        Some(page.clone()),
    )
    .unwrap();
    session.commit(prepared).unwrap();
    let (document, revision) = (session.document(), session.revision());
    let pages = BTreeSet::from([page.id]);
    let model = Compiler::default()
        .compile_drawing_pages(document, revision, &pages, GeometryBackend::Rust, None)
        .unwrap();
    let publication = model
        .drawing_pages(document, revision, &Default::default(), &pages)
        .unwrap();
    let preview = model
        .drawing_page_preview(document, revision, &Default::default(), page.id)
        .unwrap();
    assert_eq!(preview.views, publication.views);
    let [
        (top, _),
        (side, nominal),
        (cut, actual),
        (behind, distant),
        (iso, _),
        (right, filtered),
    ] = ids.map(|id| {
        let ViewEvaluation::Ready {
            vectors, warnings, ..
        } = &publication.views[&id]
        else {
            panic!("unresolved {:?}", publication.views[&id]);
        };
        (vectors, warnings.join(" "))
    });
    assert!(nominal.contains("footprint envelopes") && nominal.contains("J1, R1"));
    assert!(!nominal.contains("U1"));
    assert!(!actual.contains("footprint envelopes"));
    assert!(distant.contains("R1") && !distant.contains("J1"));
    assert!(!filtered.contains("R1"));
    assert!(!right.iter().any(|v| v.source == r1));
    assert!(iso.iter().any(|v| v.source == u1));
    let bounds = |view: &[DrawingVector], source, role| {
        let mut b = [
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ];
        for &[x, y] in view
            .iter()
            .filter(|v| v.source == source && v.role == role)
            .flat_map(|v| &v.preview_mm)
        {
            b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
        }
        b
    };
    use VectorRole::{Section, Visible};
    let check = |actual: [f64; 4], expected: [f64; 4]| {
        for (x, y) in actual.into_iter().zip(expected) {
            near(x, y)
        }
    };
    for (hole, radius) in [([5., -5.], 1.6), ([5., -55.], 1.6), ([50., -30.], 5.)] {
        let drawn = top.iter().any(|v| {
            let VectorCurve::Ellipse {
                center,
                major_mm,
                minor_mm,
                ..
            } = v.curve
            else {
                return false;
            };
            v.source == board
                && v.role == Visible
                && (major_mm - radius).abs() < 1e-5
                && (minor_mm - radius).abs() < 1e-5
                && center
                    .into_iter()
                    .zip(hole)
                    .all(|(a, b)| (a - b).abs() < 1e-5)
        });
        assert!(drawn, "Missing mounting hole or cutout at {hole:?}");
    }
    check(bounds(top, u1, Visible), [26., -25., 34., -15.]);
    check(bounds(right, u1, Visible), [-25., 1.6, -15., 4.6]);
    check(bounds(side, r1, Visible), [59., -5., 61., 0.]);
    check(bounds(side, j1, Visible), [67., 1.6, 73., 6.6]);
    check(bounds(cut, board, Section), [0., 0., 100., 1.6]);
    check(bounds(cut, u1, Section), [26., 1.6, 34., 4.6]);
    assert!(cut.iter().all(|v| v.source == board || v.source == u1));
    check(bounds(behind, u1, Section), [26., 1.6, 34., 4.6]);
    check(bounds(behind, r1, Visible), [59., -5., 61., 0.]);
    assert!(!behind.iter().any(|v| v.source == j1));

    let rendered = render::render_page(document, revision, book, page.id, &publication).unwrap();
    let data = dxf::render_dxf(&rendered, 1., 4);
    let drawing = ::dxf::Drawing::load(&mut std::io::Cursor::new(data.as_bytes())).unwrap();
    // DXF measures from the bottom of the sheet. Check the real STEP
    // package top in both the section-only and retained cutaway exports.
    for offset in [100., 60.] {
        let y = page.settings.dimensions()[1] - offset + 4.6;
        assert!(drawing.entities().any(|entity| {
            let ::dxf::entities::EntityType::Line(line) = &entity.specific else {
                return false;
            };
            entity.common.layer == "VIEW_SECTION"
                && (line.p1.y - y).abs() < 1e-5
                && (line.p2.y - y).abs() < 1e-5
                && (line.p1.x.min(line.p2.x) - 66.).abs() < 1e-5
                && (line.p1.x.max(line.p2.x) - 74.).abs() < 1e-5
        }));
    }
    let pdf = pdf::book_pdf(document, revision, &[(book, page.id)], &publication).unwrap();
    assert!(pdf.starts_with(b"%PDF-1.4"));
}
