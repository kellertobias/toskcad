//! Trim receipts earned by the independent literal trimmed-tensor reader.
//!
//! The generic families above do not cover rational helical tensor trims.
//! `owned_hanger` decodes such a file literally and proves, for every edge
//! and BOTH of its stated PCURVEs, a whole-curve position bound between the
//! 3D curve and the surface lifted through the 2D curve. That is the same
//! correspondence a generic proof establishes, so it seals the same receipt.
//! No source recipe, header or label is read, and no tolerance is widened:
//! the lift position limit is the caller's tolerance, never above 1e-7 mm.
use super::*;
use crate::step_read::owned_hanger as tensor;

fn kind(cause: tensor::Error) -> PcurveValidationError {
    PcurveValidationError {
        kind: match cause {
            tensor::Error::Invalid => ReadError::Invalid,
            tensor::Error::Limit => ReadError::Limit,
            tensor::Error::Unsupported | tensor::Error::Cancelled => ReadError::Unsupported,
        },
        disagreements: Vec::new(),
        cancelled: cause == tensor::Error::Cancelled,
    }
}

/// Seal a trim receipt for `input` from the literal trimmed-tensor reader's
/// whole-curve lifts, decoding and lifting at the caller's tolerance.
pub fn validate_tensor_lift_input<'i>(
    input: &'i str,
    tolerance: f64,
    interrupt: Option<&dyn Fn() -> bool>,
) -> std::result::Result<PcurveValidatedInput<'i>, PcurveValidationError> {
    check(tolerance.is_finite() && tolerance > 0., ReadError::Invalid)?;
    let decoded = tensor::decode(input, tensor::ReadOptions::default(), interrupt).map_err(kind)?;
    let lifts = decoded
        .surface_lifts(
            tensor::LiftOptions {
                position_limit_mm: tolerance.min(tensor::LiftOptions::default().position_limit_mm),
                ..Default::default()
            },
            interrupt,
        )
        .map_err(kind)?;
    seal_tensor_lift_receipt(input, &decoded, &lifts, tolerance, interrupt)
}

/// Seal the receipt from lifts already earned on `decoded`, itself decoded
/// from exactly `input`. Every `EDGE_CURVE` of the text must be a decoded
/// edge, every stated `PCURVE` must be one of the two lifted trims of such an
/// edge, and every lift must be within `tolerance`. Anything else is
/// unsupported here and keeps its generic refusal.
pub fn seal_tensor_lift_receipt<'i>(
    input: &'i str,
    decoded: &tensor::Decoded<'i>,
    lifts: &tensor::SurfaceLifts<'_, 'i>,
    tolerance: f64,
    interrupt: Option<&dyn Fn() -> bool>,
) -> std::result::Result<PcurveValidatedInput<'i>, PcurveValidationError> {
    check(tolerance.is_finite() && tolerance > 0., ReadError::Invalid)?;
    // The receipt names this immutable text; lifts of another decode or
    // another text prove nothing about it.
    check(
        std::ptr::eq(decoded.literal_input(), input)
            && std::ptr::eq(
                lifts.source() as *const _ as *const u8,
                decoded as *const _ as *const u8,
            ),
        ReadError::Invalid,
    )?;
    // Completeness: the lifted edges are exactly the text's edges, and the
    // text states no PCURVE beyond the two each lifted edge owns.
    let entities = part21::parse(input)?;
    let mut edges = 0_usize;
    let mut pcurves = 0_usize;
    for (id, parts) in &entities {
        if interrupt.is_some_and(|f| f()) {
            return Err(kind(tensor::Error::Cancelled));
        }
        for part in parts {
            match part.name {
                "EDGE_CURVE" => {
                    check(decoded.edges().contains_key(id), ReadError::Unsupported)?;
                    edges += 1;
                }
                "PCURVE" => pcurves += 1,
                "SEAM_CURVE" | "INTERSECTION_CURVE" => {
                    return Err(ReadError::Unsupported.into());
                }
                _ => {}
            }
        }
    }
    check(
        edges == decoded.edges().len() && edges == lifts.edges().len() && pcurves == 2 * edges,
        ReadError::Unsupported,
    )?;
    let mut deviation = 0_f64;
    for lift in lifts.edges() {
        let [position, _] = lift.field_bounds();
        let [a, b] = lift.vertex_errors_mm();
        // Each lift was earned at the reader's own limit; the receipt is
        // for `tolerance`, so every bound is checked against it here.
        check(
            position <= tolerance && a <= tolerance && b <= tolerance,
            ReadError::Unsupported,
        )?;
        deviation = deviation.max(position);
    }
    if interrupt.is_some_and(|f| f()) {
        return Err(kind(tensor::Error::Cancelled));
    }
    Ok(PcurveValidatedInput {
        input,
        tolerance,
        report: PcurveValidationReport {
            edges_checked: edges,
            pcurves_checked: pcurves,
            certified_maximum_deviation_mm: deviation,
            work_used: lifts.work_used(),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        authored_hanger_bolt::{Hanger, tests::fixture},
        step::hanger::{QualifiedExportOptions, export_qualified_hanger},
    };

    fn written(left: bool, nonbinary: bool) -> String {
        let source = Hanger::new(fixture(left, nonbinary), None).unwrap();
        export_qualified_hanger(&source, QualifiedExportOptions::default(), None)
            .unwrap()
            .into_string()
    }

    #[test]
    fn written_hanger_lifts_seal_a_complete_trim_receipt_the_generic_families_lack() {
        for (left, nonbinary) in [(false, false), (true, true)] {
            let text = written(left, nonbinary);
            // The generic families do not cover these rational helical trims.
            let generic = validate_pcurve_input(&text, 1e-7, None).unwrap_err();
            assert_eq!(generic.kind, ReadError::Unsupported);
            let receipt = validate_tensor_lift_input(&text, 1e-7, None).unwrap();
            let report = receipt.report();
            assert!(std::ptr::eq(receipt.input(), text.as_str()));
            assert_eq!(receipt.tolerance(), 1e-7);
            assert_eq!(text.matches("=EDGE_CURVE(").count(), report.edges_checked);
            assert_eq!(text.matches("=PCURVE(").count(), report.pcurves_checked);
            assert_eq!(report.pcurves_checked, 2 * report.edges_checked);
            assert!(report.edges_checked > 0 && report.work_used > 0);
            let deviation = report.certified_maximum_deviation_mm;
            assert!((0. ..=1e-7).contains(&deviation), "{deviation}");
            // The receipt is for the stated tolerance: a stricter one than the
            // proved bound is refused, never rounded down to it.
            if deviation > 0. {
                // Lifting to the stricter bound itself refuses (unsupported,
                // or over the unchanged per-edge work limit).
                let strict = validate_tensor_lift_input(&text, deviation / 2., None).unwrap_err();
                assert!(
                    matches!(strict.kind, ReadError::Unsupported | ReadError::Limit),
                    "{strict:?}"
                );
                let decoded = tensor::decode(&text, Default::default(), None).unwrap();
                let lifts = decoded.surface_lifts(Default::default(), None).unwrap();
                let refusal =
                    seal_tensor_lift_receipt(&text, &decoded, &lifts, deviation / 2., None)
                        .unwrap_err();
                assert_eq!(refusal.kind, ReadError::Unsupported);
            }
        }
    }

    #[test]
    fn tensor_lift_receipts_refuse_foreign_lifts_extra_trims_and_cancellation() {
        let text = written(false, false);
        let decoded = tensor::decode(&text, Default::default(), None).unwrap();
        let lifts = decoded.surface_lifts(Default::default(), None).unwrap();
        // Same bytes at another address: the lifts prove nothing about it.
        let copy = text.clone();
        let foreign = seal_tensor_lift_receipt(&copy, &decoded, &lifts, 1e-7, None).unwrap_err();
        assert_eq!(foreign.kind, ReadError::Invalid);
        // Lifts of a second decode of the same text are not this decode's.
        let other = tensor::decode(&text, Default::default(), None).unwrap();
        let mixed = seal_tensor_lift_receipt(&text, &other, &lifts, 1e-7, None).unwrap_err();
        assert_eq!(mixed.kind, ReadError::Invalid);
        for bad in [0., -1e-7, f64::NAN, f64::INFINITY] {
            assert_eq!(
                seal_tensor_lift_receipt(&text, &decoded, &lifts, bad, None)
                    .unwrap_err()
                    .kind,
                ReadError::Invalid
            );
        }
        // An extra, well-formed stated PCURVE that no lifted edge owns (a
        // copy of an existing one under a new identity) is unsupported here.
        let line = text
            .lines()
            .find(|l| l.contains("=PCURVE("))
            .expect("a written pcurve");
        let args = &line[line.find("=PCURVE(").unwrap()..];
        let marker = "ENDSEC;\nEND-ISO-10303-21;";
        assert!(text.ends_with(&format!("{marker}\n")));
        let extra = text.replacen(marker, &format!("#99999990{args}\n{marker}"), 1);
        assert_eq!(
            extra.matches("=PCURVE(").count(),
            text.matches("=PCURVE(").count() + 1
        );
        let decoded_extra = tensor::decode(&extra, Default::default(), None).unwrap();
        let lifts_extra = decoded_extra
            .surface_lifts(Default::default(), None)
            .unwrap();
        let refusal =
            seal_tensor_lift_receipt(&extra, &decoded_extra, &lifts_extra, 1e-7, None).unwrap_err();
        assert_eq!(refusal.kind, ReadError::Unsupported);
        assert!(!refusal.cancelled);
        // A stray EDGE_CURVE the solid never reaches is an edge without a
        // lift, and a stated SEAM_CURVE or INTERSECTION_CURVE is a trim kind
        // this reader does not prove: both stay unsupported.
        let edge = text
            .lines()
            .find(|l| l.contains("=EDGE_CURVE("))
            .expect("a written edge");
        let edge = &edge[edge.find("=EDGE_CURVE(").unwrap()..];
        let curve = text
            .lines()
            .find(|l| l.contains("=B_SPLINE_CURVE_WITH_KNOTS(") || l.contains("=PCURVE("))
            .map(|l| &l[..l.find('=').unwrap()])
            .expect("a written curve id");
        let pcurve_id = &line[..line.find('=').unwrap()];
        for stray in [
            format!("#99999991{edge}"),
            format!("#99999992=SEAM_CURVE('',{curve},({pcurve_id},{pcurve_id}),.PCURVE_S1.);"),
            format!(
                "#99999993=INTERSECTION_CURVE('',{curve},({pcurve_id},{pcurve_id}),.PCURVE_S1.);"
            ),
        ] {
            let mutated = text.replacen(marker, &format!("{stray}\n{marker}"), 1);
            let decoded = tensor::decode(&mutated, Default::default(), None).unwrap();
            let lifts = decoded.surface_lifts(Default::default(), None).unwrap();
            assert_eq!(lifts.edges().len(), decoded.edges().len());
            let refusal =
                seal_tensor_lift_receipt(&mutated, &decoded, &lifts, 1e-7, None).unwrap_err();
            assert_eq!(refusal.kind, ReadError::Unsupported, "{stray}");
            assert!(!refusal.cancelled);
        }
        // Cancellation is reported as such and seals nothing.
        let cancelled =
            seal_tensor_lift_receipt(&text, &decoded, &lifts, 1e-7, Some(&|| true)).unwrap_err();
        assert!(cancelled.cancelled);
        let cancelled = validate_tensor_lift_input(&text, 1e-7, Some(&|| true)).unwrap_err();
        assert!(cancelled.cancelled);
        // A request that arrives only after every entity was checked still
        // cancels: the receipt is sealed after the last poll, not before it.
        let entities = part21::parse(&text).unwrap().len();
        let polls = std::cell::Cell::new(0_usize);
        let late = || {
            polls.set(polls.get() + 1);
            polls.get() > entities
        };
        let cancelled =
            seal_tensor_lift_receipt(&text, &decoded, &lifts, 1e-7, Some(&late)).unwrap_err();
        assert!(cancelled.cancelled);
        assert_eq!(polls.get(), entities + 1);
        // Text that is not a literal trimmed-tensor solid keeps its refusal.
        let unrelated = validate_tensor_lift_input("ISO-10303-21;", 1e-7, None).unwrap_err();
        assert!(!unrelated.cancelled);
    }
}
