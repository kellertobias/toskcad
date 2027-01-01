//! Supplier checks for individual, as-formed sheet designs. No unfolding,
//! tessellation or adjustment to nominal stock happens here.
use super::{Document, EntityId, Model, SheetStepEvidence};
use crate::sheet_metal::{bend_records, measured_thickness};
use multicad_core::model::{self, ResolvedCutout, ResolvedShape};
use multicad_kernel::Solid;

// JLCCNC file specification §1.2 and fabrication guidelines §2.4.
// The guide lists 0.8 stock without specifying an outer bend radius.
const STOCK: &[(f64, Option<f64>)] = &[
    (0.5, Some(1.2)),
    (0.8, None),
    (1., Some(1.8)),
    (1.2, Some(2.)),
    (1.5, Some(2.75)),
    (2., Some(3.7)),
    (2.5, Some(5.)),
    (3., Some(6.)),
    (4., Some(8.)),
    (5., Some(10.)),
    (6., Some(12.)),
];

fn stock_radius(thickness: f64) -> Result<Option<f64>, String> {
    STOCK.iter().find(|(t,_)| (t-thickness).abs()<1e-6).map(|(_,r)| *r)
        .ok_or_else(|| format!("{thickness} mm is not a listed JLCPCB sheet thickness. Choose listed stock or use ordinary STEP."))
}

pub(super) fn check(
    document: &Document,
    model: &Model,
    part: EntityId,
    producer: EntityId,
    solid: &Solid,
    count: u32,
) -> Result<SheetStepEvidence, String> {
    if count != 1 {
        return Err("Select a single connected sheet solid.".into());
    }
    let feature = model::sheet_feature(document, part)
        .ok_or("Select a sheet-metal part. Use ordinary STEP for other parts.")?;
    // Only the final producer can attest to the current thickness. Never
    // substitute an earlier layout after a generic solid edit.
    let layout = model
        .snapshot()
        .sheet_layouts
        .get(&producer)
        .filter(|_| model::sheet_profile_head(document, part) == Some(producer))
        .ok_or(
            "The current solid has no matching sheet layout. Use sheet features or ordinary STEP.",
        )?;
    let thickness_mm = layout.thickness_mm;
    let radius = stock_radius(thickness_mm)?;
    if (measured_thickness(solid, layout)? - thickness_mm).abs() > 1e-3 {
        return Err("Measured base thickness differs from the sheet stock.".into());
    }
    let source = model::read_sheet(document, feature).map_err(|e| e.to_string())?;
    let stock = document
        .get(source.stock)
        .ok_or("Missing sheet stock")?
        .name
        .clone();
    let bends = bend_records(layout);
    let mut warnings = Vec::new();
    if let Some(web) = layout
        .flanges
        .iter()
        .filter_map(|f| f.flange.jog_web_mm())
        .min_by(f64::total_cmp)
    {
        warnings.push(format!("The shortest straight between opposite bends is {web:.3} mm. Confirm die clearance with JLCPCB."));
    }
    if !source.welds.is_empty() {
        warnings.push(
            "Weld marks are annotations. Supply a drawing showing the complete weld paths.".into(),
        );
    }
    if !source.etchings.is_empty() {
        warnings.push(
            "Export separate laser artwork for each marked side in its folded face view.".into(),
        );
    }
    if let Some(outer) = radius {
        if bends
            .iter()
            .any(|b| (b.inside_radius_mm + thickness_mm - outer).abs() > 1e-6)
        {
            warnings.push(format!("Check bend tooling. JLCPCB lists an outside radius of {outer} mm for this thickness."));
        }
    } else if !bends.is_empty() {
        warnings.push("Confirm the outside bend radius with JLCPCB for this stock.".into());
    }
    if layout
        .patterns
        .iter()
        .any(|p| matches!(p.preset, model::ResolvedPreset::Captive(_)))
    {
        warnings.push("Captive fasteners are separate parts. Provide installation drawings with attachment, side and position. Welded studs have no mounting hole.".into());
    } else if !layout.patterns.is_empty() {
        warnings.push(
            "Mounting holes only. Installed hardware needs a separate manufacturing review.".into(),
        );
    }
    check_holes(&layout.cutouts, thickness_mm, &mut warnings);
    Ok(SheetStepEvidence {
        thickness_mm,
        bends: bends.len(),
        stock,
        warnings,
    })
}

// Explicit circular cutouts and receiving holes share local coordinates only
// on the same face. Arbitrary sketch profiles still need a drawing review.
fn check_holes(cutouts: &[ResolvedCutout], thickness: f64, warnings: &mut Vec<String>) {
    let minimum = (thickness / 2.).max(1.);
    let mut small = false;
    let mut close = false;
    for (i, hole) in cutouts.iter().enumerate() {
        let ResolvedShape::Circle {
            center: [x, y],
            diameter_mm: d,
        } = hole.shape
        else {
            continue;
        };
        small |= d + 1e-6 < minimum;
        if !close {
            close = cutouts[..i].iter().any(|other| {
                let ResolvedShape::Circle {
                    center: [a, b],
                    diameter_mm: e,
                } = other.shape
                else {
                    return false;
                };
                let distance = (d + e) / 2. + 1. - 1e-6;
                hole.face == other.face
                    && (x - a) * (x - a) + (y - b) * (y - b) < distance * distance
            });
        }
    }
    if small {
        warnings.push(format!(
            "A round hole is smaller than the {minimum} mm cutting minimum."
        ));
    }
    if close {
        warnings.push("Round holes have less than 1 mm of metal between them.".into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use multicad_core::model::{CutoutFace, CutoutSource};
    #[test]
    fn stock_table_never_rounds_a_custom_gauge_into_a_quote() {
        assert_eq!(stock_radius(1.5), Ok(Some(2.75)));
        assert_eq!(stock_radius(0.8), Ok(None));
        assert!(stock_radius(1.51).is_err());
    }
    #[test]
    fn holes_compare_clearance_on_the_same_face_only() {
        let hole = |x, face| ResolvedCutout {
            face,
            source: CutoutSource::Cutout { index: 0 },
            shape: ResolvedShape::Circle {
                center: [x, 0.],
                diameter_mm: 1.,
            },
        };
        let mut warnings = Vec::new();
        let base = hole(0., CutoutFace::Base);
        check_holes(
            &[
                base,
                hole(2., CutoutFace::Base),
                hole(0., CutoutFace::Flange { index: 0 }),
            ],
            2.,
            &mut warnings,
        );
        assert!(warnings.is_empty());
        check_holes(&[base, hole(1.99, CutoutFace::Base)], 3., &mut warnings);
        assert_eq!(warnings.len(), 2);
    }
}
