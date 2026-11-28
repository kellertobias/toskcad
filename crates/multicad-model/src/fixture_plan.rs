//! Fixture-table location plans (CAD-102): sheet annotations drawing one
//! setup at a scale (table outline, hole grid, member footprints, fixture
//! outlines with their IDs, weld positions with marks and sequence steps),
//! a fixture location table, a weld sequence reference table and the
//! setup-guidance note. They are ordinary page content, so the SVG, PDF and
//! drawing-DXF writers draw them unchanged. Their identities derive from
//! the setup, so placing the plan again replaces exactly that setup's plan.
use crate::FixtureReport;
use multicad_core::{
    document::{Document, EntityId},
    drawings::{Annotation, AnnotationKind, DraftGeometry},
    model::{FixtureKind, FixturePosition, Outline, PlacedBy, hole_center},
};

/// Holes drawn as circles up to this count; larger grids draw centerlines.
pub const PLAN_HOLE_CIRCLES: u32 = 600;
/// Annotations one plan may place.
pub const MAX_PLAN_ANNOTATIONS: u32 = 1 << 16;
const SALT: u128 = 0x6669_7874_7572_655f_706c_616e; // "fixture_plan"

/// The identity of the `index`th annotation of `setup`'s plan.
pub fn fixture_plan_annotation_id(setup: EntityId, index: u32) -> EntityId {
    EntityId::from_uuid_bits(setup.uuid_bits() ^ ((SALT << 32) | u128::from(index)))
}
/// Whether an annotation belongs to `setup`'s plan.
pub fn is_fixture_plan_annotation(setup: EntityId, annotation: EntityId) -> bool {
    let x = annotation.uuid_bits() ^ setup.uuid_bits();
    x >> 32 == SALT && (x & 0xffff_ffff) < u128::from(MAX_PLAN_ANNOTATIONS)
}

/// Where and how large the plan is drawn on the page.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlanPlacement {
    /// Paper position of the table origin (its lower-left corner; table y
    /// runs up the page).
    pub origin_mm: [f64; 2],
    /// Paper millimeters per table millimeter, e.g. 0.1 for 1:10.
    pub scale: f64,
    /// Top-left paper position of the fixture location table; the weld
    /// reference table follows below it.
    pub table_mm: [f64; 2],
}

fn number(v: f64) -> String {
    let s = format!("{v:.1}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

/// The plan annotations of a setup report. Fails when the scale is not
/// positive or the plan would need more than 256 table rows.
pub fn fixture_plan_annotations(
    document: &Document,
    report: &FixtureReport,
    placement: PlanPlacement,
) -> Result<Vec<Annotation>, String> {
    let PlanPlacement {
        origin_mm,
        scale,
        table_mm,
    } = placement;
    if !(scale.is_finite() && scale > 0. && scale <= 10.) {
        return Err("The plan scale must be more than 0 and at most 10".into());
    }
    if report.setup.fixtures.len() > 256 || report.welds.len() > 256 {
        return Err("A fixture plan lists at most 256 fixtures and 256 welds".into());
    }
    let paper = |p: [f64; 2]| [origin_mm[0] + p[0] * scale, origin_mm[1] - p[1] * scale];
    let mut kinds: Vec<AnnotationKind> = vec![];
    let line = |a: [f64; 2], b: [f64; 2], w: f64| AnnotationKind::Draft {
        geometry: DraftGeometry::Line {
            a: paper(a),
            b: paper(b),
        },
        line_width_mm: w,
    };
    let polygon = |points: &[[f64; 2]], w: f64, out: &mut Vec<AnnotationKind>| {
        for i in 0..points.len() {
            let (a, b) = (points[i], points[(i + 1) % points.len()]);
            if (a[0] - b[0]).abs() + (a[1] - b[1]).abs() > 1e-9 {
                out.push(line(a, b, w));
            }
        }
    };
    let circle = |c: [f64; 2], r: f64, w: f64| AnnotationKind::Draft {
        geometry: DraftGeometry::Circle {
            center: paper(c),
            radius_mm: (r * scale).max(0.05),
        },
        line_width_mm: w,
    };
    // Table outline and hole grid.
    let [w, h] = report.table.size();
    polygon(&[[0., 0.], [w, 0.], [w, h], [0., h]], 0.5, &mut kinds);
    let g = &report.table.grid;
    if g.holes[0] * g.holes[1] <= PLAN_HOLE_CIRCLES {
        for i in 0..g.holes[0] {
            for j in 0..g.holes[1] {
                kinds.push(circle(
                    hole_center(g, [i, j]),
                    g.hole_diameter_mm / 2.,
                    0.13,
                ));
            }
        }
    } else {
        let (first, last) = (
            hole_center(g, [0, 0]),
            hole_center(g, [g.holes[0] - 1, g.holes[1] - 1]),
        );
        for i in 0..g.holes[0] {
            let x = hole_center(g, [i, 0])[0];
            kinds.push(line([x, first[1]], [x, last[1]], 0.13));
        }
        for j in 0..g.holes[1] {
            let y = hole_center(g, [0, j])[1];
            kinds.push(line([first[0], y], [last[0], y], 0.13));
        }
    }
    kinds.push(AnnotationKind::Note {
        position_mm: [origin_mm[0], origin_mm[1] + 4.],
        text: format!(
            "Table origin 0,0 — {} ({} × {} holes Ø{} at {} × {})",
            report.table_name,
            g.holes[0],
            g.holes[1],
            number(g.hole_diameter_mm),
            number(g.pitch_mm[0]),
            number(g.pitch_mm[1])
        ),
    });
    // Member footprints.
    for m in &report.members {
        polygon(&m.outline, 0.5, &mut kinds);
    }
    // Fixtures with their IDs.
    for (f, a) in report.setup.fixtures.iter().zip(&report.analysis.fixtures) {
        match &a.outline {
            Outline::Circle { center, radius_mm } => kinds.push(circle(*center, *radius_mm, 0.35)),
            Outline::Polygon(p) => polygon(p, 0.35, &mut kinds),
        }
        let c = paper(a.outline.center());
        kinds.push(AnnotationKind::Note {
            position_mm: [c[0] + 1., c[1] - 1.],
            text: f.mark.trim().to_owned(),
        });
    }
    // Weld positions with mark and sequence step.
    for wld in &report.welds {
        let p = [wld.position_mm[0], wld.position_mm[1]];
        kinds.push(AnnotationKind::Draft {
            geometry: DraftGeometry::Circle {
                center: paper(p),
                radius_mm: 1.2,
            },
            line_width_mm: 0.25,
        });
        let q = paper(p);
        kinds.push(AnnotationKind::Note {
            position_mm: [q[0] + 1.8, q[1] + 3.],
            text: match wld.step {
                Some(s) => format!("{} ({s})", wld.mark),
                None => wld.mark.clone(),
            },
        });
    }
    // Fixture location table.
    let name = |i: EntityId| document.get(i).map(|e| e.name.clone()).unwrap_or_default();
    let weld_mark = |i: EntityId| {
        report
            .welds
            .iter()
            .find(|w| w.weld == i)
            .map_or_else(|| name(i), |w| w.mark.clone())
    };
    let rows: Vec<Vec<String>> = report
        .setup
        .fixtures
        .iter()
        .zip(&report.analysis.fixtures)
        .map(|(f, a)| {
            let kind = report.table.fixture(f.fixture);
            let c = a.outline.center();
            let mut notes = f.notes.clone();
            if f.placed_by == PlacedBy::Solver {
                notes = [notes.as_str(), "auto-placed"]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join("; ");
            }
            vec![
                f.mark.trim().to_owned(),
                kind.map_or(String::new(), |k| match k.kind {
                    FixtureKind::RoundPeg { outer_diameter_mm } => {
                        format!("{} (Ø{})", k.name, number(outer_diameter_mm))
                    }
                    _ => k.name.clone(),
                }),
                match f.position {
                    FixturePosition::Hole { hole, quarter_turn } => format!(
                        "{},{}{}",
                        hole[0],
                        hole[1],
                        if quarter_turn { " ⟂" } else { "" }
                    ),
                    FixturePosition::Free { angle_deg, .. } => {
                        format!("free {}°", number(angle_deg))
                    }
                },
                number(c[0]),
                number(c[1]),
                number(a.height_mm),
                f.member.map_or(String::new(), name),
                f.welds
                    .iter()
                    .map(|w| weld_mark(*w))
                    .collect::<Vec<_>>()
                    .join(" "),
                notes,
            ]
        })
        .collect();
    let row_height_mm = 5.;
    let fixture_rows = rows.len();
    kinds.push(AnnotationKind::Table {
        position_mm: table_mm,
        title: format!("Fixture locations — {}", report.setup_name),
        columns: [
            "ID", "Fixture", "Hole", "X", "Y", "Height", "Locates", "Welds", "Notes",
        ]
        .map(String::from)
        .to_vec(),
        rows,
        widths_mm: vec![9., 30., 12., 12., 12., 12., 22., 14., 40.],
        row_height_mm,
        schedule: None,
    });
    let mut below = table_mm[1] + (fixture_rows as f64 + 2.) * row_height_mm + 3.;
    if !report.welds.is_empty() {
        let holders = |w: EntityId| {
            report
                .setup
                .fixtures
                .iter()
                .filter(|f| f.welds.contains(&w))
                .map(|f| f.mark.trim().to_owned())
                .collect::<Vec<_>>()
                .join(" ")
        };
        let rows: Vec<Vec<String>> = report
            .welds
            .iter()
            .map(|w| {
                vec![
                    w.step.map_or("–".into(), |s| s.to_string()),
                    w.mark.clone(),
                    number(w.position_mm[0]),
                    number(w.position_mm[1]),
                    number(w.position_mm[2]),
                    holders(w.weld),
                    w.step_note.clone(),
                ]
            })
            .collect();
        let n = rows.len();
        kinds.push(AnnotationKind::Table {
            position_mm: [table_mm[0], below],
            title: "Weld sequence on the table".into(),
            columns: ["Step", "Weld", "X", "Y", "Z", "Fixtures", "Note"]
                .map(String::from)
                .to_vec(),
            rows,
            widths_mm: vec![10., 12., 14., 14., 12., 20., 40.],
            row_height_mm,
            schedule: None,
        });
        below += (n as f64 + 2.) * row_height_mm + 3.;
    }
    kinds.push(AnnotationKind::Note {
        position_mm: [table_mm[0], below + 2.],
        text: report.guidance.into(),
    });
    if kinds.len() as u32 > MAX_PLAN_ANNOTATIONS {
        return Err("The fixture plan is too large for one page".into());
    }
    Ok(kinds
        .into_iter()
        .enumerate()
        .map(|(i, kind)| Annotation {
            id: fixture_plan_annotation_id(report.setup_id, i as u32),
            kind,
        })
        .collect())
}
