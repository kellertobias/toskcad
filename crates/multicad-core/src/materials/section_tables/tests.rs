use super::*;
use crate::{
    document::{Document, EntityId},
    materials::{
        LibraryDefinition, STANDARD_SECTION_PROFILE_CAPABILITY, StandardSize, Stock, StockKind,
        requires_standard_section_profile, standard_size_problem,
    },
    model::{ProfileSection, SectionEdge, SectionLoop, section_centroid, section_loop_moments},
};
use multicad_precision::PortableMath as _;
use std::f64::consts::PI;

fn stock(spec: StockKind) -> Stock {
    Stock {
        material: EntityId::new(),
        paneling: None,
        specification: spec,
    }
}
fn section(row: &TableSize) -> ProfileSection {
    ProfileSection::from_stock(&stock(row.specification(6000.))).unwrap()
}
/// Material a circular fillet of `r` adds to (or, at a convex corner,
/// removes from) a corner whose lines meet at `alpha` radians.
fn fillet_area(r: f64, alpha: f64) -> f64 {
    r * r * (1. / (alpha / 2.).portable_tan() - (PI - alpha) / 2.)
}
/// The area of a row from its dimensions by closed-form geometry, derived
/// independently of the outline the section builds.
fn closed_form_area_mm2(row: &TableSize) -> f64 {
    let (h, b, tw, tf, r) = (
        row.height_mm,
        row.width_mm,
        row.web_mm,
        row.flange_mm,
        row.root_radius_mm,
    );
    let right = PI / 2.;
    match row.series {
        SectionSeries::Ipe | SectionSeries::Hea | SectionSeries::Heb => {
            2. * b * tf + (h - 2. * tf) * tw + 4. * fillet_area(r, right)
        }
        SectionSeries::Upe => 2. * b * tf + (h - 2. * tf) * tw + 2. * fillet_area(r, right),
        SectionSeries::Upn => {
            let taper = row.taper().unwrap();
            let t = |x: f64| tf + taper.slope * (b - taper.from_toe_mm - x);
            // Web plus two trapezoidal flanges, then two root fillets (in
            // the obtuse void corner) and two toe roundings (on the obtuse
            // material corner).
            let sharp = h * tw + 2. * (b - tw) * (t(tw) + t(b)) / 2.;
            let alpha = right + taper.slope.portable_atan();
            sharp + 2. * fillet_area(r, alpha) - 2. * fillet_area(row.toe_radius_mm.unwrap(), alpha)
        }
    }
}

#[test]
fn every_row_matches_its_tabulated_area_within_the_table_rounding() {
    for row in table_sizes() {
        let section = section(row);
        let exact = section.area_mm2();
        let tabulated = row.area_cm2 * 100.;
        assert!(
            (exact - tabulated).abs() <= row.area_rounding_mm2(),
            "{}: exact {exact:.4} mm², tabulated {tabulated} mm² ± {}",
            row.designation,
            row.area_rounding_mm2()
        );
        // Two independent derivations of the same exact section agree.
        let closed = closed_form_area_mm2(row);
        assert!(
            (exact - closed).abs() <= 1e-6,
            "{}: integrated {exact} mm², closed form {closed} mm²",
            row.designation
        );
    }
}

#[test]
fn the_tables_hold_every_en_10365_size_with_cited_sources() {
    let count = |s| series_sizes(s).count();
    assert_eq!(count(SectionSeries::Ipe), 18);
    assert_eq!(count(SectionSeries::Hea), 24);
    assert_eq!(count(SectionSeries::Heb), 24);
    assert_eq!(count(SectionSeries::Upe), 14);
    // UPN 50–400 less UPN 280 (see the module notes).
    assert_eq!(count(SectionSeries::Upn), 17);
    assert!(table_size("UPN 280").is_none());
    let mut seen = std::collections::HashSet::new();
    for series in SectionSeries::ALL {
        let depths: Vec<f64> = series_sizes(series).map(|s| s.height_mm).collect();
        assert!(depths.windows(2).all(|d| d[0] < d[1]), "{series:?} order");
    }
    for row in table_sizes() {
        assert!(seen.insert(row.designation), "{} twice", row.designation);
        assert!(
            row.designation
                .starts_with(row.series.code().split(' ').next().unwrap())
        );
        assert!(row.source.url.starts_with("https://"));
        assert_eq!(row.source.retrieved, "2026-11-28");
        assert_eq!(
            row.toe_radius_mm.is_some(),
            row.series == SectionSeries::Upn,
            "{} toe radius",
            row.designation
        );
        assert_eq!(row.taper().is_some(), row.series == SectionSeries::Upn);
    }
    assert_eq!(table_size("IPE 600").unwrap().source, ORANGE_BOOK);
    assert_eq!(table_size("IPE 550").unwrap().source, DSTV);
}

#[test]
fn spot_rows_carry_the_printed_dimensions() {
    let ipe = table_size("IPE 100").unwrap();
    assert_eq!(
        (
            ipe.height_mm,
            ipe.width_mm,
            ipe.web_mm,
            ipe.flange_mm,
            ipe.root_radius_mm
        ),
        (100., 55., 4.1, 5.7, 7.)
    );
    let heb = table_size("HE 300 B").unwrap();
    assert_eq!(
        (
            heb.height_mm,
            heb.width_mm,
            heb.web_mm,
            heb.flange_mm,
            heb.root_radius_mm
        ),
        (300., 300., 11., 19., 27.)
    );
    let upn = table_size("UPN 320").unwrap();
    assert_eq!((upn.root_radius_mm, upn.toe_radius_mm), (17.5, Some(8.8)));
    assert_eq!(
        upn.taper(),
        Some(FlangeTaper {
            slope: 0.05,
            from_toe_mm: 43.
        })
    );
    let small = table_size("UPN 300").unwrap().taper().unwrap();
    assert_eq!((small.slope, small.from_toe_mm), (0.08, 50.));
}

#[test]
fn designations_are_found_however_they_are_spelled() {
    for (typed, found) in [
        ("IPE 100", "IPE 100"),
        ("ipe100", "IPE 100"),
        ("HEA 200", "HE 200 A"),
        ("hea200", "HE 200 A"),
        ("HE 200 A", "HE 200 A"),
        ("HEB 1000", "HE 1000 B"),
        (" upn  65 ", "UPN 65"),
    ] {
        assert_eq!(table_size(typed).map(|s| s.designation), Some(found));
    }
    for unknown in ["IPE 110", "HEA", "HE 200 M", "", "UPE80x"] {
        assert!(table_size(unknown).is_none(), "{unknown}");
    }
    assert_eq!(
        series_for(ProfileShape::Beam).collect::<Vec<_>>(),
        [SectionSeries::Ipe, SectionSeries::Hea, SectionSeries::Heb]
    );
    assert_eq!(
        series_for(ProfileShape::Channel).collect::<Vec<_>>(),
        [SectionSeries::Upe, SectionSeries::Upn]
    );
    assert_eq!(series_for(ProfileShape::Tee).count(), 0);
}

#[test]
fn standard_outlines_are_closed_tangent_and_fill_the_bounding_box() {
    for row in table_sizes() {
        let section = section(row);
        let SectionLoop::Curved(edges) = section.outer(0.) else {
            panic!("{} is not curved", row.designation);
        };
        let ends = |e: &SectionEdge| match *e {
            SectionEdge::Line { a, b } | SectionEdge::Arc { a, b, .. } => (a, b),
        };
        for (i, edge) in edges.iter().enumerate() {
            let (_, b) = ends(edge);
            let (next, _) = ends(&edges[(i + 1) % edges.len()]);
            assert!(
                (b[0] - next[0]).abs() + (b[1] - next[1]).abs() <= 1e-12,
                "{} gap",
                row.designation
            );
            if let SectionEdge::Line { a, b } = *edge {
                assert!((b[0] - a[0]).abs() + (b[1] - a[1]).abs() > 1e-9);
            }
            if let SectionEdge::Arc { center, a, b, .. } = *edge {
                let r = |p: [f64; 2]| (p[0] - center[0]).portable_hypot(p[1] - center[1]);
                assert!((r(a) - r(b)).abs() <= 1e-12, "{} arc", row.designation);
            }
        }
        let arcs = edges
            .iter()
            .filter(|e| matches!(e, SectionEdge::Arc { .. }))
            .count();
        let expected = match row.series {
            SectionSeries::Upe => 2,
            _ => 4,
        };
        assert_eq!(arcs, expected, "{}", row.designation);
        for (direction, extent) in [
            ([1., 0.], row.width_mm),
            ([0., 1.], row.height_mm),
            ([-1., 0.], 0.),
            ([0., -1.], 0.),
        ] {
            assert!((section.support(direction) - extent).abs() <= 1e-12);
        }
        assert!(section.area_mm2() > 0.);
    }
}

#[test]
fn standard_channel_centroids_are_exact() {
    // UPE 100: back-of-web centroid by closed form, from the strips and
    // the two root fillets (centroid of a fillet spandrel at r(10 − 3π) /
    // (3(4 − π)) from its corner lines).
    let row = table_size("UPE 100").unwrap();
    let (h, b, tw, tf, r) = (100., 55., 4.5, 7.5, 10.);
    let flanges = 2. * (b - tw) * tf;
    let web = h * tw;
    let spandrel = r * r * (1. - PI / 4.);
    let from_corner = r * (10. - 3. * PI) / (3. * (4. - PI));
    let area = web + flanges + 2. * spandrel;
    let x = (web * tw / 2. + flanges * (tw + (b - tw) / 2.) + 2. * spandrel * (tw + from_corner))
        / area;
    let c = section_centroid(&section(row));
    assert!((c[0] - x).abs() <= 1e-9, "{} vs {x}", c[0]);
    assert!((c[1] - h / 2.).abs() <= 1e-9);
    // A rounded rectangle and a circle: exact by symmetry.
    let [a, mx, my] = section_loop_moments(&SectionLoop::Circle {
        center: [3., 4.],
        radius_mm: 2.,
    });
    assert_eq!([a, mx / a, my / a], [4. * PI, 3., 4.]);
    // A semicircle above the x axis: centroid 4r / 3π.
    let semi = SectionLoop::Curved(vec![
        SectionEdge::Line {
            a: [-2., 0.],
            b: [2., 0.],
        },
        SectionEdge::Arc {
            center: [0., 0.],
            a: [2., 0.],
            b: [-2., 0.],
            clockwise: false,
        },
    ]);
    let [a, mx, my] = section_loop_moments(&semi);
    assert!((a - 2. * PI).abs() <= 1e-12);
    assert!((mx / a).abs() <= 1e-12);
    assert!((my / a - 8. / (3. * PI)).abs() <= 1e-12);
}

#[test]
fn stock_must_match_its_table_row() {
    let row = table_size("IPE 200").unwrap();
    // The plain reason a changed copy of the row is refused, if it is; a
    // refused definition reports exactly that reason.
    let problem = |edit: fn(&mut StockKind)| {
        let mut spec = row.specification(6000.);
        edit(&mut spec);
        let StockKind::Profile {
            width_mm,
            height_mm,
            wall_mm,
            shape,
            web_mm,
            corner_radius_mm,
            standard_size: Some(size),
            ..
        } = &spec
        else {
            unreachable!()
        };
        let text = standard_size_problem(
            *shape,
            *width_mm,
            *height_mm,
            *wall_mm,
            *web_mm,
            *corner_radius_mm,
            size,
        );
        let checked = LibraryDefinition::Stock(stock(spec.clone())).validate();
        match &text {
            None => assert!(checked.is_ok(), "{checked:?}"),
            Some(text) => assert!(checked.unwrap_err().to_string().contains(text.as_str())),
        }
        text
    };
    assert_eq!(problem(|_| {}), None);
    let differs = "The stock dimensions differ from the IPE 200 table row; pick the size again or choose a custom size";
    for edit in [
        (|s: &mut StockKind| {
            if let StockKind::Profile { web_mm, .. } = s {
                *web_mm = Some(6.);
            }
        }) as fn(&mut StockKind),
        |s| {
            if let StockKind::Profile { height_mm, .. } = s {
                *height_mm = 201.;
            }
        },
        |s| {
            if let StockKind::Profile { wall_mm, .. } = s {
                *wall_mm = Some(9.);
            }
        },
        |s| {
            if let StockKind::Profile {
                standard_size: Some(size),
                ..
            } = s
            {
                size.root_radius_mm = 11.;
            }
        },
        |s| {
            if let StockKind::Profile {
                standard_size: Some(size),
                ..
            } = s
            {
                size.toe_radius_mm = Some(3.);
            }
        },
        |s| {
            if let StockKind::Profile {
                standard_size: Some(size),
                ..
            } = s
            {
                size.designation = "ipe200".into();
            }
        },
    ] {
        assert_eq!(problem(edit).as_deref(), Some(differs));
    }
    assert_eq!(
        problem(|s| if let StockKind::Profile { shape, .. } = s {
            *shape = ProfileShape::Channel;
        }),
        Some("IPE 200 is an I/H beam section, not a channel".into())
    );
    assert_eq!(
        problem(|s| if let StockKind::Profile {
            standard_size: Some(size),
            ..
        } = s
        {
            size.designation = "IPE 210".into();
        }),
        Some(
            "\"IPE 210\" is not a standard size; pick one from the IPE, HE A, HE B, UPE or UPN tables"
                .into()
        )
    );
}

#[test]
fn files_with_standard_sizes_require_the_capability() {
    let mut document = Document::new("Standard sizes").unwrap();
    let mut sharp = table_size("UPN 100").unwrap().specification(6000.);
    if let StockKind::Profile { standard_size, .. } = &mut sharp {
        *standard_size = None;
    }
    let json = serde_json::to_value(&sharp).unwrap();
    assert!(json.get("standard_size").is_none());
    document
        .insert(
            LibraryDefinition::Stock(stock(sharp))
                .entity(EntityId::new(), "sharp UPN")
                .unwrap(),
        )
        .unwrap();
    assert!(!requires_standard_section_profile(&document));
    let table = table_size("UPN 100").unwrap().specification(6000.);
    let json = serde_json::to_value(&table).unwrap();
    assert_eq!(
        json["standard_size"],
        serde_json::json!({"designation": "UPN 100", "root_radius_mm": 8.5, "toe_radius_mm": 4.5})
    );
    assert_eq!(serde_json::from_value::<StockKind>(json).unwrap(), table);
    document
        .insert(
            LibraryDefinition::Stock(stock(table))
                .entity(EntityId::new(), "UPN 100")
                .unwrap(),
        )
        .unwrap();
    assert!(requires_standard_section_profile(&document));
    assert_eq!(
        STANDARD_SECTION_PROFILE_CAPABILITY,
        "materials.profile.standard_section.1"
    );
    let parallel = serde_json::to_value(StandardSize::of(table_size("IPE 80").unwrap())).unwrap();
    assert!(parallel.get("toe_radius_mm").is_none());
}
