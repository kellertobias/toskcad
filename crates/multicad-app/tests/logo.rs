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
        .filter(|a| matches!(a.kind, drawings::AnnotationKind::Draft { .. }))
        .count();
    assert!(strokes > 100);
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
