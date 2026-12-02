//! CAD-445 standard section sizes in the stock form: a Size dropdown on
//! channel and I/H stock fills every dimension, the root and toe radii and
//! the designation from the cited table; the picture is the exact section
//! with its radii; rows show the plain description with the designation as
//! secondary text; Custom size returns to editable sharp dimensions.
use super::*;
use crate::materials::profile_picker as picker;
use crate::modeling::diagram::harness;
use multicad_core::materials::table_size;

fn beam(w: f64, h: f64, flange: f64, web: f64) -> StockKind {
    StockKind::Profile {
        saw_kerf_mm: None,
        designation: "My beam".into(),
        length_mm: 12000.,
        width_mm: w,
        height_mm: h,
        wall_mm: Some(flange),
        shape: ProfileShape::Beam,
        section: None,
        corner_radius_mm: None,
        web_mm: Some(web),
        standard_size: None,
    }
}
fn stock_form<'a>(spec: &'a mut StockKind) -> impl FnMut(&mut egui::Ui) + 'a {
    move |ui| {
        let mut request = None;
        stock_controls(
            ui,
            spec,
            &mut None,
            false,
            &mut request,
            &mut BTreeMap::new(),
        );
    }
}
/// Click the painted text `label` in the form, frame by frame.
fn click_text(ctx: &egui::Context, spec: &mut StockKind, label: &str) {
    let painted = harness::settle(ctx, 420., &mut stock_form(spec));
    let rect = painted.find(label).unwrap_or_else(|| {
        panic!(
            "{label:?} painted; texts: {:?}",
            painted.texts.iter().map(|(t, _)| t).collect::<Vec<_>>()
        )
    });
    for events in harness::click(rect.center()).chunks(2) {
        harness::frame(ctx, 420., events.to_vec(), &mut stock_form(spec));
    }
}

#[test]
fn picking_a_size_fills_every_dimension_and_radius_from_the_table() {
    let ctx = egui::Context::default();
    let mut spec = beam(100., 200., 8.5, 5.6);
    // The series dropdown starts at Custom size for a parametric beam and
    // offers the three beam series; IPE takes its size nearest 200 mm deep.
    click_text(&ctx, &mut spec, "Custom size");
    let painted = harness::frame(&ctx, 420., vec![], &mut stock_form(&mut spec));
    for series in [
        "I beam (IPE)",
        "Light wide-flange H beam (HE A)",
        "Wide-flange H beam (HE B)",
    ] {
        assert!(painted.has(series), "{series}");
    }
    assert!(!painted.has("Channel with parallel flanges (UPE)"));
    click_text(&ctx, &mut spec, "I beam (IPE)");
    assert_eq!(spec, table_size("IPE 200").unwrap().specification(12000.));
    // The size dropdown lists every IPE size; pick IPE 100.
    click_text(&ctx, &mut spec, "IPE 200");
    let painted = harness::frame(&ctx, 420., vec![], &mut stock_form(&mut spec));
    for listed in ["IPE 80", "IPE 330", "IPE 600"] {
        assert!(painted.has(listed), "{listed}");
    }
    click_text(&ctx, &mut spec, "IPE 100");
    // Every dimension, the radii and the designation are the table row's;
    // the bar length stays.
    assert_eq!(spec, table_size("IPE 100").unwrap().specification(12000.));
    LibraryDefinition::Stock(Stock {
        material: EntityId::new(),
        paneling: None,
        specification: spec.clone(),
    })
    .validate()
    .expect("a table size is valid stock");

    let painted = harness::settle(&ctx, 420., &mut stock_form(&mut spec));
    assert!(painted.has("I beam 100 mm deep, 55 mm wide, root radius R7 mm"));
    assert!(painted.has_prefix("I beam IPE 100 · dimensions from bauforumstahl e.V. / DSTV"));
    // The root radius is a linked callout beside the four dimensions.
    for callout in [
        "Width 55 mm",
        "Height 100 mm",
        "Flange thickness 5.7 mm",
        "Web thickness 4.1 mm",
        "R Root radius 7 mm",
    ] {
        assert!(painted.has_prefix(callout), "{callout}");
    }
    assert_eq!(
        picker::keys(&spec),
        [
            picker::WIDTH,
            picker::HEIGHT,
            picker::WALL,
            picker::WEB,
            picker::ROOT
        ]
    );

    // Custom size keeps the dimensions as an editable, sharp section.
    click_text(&ctx, &mut spec, "I beam (IPE)");
    click_text(&ctx, &mut spec, "Custom size");
    let StockKind::Profile {
        width_mm,
        height_mm,
        wall_mm,
        web_mm,
        standard_size,
        ..
    } = &spec
    else {
        unreachable!()
    };
    assert_eq!(
        (*width_mm, *height_mm, *wall_mm, *web_mm, standard_size),
        (55., 100., Some(5.7), Some(4.1), &None)
    );
    assert_eq!(picker::standard_row(&spec), None);
}

#[test]
fn channel_sizes_offer_upe_and_upn_with_their_toe_radii() {
    let ctx = egui::Context::default();
    let mut spec = beam(100., 200., 8.5, 5.6);
    if let StockKind::Profile { shape, .. } = &mut spec {
        *shape = ProfileShape::Channel;
    }
    click_text(&ctx, &mut spec, "Custom size");
    let painted = harness::frame(&ctx, 420., vec![], &mut stock_form(&mut spec));
    assert!(painted.has("Channel with parallel flanges (UPE)"));
    assert!(painted.has("Channel with tapered flanges (UPN)"));
    assert!(
        !painted.has("I beam (IPE)"),
        "beam series are not offered for a channel"
    );
    click_text(&ctx, &mut spec, "Channel with tapered flanges (UPN)");
    assert_eq!(spec, table_size("UPN 200").unwrap().specification(12000.));
    click_text(&ctx, &mut spec, "UPN 200");
    let painted = harness::frame(&ctx, 420., vec![], &mut stock_form(&mut spec));
    for listed in ["UPN 50", "UPN 260", "UPN 300", "UPN 400"] {
        assert!(painted.has(listed), "{listed}");
    }
    assert!(!painted.has("UPN 280"), "the inconsistent row is left out");
    click_text(&ctx, &mut spec, "UPN 100");
    assert_eq!(spec, table_size("UPN 100").unwrap().specification(12000.));
    let painted = harness::settle(&ctx, 420., &mut stock_form(&mut spec));
    assert!(painted.has_prefix("R Root radius 8.5 mm"));
    assert!(painted.has_prefix("R Toe radius 4.5 mm"));
    assert!(
        painted.has_prefix("Channel with tapered flanges UPN 100 · dimensions from bauforumstahl")
    );
    assert!(
        painted
            .texts
            .iter()
            .any(|(t, _)| t.ends_with("flanges taper 8 %"))
    );
    assert_eq!(picker::callout_value(&spec, picker::TOE), "4.5 mm");
}

#[test]
fn table_stock_rows_show_the_exact_picture_and_a_plain_description() {
    let spec = table_size("UPN 100").unwrap().specification(6000.);
    let section = picker::section(&spec).unwrap();
    assert!(section.standard.is_some());
    // The picture is the exact outline: arcs are sampled into it, so it has
    // far more points than the eight corners of a sharp channel.
    let outline = &picker::loops(&section)[0];
    assert!(outline.len() > 8 * 4, "{} points", outline.len());
    let ctx = egui::Context::default();
    let painted = harness::frame(&ctx, 420., vec![], &mut |ui| {
        picker::stock_row(ui, false, &spec, "UPN 100");
    });
    assert!(painted.has(
        "Channel with tapered flanges 100 mm deep, 50 mm wide, root radius R8.5 mm, toe radius R4.5 mm"
    ));
    assert!(
        painted.has("UPN 100"),
        "the designation is the secondary text"
    );

    // Stock edited away from its row draws (and is) a sharp section.
    let mut edited = spec.clone();
    if let StockKind::Profile { web_mm, .. } = &mut edited {
        *web_mm = Some(7.);
    }
    let section = picker::section(&edited).unwrap();
    assert_eq!(section.standard, None);
    assert_eq!(picker::loops(&section)[0].len(), 8);
}
