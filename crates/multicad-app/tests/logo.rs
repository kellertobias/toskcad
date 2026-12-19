use multicad_core::{constraint_sketch::source::Source, drawings, project_file};
use multicad_model::{Compiler, DrawingProviders};

#[test]
fn logo_reopens_as_editable_curves_and_exports_measured_artwork() {
    let bytes = include_bytes!("../../../assets/branding/toskcad-logo.tcd");
    let doc = project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project
    .document;
    let sketch = doc
        .entities()
        .find_map(|e| Source::read(&doc, e.id).ok())
        .unwrap()
        .0;
    let book = drawings::books(&doc).next().unwrap();
    let page = &drawings::read(&doc, book).unwrap().pages[0];
    let strokes = page
        .annotations
        .iter()
        .filter(|a| matches!(a.kind, drawings::AnnotationKind::Draft { line_width_mm, .. } if line_width_mm > 0.11))
        .count();
    assert!(strokes > 100);
    assert!(page.annotations.iter().filter(|a| matches!(a.kind,drawings::AnnotationKind::Draft {line_width_mm,..} if line_width_mm <= 0.11)).count()>200);
    let mut arms = [0_f64; 2];
    let mut dot = false;
    for annotation in &page.annotations {
        if let drawings::AnnotationKind::Draft {
            ref geometry,
            line_width_mm,
        } = annotation.kind
            && line_width_mm > 0.11
        {
            match *geometry {
                drawings::DraftGeometry::Line { a, b }
                    if a[0] == b[0] && (87. ..95.).contains(&a[0]) =>
                {
                    let i = usize::from(a[1] > 90.);
                    arms[i] = arms[i].max(a[0]);
                }
                drawings::DraftGeometry::Circle { center, radius_mm } if radius_mm < 1. => {
                    dot = (center[0] - 126.3).abs() < 1e-8
                        && (center[1] - 94.2).abs() < 1e-8
                        && line_width_mm >= 2. * radius_mm;
                }
                _ => {}
            }
        }
    }
    assert!(dot);
    assert!(arms[0] > 90.);
    assert_eq!(arms[0], arms[1]);
    assert_eq!(sketch.sketch.curves.len(), strokes);
    let model = Compiler::default().compile(&doc, 0).unwrap();
    let evaluation = model
        .drawing_page(&doc, 0, &DrawingProviders::default(), page.id)
        .unwrap();
    let svg = drawings::svg::page_svg(&doc, 0, book, page.id, &evaluation).unwrap();
    for label in ["180.6", "37.2", "16.4", "25.6"] {
        assert!(svg.contains(&format!(">{label}</text>")), "{label}");
    }
    assert!(
        drawings::pdf::book_pdf(&doc, 0, &[(book, page.id)], &evaluation)
            .unwrap()
            .starts_with(b"%PDF-")
    );
}
