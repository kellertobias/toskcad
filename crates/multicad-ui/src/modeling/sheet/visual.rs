//! Base-sheet schematic (CAD-395): a section along the base's u axis with
//! the stock thickness, ending in a representative 90° bend that shows the
//! inside radius and the neutral axis at K × thickness, above the base plan.
//! Thickness and neutral-axis offset are read-only dimensions.
use super::super::diagram::{Diagram, Key, Line, Notation, legible};
use multicad_precision::PortableMath as _;

pub(in crate::modeling) const LENGTH: Key = "sheet.length";
pub(in crate::modeling) const WIDTH: Key = "sheet.width";
pub(in crate::modeling) const RADIUS: Key = "sheet.radius";
pub(in crate::modeling) const RADIUS_OVERRIDE: Key = "sheet.radius_override";
pub(in crate::modeling) const K_FACTOR: Key = "sheet.k_factor";
pub(in crate::modeling) const K_OVERRIDE: Key = "sheet.k_override";
pub(in crate::modeling) const ORIGIN: [Key; 3] =
    ["sheet.origin.x", "sheet.origin.y", "sheet.origin.z"];
pub(in crate::modeling) const BEND: [Key; 4] = [RADIUS_OVERRIDE, RADIUS, K_OVERRIDE, K_FACTOR];

#[derive(Clone, Copy, Debug, Default)]
pub(in crate::modeling) struct Values {
    /// Stock thickness, radius and K-factor, when stock is chosen.
    pub stock: Option<(f64, f64, f64)>,
    pub length: Option<f64>,
    pub width: Option<f64>,
    pub radius_override: bool,
    pub radius: Option<f64>,
    pub k_override: bool,
    pub k_factor: Option<f64>,
    pub reverse: bool,
    /// The base is a kept sketch region or converted solid, not a rectangle.
    pub kept_base: bool,
}

fn arc(center: [f32; 2], radius: f32, from_deg: f32, to_deg: f32) -> Vec<[f32; 2]> {
    (0..=12)
        .map(|i| {
            let a = (from_deg + (to_deg - from_deg) * i as f32 / 12.).to_radians();
            let (s, c) = a.portable_sin_cos();
            [center[0] + radius * c, center[1] + radius * s]
        })
        .collect()
}

/// A read-only dimension across the end of the leg. The ticks lie at the
/// actual offsets of the two surfaces, even when K puts them together.
fn end_dimension(d: Diagram, span: [f32; 2], end: f32, height: f32) -> Diagram {
    let mut d = d.line([span[0], height], [span[1], height], Line::Outline);
    for x in span {
        d = d.line([x, end], [x, height + 0.2], Line::Outline).line(
            [x - 0.13, height - 0.13],
            [x + 0.13, height + 0.13],
            Line::Outline,
        );
    }
    d
}

fn compact_length(mm: f64) -> String {
    let unit = crate::preferences::length_unit();
    let value = format!("{:.*}", unit.precision(), unit.from_mm(mm));
    format!(
        "{} {}",
        value.trim_end_matches('0').trim_end_matches('.'),
        unit.symbol()
    )
}

pub(in crate::modeling) fn diagram(v: &Values) -> Diagram {
    let (t_mm, stock_r, stock_k) = v.stock.unwrap_or((1., 1., 0.4));
    let t = 1.;
    let r_mm = if v.radius_override {
        v.radius.unwrap_or(stock_r)
    } else {
        stock_r
    };
    let effective_k = if v.k_override {
        v.k_factor.filter(|value| (0. ..=1.).contains(value))
    } else {
        Some(stock_k)
    };
    let k = effective_k.unwrap_or(stock_k);
    let r = legible(Some(r_mm / t_mm.max(1e-6)), 1., 0.3, 5.);
    // Material above the base face, or below it when reversed; the
    // representative bend turns up from the material's top surface.
    let b = if v.reverse { -t } else { 0. };
    let flat = 9.;
    let leg = 3.5;
    let c = [flat, b + t + r];
    let inner = arc(c, r, -90., 0.);
    let outer = arc(c, r + t, -90., 0.);
    let top = b + t + r + leg;
    let inside_x = flat + r;
    let outside_x = inside_x + t;
    let neutral_offset = k as f32 * t;
    let neutral_x = inside_x + neutral_offset;
    let neutral_y = b + t - neutral_offset;
    let neutral_arc = arc(c, r + neutral_offset, -90., 0.);
    let neutral: Vec<_> = std::iter::once([0., neutral_y])
        .chain(neutral_arc.iter().copied())
        .chain(std::iter::once([neutral_x, top]))
        .collect();
    let thickness_dim = top + 4.7;
    let offset_dim = top + 1.2;
    let mut d = Diagram::new()
        .rect(0., b, flat, b + t)
        .path(&inner, false, Line::Outline)
        .path(&outer, false, Line::Outline)
        .line([inside_x, c[1]], [inside_x, top], Line::Outline)
        .line([outside_x, c[1]], [outside_x, top], Line::Outline)
        .line([inside_x, top], [outside_x, top], Line::Outline)
        .path(&neutral, false, Line::Center);
    d = end_dimension(d, [inside_x, outside_x], top, thickness_dim);
    d = end_dimension(d, [inside_x, neutral_x], top, offset_dim);
    d = d
        .line(inner[2], [4.1, b + 5.2], Line::Outline)
        .note([2.4, b + 6.1], crate::localization::text("Inside surface"))
        .line([4.3, neutral_y], [4.3, b - 2.25], Line::Outline)
        .note([4.3, b - 3.45], crate::localization::text("Neutral axis"))
        .note(
            [inside_x + t / 2., thickness_dim + 4.1],
            crate::localization::text("Sheet thickness"),
        )
        .note(
            [inside_x + t / 2., thickness_dim + 1.3],
            match v.stock {
                Some((t, ..)) => {
                    let t = compact_length(t);
                    crate::localization::localized_format!("t {t} · stock", "t {t} · Halbzeug")
                }
                None => crate::localization::text("Choose metal sheet stock").into(),
            },
        )
        .line(
            [neutral_x, offset_dim],
            [outside_x + 2.6, offset_dim + 0.6],
            Line::Outline,
        )
        .note(
            [outside_x + 3.5, offset_dim + 1.5],
            match (v.stock, effective_k) {
                (Some(_), Some(k)) => format!("K × t = {}", compact_length(k * t_mm)),
                _ => "K × t".into(),
            },
        );
    let (r_key, r_name) = if v.radius_override {
        (RADIUS, "Inside radius")
    } else {
        (RADIUS_OVERRIDE, "Stock radius")
    };
    let (k_key, k_name) = if v.k_override {
        (K_FACTOR, "K-factor")
    } else {
        (K_OVERRIDE, "Stock K")
    };
    d = d
        .leader(
            r_key,
            inner[6],
            [outside_x + 1.8, top - 0.5],
            Notation::Radius,
            r_name,
        )
        .leader(
            k_key,
            neutral_arc[4],
            [outside_x + 2., b - 0.8],
            Notation::Length,
            k_name,
        );
    if v.kept_base {
        return d.note(
            [flat * 0.5, b - 6.1],
            crate::localization::text("Source outline"),
        );
    }
    // Base plan below the section, at its own scale.
    let l = legible(v.length, 200., 1e-3, 1e7);
    let w = legible(v.width, 100., 0.15 * l, 2. * l);
    let s = flat / l;
    let (pl, pw) = (flat, w * s);
    let y0 = -t - 5.5 - pw;
    d.dim(
        LENGTH,
        [0., b],
        [flat, b],
        -14.,
        Notation::Length,
        "Length (u)",
    )
    .rect(0., y0, pl, y0 + pw)
    .dim(
        WIDTH,
        [pl, y0],
        [pl, y0 + pw],
        22.,
        Notation::Length,
        "Width (v)",
    )
    .note(
        [pl * 0.5, y0 + pw * 0.5],
        crate::localization::text("Base plan"),
    )
}
