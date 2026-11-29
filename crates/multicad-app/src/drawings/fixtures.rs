//! Native fixture-setup evaluation for the Drawings fixture editor
//! (CAD-102): the setup report, the auto-solver and plan annotations, built
//! on a model worker from the requested source snapshot.
use multicad_core::{document::Document, model::FixturePosition};
use multicad_model::{Model, ModelError, PlanPlacement, fixture_plan_annotations};
use multicad_ui::drawings::{FixtureOutcome, FixtureRequest};

fn number(v: f64) -> String {
    let s = format!("{v:.1}");
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}
pub(super) fn build(
    document: &Document,
    model: &Model,
    request: &FixtureRequest,
) -> Result<FixtureOutcome, ModelError> {
    let report = model.fixture_report(document, request.setup)?;
    let name = |i| document.get(i).map(|e| e.name.clone()).unwrap_or_default();
    let fixtures = report
        .setup
        .fixtures
        .iter()
        .zip(&report.analysis.fixtures)
        .map(|(f, a)| {
            let kind = report
                .table
                .fixture(f.fixture)
                .map(|k| k.name.clone())
                .unwrap_or_default();
            let at = match f.position {
                FixturePosition::Hole { hole, .. } => format!("hole {},{}", hole[0], hole[1]),
                FixturePosition::Free { .. } => {
                    let c = a.outline.center();
                    format!("at {}, {}", number(c[0]), number(c[1]))
                }
            };
            let contacts: Vec<String> = a.contacts.iter().map(|c| name(c.part)).collect();
            format!(
                "{} {kind} · {at} · h {} · {}",
                f.mark.trim(),
                number(a.height_mm),
                if contacts.is_empty() {
                    "no contact".into()
                } else {
                    format!("holds {}", contacts.join(", "))
                }
            )
        })
        .collect();
    let solved = request
        .solve
        .then(|| model.solve_fixture_setup(document, request.setup, true))
        .transpose()?
        .map(|s| s.fixtures);
    let plan = request
        .plan
        .map(|p| {
            fixture_plan_annotations(
                document,
                &report,
                PlanPlacement {
                    origin_mm: p.origin_mm,
                    scale: p.scale,
                    table_mm: p.table_mm,
                },
            )
            .map_err(|message| ModelError {
                entity: Some(request.setup),
                message,
            })
        })
        .transpose()?;
    let o = &report.analysis.objective;
    Ok(FixtureOutcome {
        fixtures,
        findings: report
            .findings
            .iter()
            .chain(&report.analysis.findings)
            .cloned()
            .collect(),
        members: report.members.len(),
        welds: report.welds.len(),
        missing_contacts: o.missing_contacts,
        total_spread: o.total_spread(),
        total_gap_mm: o.total_gap_mm,
        fixtures_used: o.fixtures_used,
        solved,
        plan,
    })
}
