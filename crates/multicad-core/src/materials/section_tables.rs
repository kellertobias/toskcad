//! Standard hot-rolled section sizes (CAD-445): EN 10365 IPE, HE A, HE B,
//! UPE and UPN with their root and toe radii, so stock picked as "IPE 100"
//! is that exact section rather than a sharp-cornered approximation.
//!
//! # Sources
//!
//! The dimensions are copied, not derived. Each size names its source; both
//! sources state that they give the EN 10365:2017 dimensions.
//!
//! - [`DSTV`]: bauforumstahl e.V. / Deutscher Stahlbau-Verband DSTV,
//!   "Digitale Stahlbautabellen – Stahlprofile",
//!   <https://bauforumstahl.de/stahlbau/technische-vorgaben/digitale-stahlbautabellen/stahlprofile>,
//!   tables IPE, HEA, HEB, UPE and UPN, retrieved 2026-11-28. Areas are
//!   printed in cm² to 0.1 cm² with trailing zeros dropped ("26" is 26.0).
//! - [`ORANGE_BOOK`]: ArcelorMittal Orange Book, "Beams – Parallel flange I
//!   sections – IPE – 1. Section properties",
//!   <https://orangebook.arcelormittal.com/node/6>, retrieved 2026-11-28. Its
//!   explanatory notes (§1.1) give the dimensions of IPE, HE, UPE and UPN
//!   sections from EN 10365 and round section properties to three
//!   significant figures (§3.1). Only IPE 600, which the DSTV page does not
//!   list, comes from here.
//!
//! Every DSTV row was cross-checked against the Orange Book tables (IPE
//! node/6, HE node/16, UPE node/253, UPN node/265): all dimensions agree
//! except the UPN 320 toe radius, which the Orange Book prints as 9.0 mm
//! and DSTV as 8.8 mm (EN 10365 r2 = tf / 2 = 8.75 mm rounded); DSTV's value
//! is used. UPN 280 is left out: its tabulated area (53.3 cm² in both
//! sources) does not follow from its tabulated dimensions, which give
//! 53.42 cm² exactly, so there is no consistent row to copy.
//!
//! # Tapered flanges
//!
//! UPN flanges taper. The Orange Book notes (§3.1) define the flange
//! thickness `tf` as the thickness at a distance `u` from the flange toe:
//! `u = b / 2` with an 8 % taper for `h ≤ 300`, and `u = (b − tw) / 2` with
//! a 5 % taper for `h > 300`. The root radius `r1` joins the web to the
//! tapered inner flange face and the toe radius `r2` rounds the flange toe.
use super::ProfileShape;

/// Where a table's dimensions were copied from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TableSource {
    pub name: &'static str,
    pub url: &'static str,
    pub retrieved: &'static str,
}

/// bauforumstahl / DSTV "Digitale Stahlbautabellen" (see the module notes).
pub const DSTV: TableSource = TableSource {
    name: "bauforumstahl e.V. / DSTV, Digitale Stahlbautabellen – Stahlprofile (EN 10365:2017 dimensions)",
    url: "https://bauforumstahl.de/stahlbau/technische-vorgaben/digitale-stahlbautabellen/stahlprofile",
    retrieved: "2026-11-28",
};
/// ArcelorMittal Orange Book, IPE section properties (see the module notes).
pub const ORANGE_BOOK: TableSource = TableSource {
    name: "ArcelorMittal Orange Book, IPE section properties (EN 10365:2017 dimensions)",
    url: "https://orangebook.arcelormittal.com/node/6",
    retrieved: "2026-11-28",
};

/// A standard series of hot-rolled sections.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SectionSeries {
    /// European I beam with parallel flanges (IPE).
    Ipe,
    /// Wide-flange H beam, light series (HE A, formerly HEA).
    Hea,
    /// Wide-flange H beam, standard series (HE B, formerly HEB).
    Heb,
    /// Channel with parallel flanges (UPE).
    Upe,
    /// Channel with tapered flanges (UPN).
    Upn,
}
impl SectionSeries {
    pub const ALL: [Self; 5] = [Self::Ipe, Self::Hea, Self::Heb, Self::Upe, Self::Upn];
    /// The parametric shape the series is a size table of.
    pub fn shape(self) -> ProfileShape {
        match self {
            Self::Ipe | Self::Hea | Self::Heb => ProfileShape::Beam,
            Self::Upe | Self::Upn => ProfileShape::Channel,
        }
    }
    /// The series as a user names it, without the catalogue code.
    pub fn plain_name(self) -> &'static str {
        match self {
            Self::Ipe => "I beam",
            Self::Hea => "Light wide-flange H beam",
            Self::Heb => "Wide-flange H beam",
            Self::Upe => "Channel with parallel flanges",
            Self::Upn => "Channel with tapered flanges",
        }
    }
    /// The series code, as in its designations.
    pub fn code(self) -> &'static str {
        match self {
            Self::Ipe => "IPE",
            Self::Hea => "HE A",
            Self::Heb => "HE B",
            Self::Upe => "UPE",
            Self::Upn => "UPN",
        }
    }
}

/// The taper of a UPN flange: the inner face slopes by `slope` (rise over
/// run) toward the toe, and the tabulated flange thickness is measured
/// `from_toe_mm` from the flange toe.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlangeTaper {
    pub slope: f64,
    pub from_toe_mm: f64,
}

/// One tabulated size, dimensions in millimetres exactly as printed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TableSize {
    pub series: SectionSeries,
    /// The EN 10365 designation, e.g. "IPE 100" or "HE 200 B".
    pub designation: &'static str,
    /// h: section depth, the stock height.
    pub height_mm: f64,
    /// b: flange width, the stock width.
    pub width_mm: f64,
    /// tw: web thickness.
    pub web_mm: f64,
    /// tf: flange thickness (for UPN measured as [`FlangeTaper`] says).
    pub flange_mm: f64,
    /// r (r1): root radius between web and flange.
    pub root_radius_mm: f64,
    /// r2: toe radius of a tapered flange; none for parallel flanges.
    pub toe_radius_mm: Option<f64>,
    /// A: tabulated cross-section area in cm².
    pub area_cm2: f64,
    /// Decimal places the area is tabulated to; it is exact to half a unit
    /// of the last place.
    pub area_decimals: u8,
    pub source: TableSource,
}
impl TableSize {
    /// The flange taper of a tapered-flange channel; none for parallel
    /// flanges.
    pub fn taper(&self) -> Option<FlangeTaper> {
        (self.series == SectionSeries::Upn).then(|| {
            if self.height_mm <= 300. {
                FlangeTaper {
                    slope: 0.08,
                    from_toe_mm: self.width_mm / 2.,
                }
            } else {
                FlangeTaper {
                    slope: 0.05,
                    from_toe_mm: (self.width_mm - self.web_mm) / 2.,
                }
            }
        })
    }
    /// Profile stock of this size, supplied in bars of `length_mm`: every
    /// dimension, the radii and the designation copied from the row.
    pub fn specification(&self, length_mm: f64) -> super::StockKind {
        super::StockKind::Profile {
            saw_kerf_mm: None,
            designation: self.designation.into(),
            length_mm,
            width_mm: self.width_mm,
            height_mm: self.height_mm,
            wall_mm: Some(self.flange_mm),
            shape: self.series.shape(),
            section: None,
            corner_radius_mm: None,
            web_mm: Some(self.web_mm),
            standard_size: Some(super::StandardSize::of(self)),
        }
    }
    /// Half a unit of the last tabulated area place, in mm².
    pub fn area_rounding_mm2(&self) -> f64 {
        50. * 10f64.powi(-i32::from(self.area_decimals))
    }
}

#[allow(clippy::too_many_arguments)]
const fn size(
    series: SectionSeries,
    designation: &'static str,
    height_mm: f64,
    width_mm: f64,
    web_mm: f64,
    flange_mm: f64,
    root_radius_mm: f64,
    toe_radius_mm: Option<f64>,
    area_cm2: f64,
    area_decimals: u8,
    source: TableSource,
) -> TableSize {
    TableSize {
        series,
        designation,
        height_mm,
        width_mm,
        web_mm,
        flange_mm,
        root_radius_mm,
        toe_radius_mm,
        area_cm2,
        area_decimals,
        source,
    }
}

use SectionSeries::*;
/// Every tabulated size: series in [`SectionSeries::ALL`] order, each by
/// increasing depth. Columns: series, designation, h, b, tw, tf, r (r1),
/// r2, A [cm²], A decimals, source.
pub const TABLE_SIZES: &[TableSize] = &[
    // IPE
    size(Ipe, "IPE 80", 80., 46., 3.8, 5.2, 5., None, 7.6, 1, DSTV),
    size(Ipe, "IPE 100", 100., 55., 4.1, 5.7, 7., None, 10.3, 1, DSTV),
    size(Ipe, "IPE 120", 120., 64., 4.4, 6.3, 7., None, 13.2, 1, DSTV),
    size(Ipe, "IPE 140", 140., 73., 4.7, 6.9, 7., None, 16.4, 1, DSTV),
    size(Ipe, "IPE 160", 160., 82., 5., 7.4, 9., None, 20.1, 1, DSTV),
    size(Ipe, "IPE 180", 180., 91., 5.3, 8., 9., None, 23.9, 1, DSTV),
    size(
        Ipe, "IPE 200", 200., 100., 5.6, 8.5, 12., None, 28.5, 1, DSTV,
    ),
    size(
        Ipe, "IPE 220", 220., 110., 5.9, 9.2, 12., None, 33.4, 1, DSTV,
    ),
    size(
        Ipe, "IPE 240", 240., 120., 6.2, 9.8, 15., None, 39.1, 1, DSTV,
    ),
    size(
        Ipe, "IPE 270", 270., 135., 6.6, 10.2, 15., None, 45.9, 1, DSTV,
    ),
    size(
        Ipe, "IPE 300", 300., 150., 7.1, 10.7, 15., None, 53.8, 1, DSTV,
    ),
    size(
        Ipe, "IPE 330", 330., 160., 7.5, 11.5, 18., None, 62.6, 1, DSTV,
    ),
    size(
        Ipe, "IPE 360", 360., 170., 8., 12.7, 18., None, 72.7, 1, DSTV,
    ),
    size(
        Ipe, "IPE 400", 400., 180., 8.6, 13.5, 21., None, 84.5, 1, DSTV,
    ),
    size(
        Ipe, "IPE 450", 450., 190., 9.4, 14.6, 21., None, 98.8, 1, DSTV,
    ),
    size(
        Ipe, "IPE 500", 500., 200., 10.2, 16., 21., None, 115.5, 1, DSTV,
    ),
    size(
        Ipe, "IPE 550", 550., 210., 11.1, 17.2, 24., None, 134.4, 1, DSTV,
    ),
    size(
        Ipe,
        "IPE 600",
        600.0,
        220.0,
        12.0,
        19.0,
        24.0,
        None,
        156.,
        0,
        ORANGE_BOOK,
    ),
    // HEA
    size(Hea, "HE 100 A", 96., 100., 5., 8., 12., None, 21.2, 1, DSTV),
    size(
        Hea, "HE 120 A", 114., 120., 5., 8., 12., None, 25.3, 1, DSTV,
    ),
    size(
        Hea, "HE 140 A", 133., 140., 5.5, 8.5, 12., None, 31.4, 1, DSTV,
    ),
    size(
        Hea, "HE 160 A", 152., 160., 6., 9., 15., None, 38.8, 1, DSTV,
    ),
    size(
        Hea, "HE 180 A", 171., 180., 6., 9.5, 15., None, 45.3, 1, DSTV,
    ),
    size(
        Hea, "HE 200 A", 190., 200., 6.5, 10., 18., None, 53.8, 1, DSTV,
    ),
    size(
        Hea, "HE 220 A", 210., 220., 7., 11., 18., None, 64.3, 1, DSTV,
    ),
    size(
        Hea, "HE 240 A", 230., 240., 7.5, 12., 21., None, 76.8, 1, DSTV,
    ),
    size(
        Hea, "HE 260 A", 250., 260., 7.5, 12.5, 24., None, 86.8, 1, DSTV,
    ),
    size(
        Hea, "HE 280 A", 270., 280., 8., 13., 24., None, 97.3, 1, DSTV,
    ),
    size(
        Hea, "HE 300 A", 290., 300., 8.5, 14., 27., None, 112.5, 1, DSTV,
    ),
    size(
        Hea, "HE 320 A", 310., 300., 9., 15.5, 27., None, 124.4, 1, DSTV,
    ),
    size(
        Hea, "HE 340 A", 330., 300., 9.5, 16.5, 27., None, 133.5, 1, DSTV,
    ),
    size(
        Hea, "HE 360 A", 350., 300., 10., 17.5, 27., None, 142.8, 1, DSTV,
    ),
    size(
        Hea, "HE 400 A", 390., 300., 11., 19., 27., None, 159., 1, DSTV,
    ),
    size(
        Hea, "HE 450 A", 440., 300., 11.5, 21., 27., None, 178., 1, DSTV,
    ),
    size(
        Hea, "HE 500 A", 490., 300., 12., 23., 27., None, 197.5, 1, DSTV,
    ),
    size(
        Hea, "HE 550 A", 540., 300., 12.5, 24., 27., None, 211.8, 1, DSTV,
    ),
    size(
        Hea, "HE 600 A", 590., 300., 13., 25., 27., None, 226.5, 1, DSTV,
    ),
    size(
        Hea, "HE 650 A", 640., 300., 13.5, 26., 27., None, 241.6, 1, DSTV,
    ),
    size(
        Hea, "HE 700 A", 690., 300., 14.5, 27., 27., None, 260.5, 1, DSTV,
    ),
    size(
        Hea, "HE 800 A", 790., 300., 15., 28., 30., None, 285.8, 1, DSTV,
    ),
    size(
        Hea, "HE 900 A", 890., 300., 16., 30., 30., None, 320.5, 1, DSTV,
    ),
    size(
        Hea,
        "HE 1000 A",
        990.,
        300.,
        16.5,
        31.,
        30.,
        None,
        346.8,
        1,
        DSTV,
    ),
    // HEB
    size(
        Heb, "HE 100 B", 100., 100., 6., 10., 12., None, 26., 1, DSTV,
    ),
    size(
        Heb, "HE 120 B", 120., 120., 6.5, 11., 12., None, 34., 1, DSTV,
    ),
    size(
        Heb, "HE 140 B", 140., 140., 7., 12., 12., None, 43., 1, DSTV,
    ),
    size(
        Heb, "HE 160 B", 160., 160., 8., 13., 15., None, 54.3, 1, DSTV,
    ),
    size(
        Heb, "HE 180 B", 180., 180., 8.5, 14., 15., None, 65.3, 1, DSTV,
    ),
    size(
        Heb, "HE 200 B", 200., 200., 9., 15., 18., None, 78.1, 1, DSTV,
    ),
    size(
        Heb, "HE 220 B", 220., 220., 9.5, 16., 18., None, 91., 1, DSTV,
    ),
    size(
        Heb, "HE 240 B", 240., 240., 10., 17., 21., None, 106., 1, DSTV,
    ),
    size(
        Heb, "HE 260 B", 260., 260., 10., 17.5, 24., None, 118.4, 1, DSTV,
    ),
    size(
        Heb, "HE 280 B", 280., 280., 10.5, 18., 24., None, 131.4, 1, DSTV,
    ),
    size(
        Heb, "HE 300 B", 300., 300., 11., 19., 27., None, 149.1, 1, DSTV,
    ),
    size(
        Heb, "HE 320 B", 320., 300., 11.5, 20.5, 27., None, 161.3, 1, DSTV,
    ),
    size(
        Heb, "HE 340 B", 340., 300., 12., 21.5, 27., None, 170.9, 1, DSTV,
    ),
    size(
        Heb, "HE 360 B", 360., 300., 12.5, 22.5, 27., None, 180.6, 1, DSTV,
    ),
    size(
        Heb, "HE 400 B", 400., 300., 13.5, 24., 27., None, 197.8, 1, DSTV,
    ),
    size(
        Heb, "HE 450 B", 450., 300., 14., 26., 27., None, 218., 1, DSTV,
    ),
    size(
        Heb, "HE 500 B", 500., 300., 14.5, 28., 27., None, 238.6, 1, DSTV,
    ),
    size(
        Heb, "HE 550 B", 550., 300., 15., 29., 27., None, 254.1, 1, DSTV,
    ),
    size(
        Heb, "HE 600 B", 600., 300., 15.5, 30., 27., None, 270., 1, DSTV,
    ),
    size(
        Heb, "HE 650 B", 650., 300., 16., 31., 27., None, 286.3, 1, DSTV,
    ),
    size(
        Heb, "HE 700 B", 700., 300., 17., 32., 27., None, 306.4, 1, DSTV,
    ),
    size(
        Heb, "HE 800 B", 800., 300., 17.5, 33., 30., None, 334.2, 1, DSTV,
    ),
    size(
        Heb, "HE 900 B", 900., 300., 18.5, 35., 30., None, 371.3, 1, DSTV,
    ),
    size(
        Heb,
        "HE 1000 B",
        1000.,
        300.,
        19.,
        36.,
        30.,
        None,
        400.,
        1,
        DSTV,
    ),
    // UPE
    size(Upe, "UPE 80", 80., 50., 4., 7., 10., None, 10.1, 1, DSTV),
    size(
        Upe, "UPE 100", 100., 55., 4.5, 7.5, 10., None, 12.5, 1, DSTV,
    ),
    size(Upe, "UPE 120", 120., 60., 5., 8., 12., None, 15.4, 1, DSTV),
    size(Upe, "UPE 140", 140., 65., 5., 9., 12., None, 18.4, 1, DSTV),
    size(
        Upe, "UPE 160", 160., 70., 5.5, 9.5, 12., None, 21.7, 1, DSTV,
    ),
    size(
        Upe, "UPE 180", 180., 75., 5.5, 10.5, 12., None, 25.1, 1, DSTV,
    ),
    size(Upe, "UPE 200", 200., 80., 6., 11., 13., None, 29., 1, DSTV),
    size(
        Upe, "UPE 220", 220., 85., 6.5, 12., 13., None, 33.9, 1, DSTV,
    ),
    size(
        Upe, "UPE 240", 240., 90., 7., 12.5, 15., None, 38.5, 1, DSTV,
    ),
    size(
        Upe, "UPE 270", 270., 95., 7.5, 13.5, 15., None, 44.8, 1, DSTV,
    ),
    size(
        Upe, "UPE 300", 300., 100., 9.5, 15., 15., None, 56.6, 1, DSTV,
    ),
    size(
        Upe, "UPE 330", 330., 105., 11., 16., 18., None, 67.8, 1, DSTV,
    ),
    size(
        Upe, "UPE 360", 360., 110., 12., 17., 18., None, 77.9, 1, DSTV,
    ),
    size(
        Upe, "UPE 400", 400., 115., 13.5, 18., 18., None, 91.9, 1, DSTV,
    ),
    // UPN
    size(Upn, "UPN 50", 50., 38., 5., 7., 7., Some(3.5), 7.1, 1, DSTV),
    size(
        Upn,
        "UPN 65",
        65.,
        42.,
        5.5,
        7.5,
        7.5,
        Some(4.),
        9.,
        1,
        DSTV,
    ),
    size(Upn, "UPN 80", 80., 45., 6., 8., 8., Some(4.), 11., 1, DSTV),
    size(
        Upn,
        "UPN 100",
        100.,
        50.,
        6.,
        8.5,
        8.5,
        Some(4.5),
        13.5,
        1,
        DSTV,
    ),
    size(
        Upn,
        "UPN 120",
        120.,
        55.,
        7.,
        9.,
        9.,
        Some(4.5),
        17.,
        1,
        DSTV,
    ),
    size(
        Upn,
        "UPN 140",
        140.,
        60.,
        7.,
        10.,
        10.,
        Some(5.),
        20.4,
        1,
        DSTV,
    ),
    size(
        Upn,
        "UPN 160",
        160.,
        65.,
        7.5,
        10.5,
        10.5,
        Some(5.5),
        24.,
        1,
        DSTV,
    ),
    size(
        Upn,
        "UPN 180",
        180.,
        70.,
        8.,
        11.,
        11.,
        Some(5.5),
        28.,
        1,
        DSTV,
    ),
    size(
        Upn,
        "UPN 200",
        200.,
        75.,
        8.5,
        11.5,
        11.5,
        Some(6.),
        32.2,
        1,
        DSTV,
    ),
    size(
        Upn,
        "UPN 220",
        220.,
        80.,
        9.,
        12.5,
        12.5,
        Some(6.5),
        37.4,
        1,
        DSTV,
    ),
    size(
        Upn,
        "UPN 240",
        240.,
        85.,
        9.5,
        13.,
        13.,
        Some(6.5),
        42.3,
        1,
        DSTV,
    ),
    size(
        Upn,
        "UPN 260",
        260.,
        90.,
        10.,
        14.,
        14.,
        Some(7.),
        48.3,
        1,
        DSTV,
    ),
    // UPN 280 is left out: its tabulated area (53.3 cm² in both sources)
    // does not follow from its tabulated dimensions (53.42 cm² exact).
    size(
        Upn,
        "UPN 300",
        300.,
        100.,
        10.,
        16.,
        16.,
        Some(8.),
        58.8,
        1,
        DSTV,
    ),
    size(
        Upn,
        "UPN 320",
        320.,
        100.,
        14.,
        17.5,
        17.5,
        Some(8.8),
        75.8,
        1,
        DSTV,
    ),
    size(
        Upn,
        "UPN 350",
        350.,
        100.,
        14.,
        16.,
        16.,
        Some(8.),
        77.3,
        1,
        DSTV,
    ),
    size(
        Upn,
        "UPN 380",
        380.,
        102.,
        13.5,
        16.,
        16.,
        Some(8.),
        80.4,
        1,
        DSTV,
    ),
    size(
        Upn,
        "UPN 400",
        400.,
        110.,
        14.,
        18.,
        18.,
        Some(9.),
        91.5,
        1,
        DSTV,
    ),
];

/// All standard sizes.
pub fn table_sizes() -> &'static [TableSize] {
    TABLE_SIZES
}
/// The sizes of one series, by increasing depth.
pub fn series_sizes(series: SectionSeries) -> impl Iterator<Item = &'static TableSize> {
    TABLE_SIZES.iter().filter(move |s| s.series == series)
}
/// The series that are size tables of a parametric shape.
pub fn series_for(shape: ProfileShape) -> impl Iterator<Item = SectionSeries> {
    SectionSeries::ALL
        .into_iter()
        .filter(move |s| s.shape() == shape)
}
/// Look up a size by designation. Case, spaces and the older "HEA"/"HEB"
/// spellings are accepted: "IPE100", "hea 200" and "HE 200 A" are the same.
pub fn table_size(designation: &str) -> Option<&'static TableSize> {
    let key = normalized(designation);
    TABLE_SIZES
        .iter()
        .find(|s| normalized(s.designation) == key)
}
fn normalized(designation: &str) -> String {
    let compact: String = designation
        .chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_uppercase)
        .collect();
    for (old, letter) in [("HEA", 'A'), ("HEB", 'B')] {
        if let Some(number) = compact.strip_prefix(old)
            && !number.is_empty()
            && number.chars().all(|c| c.is_ascii_digit())
        {
            return format!("HE{number}{letter}");
        }
    }
    compact
}

#[cfg(test)]
mod tests;
