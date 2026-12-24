use crate::document::{Definition, Document, DocumentError, Entity, EntityData, EntityId, Link};
use crate::project_file::ContentHash;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Appearance {
    pub color_rgba: [u8; 4],
    pub roughness: f64,
    pub metallic: f64,
}
impl Default for Appearance {
    fn default() -> Self {
        Self {
            color_rgba: [137, 174, 199, 255],
            roughness: 0.6,
            metallic: 0.0,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HatchPattern {
    None,
    Lines,
    Cross,
    Alternating,
    Solid,
    Dots,
    SmallCrosses,
    Brick,
    Concrete,
    Grass,
}
impl HatchPattern {
    pub const ALL: [Self; 10] = [
        Self::None,
        Self::Lines,
        Self::Alternating,
        Self::Cross,
        Self::Solid,
        Self::Dots,
        Self::SmallCrosses,
        Self::Brick,
        Self::Concrete,
        Self::Grass,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "No hatch",
            Self::Lines => "Parallel lines",
            Self::Alternating => "Alternating solid and dotted lines",
            Self::Cross => "Crosshatch",
            Self::Solid => "Solid fill",
            Self::Dots => "Dots",
            Self::SmallCrosses => "Small crosses",
            Self::Brick => "Brick",
            Self::Concrete => "Concrete",
            Self::Grass => "Grass",
        }
    }
}
/// Paper-space distances in millimeters; angle measured counterclockwise.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HatchStyle {
    pub pattern: HatchPattern,
    pub angle_deg: f64,
    pub spacing_mm: f64,
    pub line_width_mm: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_rgb: Option<[u8; 3]>,
}
impl Default for HatchStyle {
    fn default() -> Self {
        Self {
            pattern: HatchPattern::Lines,
            angle_deg: 45.0,
            spacing_mm: 3.0,
            line_width_mm: 0.18,
            color_rgb: None,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Grain {
    None,
    AlongLength,
    AcrossLength,
}
/// Cross-section family of profile stock. Width and height are the section
/// bounding box; `wall_mm` is the tube wall, the leg thickness of an angle,
/// or the flange thickness of a channel, T or I/H section, whose web
/// thickness is `web_mm`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProfileShape {
    /// Square or rectangular hollow section (SHS/RHS) with a wall, or a
    /// solid flat/square bar without one.
    #[default]
    Rectangular,
    /// Circular hollow section (CHS) with a wall, or a round bar without one.
    /// Width and height are both the outside diameter.
    Round,
    /// Angle (L) section: legs of width and height, wall = leg thickness.
    Angle,
    /// Standard item Line 8, article 0.0.026.03, with four open grooves.
    #[serde(rename = "item_line_8_40x40")]
    ItemLine8_40x40,
    /// A custom cross-section drawn as a constraint sketch (CAD-385). Width
    /// and height are its exact bounding box; the stock owns the sketch.
    Sketch,
    /// Channel (U/C) section, sharp corners (CAD-434): a web of `web_mm`
    /// along the height on the −x side, flanges of `wall_mm` along the width.
    Channel,
    /// T section, sharp corners: a flange of `wall_mm` across the full width
    /// at +y, a centred web of `web_mm` below it.
    Tee,
    /// I/H section, sharp corners: flanges of `wall_mm` across the full width
    /// at both ends of the height, a centred web of `web_mm` between them.
    Beam,
}

/// A standard section size of profile stock (CAD-445): the EN 10365
/// designation and the radii copied from its table row, so the stored stock
/// states every dimension of its section.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StandardSize {
    /// The table designation, e.g. "IPE 100".
    pub designation: String,
    /// r (r1): root radius between web and flange.
    pub root_radius_mm: f64,
    /// r2: toe radius of a tapered flange; none for parallel flanges.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub toe_radius_mm: Option<f64>,
}
impl StandardSize {
    /// The size as stored for a table row.
    pub fn of(size: &super::TableSize) -> Self {
        Self {
            designation: size.designation.into(),
            root_radius_mm: size.root_radius_mm,
            toe_radius_mm: size.toe_radius_mm,
        }
    }
}
/// Required by files with profile stock picked from a standard size table.
pub const STANDARD_SECTION_PROFILE_CAPABILITY: &str = "materials.profile.standard_section.1";

/// Why a standard size does not describe this profile, if it does not: the
/// designation must name a table row of this shape, and the stored
/// dimensions and radii must be that row's.
#[allow(clippy::too_many_arguments)]
pub fn standard_size_problem(
    shape: ProfileShape,
    width_mm: f64,
    height_mm: f64,
    flange_mm: Option<f64>,
    web_mm: Option<f64>,
    corner_radius_mm: Option<f64>,
    size: &StandardSize,
) -> Option<String> {
    let Some(row) = super::table_size(&size.designation) else {
        return Some(format!(
            "\"{}\" is not a standard size; pick one from the IPE, HE A, HE B, UPE or UPN tables",
            size.designation
        ));
    };
    if row.series.shape() != shape {
        return Some(format!(
            "{} is {} section, not {}",
            row.designation,
            row.series.shape().open_section_name().unwrap_or("another"),
            shape.open_section_name().unwrap_or("this shape")
        ));
    }
    if size.designation != row.designation
        || [width_mm, height_mm] != [row.width_mm, row.height_mm]
        || flange_mm != Some(row.flange_mm)
        || web_mm != Some(row.web_mm)
        || size.root_radius_mm != row.root_radius_mm
        || size.toe_radius_mm != row.toe_radius_mm
        || corner_radius_mm.is_some()
    {
        return Some(format!(
            "The stock dimensions differ from the {} table row; pick the size again or choose a custom size",
            row.designation
        ));
    }
    None
}

pub const SKETCH_PROFILE_CAPABILITY: &str = "materials.profile.sketch_section.1";

/// The canonical, editable source of a sketch-based profile section. The
/// stored point positions are the solved geometry (see
/// `model::resolve_sketch_section`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProfileSketch {
    pub sketch: crate::constraint_sketch::Sketch,
}
/// Bounding-box agreement between the stored stock size and its sketch.
pub const SKETCH_PROFILE_SIZE_TOLERANCE_MM: f64 = 1e-9;

pub const ITEM_LINE_8_PROFILE_CAPABILITY: &str = "materials.profile.item_line_8_40x40.1";
/// Required by files with parametric channel, T or I/H profile stock.
pub const OPEN_SECTION_PROFILE_CAPABILITY: &str = "materials.profile.channel_tee_beam.1";
/// Required by files whose rectangular profile stock has rounded corners.
pub const CORNER_RADIUS_PROFILE_CAPABILITY: &str = "materials.profile.corner_radius.1";

/// Why an outside corner radius cannot be used on this section, if it cannot.
/// The radius must be positive and fit the smaller side; for a tube the
/// derived inside radius (outside radius less the wall) then always fits the
/// bore, so the wall needs no separate limit beyond `2 × wall < side`.
pub fn corner_radius_problem(
    shape: ProfileShape,
    width_mm: f64,
    height_mm: f64,
    wall_mm: Option<f64>,
    radius_mm: f64,
) -> Option<String> {
    if shape != ProfileShape::Rectangular {
        return Some("Only rectangular tubes and bars have a corner radius".into());
    }
    if !radius_mm.is_finite() || radius_mm <= 0. {
        return Some("Enter a corner radius above 0 mm, or leave the corners sharp".into());
    }
    let limit = width_mm.min(height_mm) / 2.;
    if radius_mm > limit {
        return Some(format!(
            "The corner radius can be at most half the smaller side ({limit} mm)"
        ));
    }
    if let Some(t) =
        wall_mm.filter(|t| t.is_finite() && *t > 0. && t * 2. <= width_mm.min(height_mm))
    {
        let inner = radius_mm - t;
        if inner > (width_mm.min(height_mm) - 2. * t) / 2. {
            return Some(format!(
                "The inside radius ({inner} mm = radius − wall) does not fit the bore"
            ));
        }
    }
    None
}
/// The inside corner radius of a hollow rectangular section: the outside
/// radius less the wall, or none (a sharp inside corner) when not positive.
pub fn inner_corner_radius(radius_mm: Option<f64>, wall_mm: Option<f64>) -> Option<f64> {
    let (r, t) = (radius_mm?, wall_mm?);
    (r - t > 0.).then_some(r - t)
}
/// Why a flange/web pair cannot shape this section, if it cannot. Channel,
/// T and I/H sections need both thicknesses; every other shape has no web.
pub fn web_problem(
    shape: ProfileShape,
    width_mm: f64,
    height_mm: f64,
    flange_mm: Option<f64>,
    web_mm: Option<f64>,
) -> Option<String> {
    if !shape.has_web() {
        return web_mm.map(|_| "Only channel, T and I/H sections have a web thickness".into());
    }
    let name = shape.open_section_name().unwrap_or("section");
    let (Some(tf), Some(tw)) = (flange_mm, web_mm) else {
        return Some(format!("Give a flange and a web thickness for {name}"));
    };
    if ![tf, tw].into_iter().all(|v| v.is_finite() && v > 0.) {
        return Some("Enter flange and web thicknesses above 0 mm".into());
    }
    if tw >= width_mm {
        return Some(format!(
            "The web must be thinner than the width ({width_mm} mm)"
        ));
    }
    let flanges = if shape == ProfileShape::Tee { 1. } else { 2. };
    if flanges * tf >= height_mm {
        return Some(if flanges == 1. {
            format!("The flange must be thinner than the height ({height_mm} mm)")
        } else {
            format!(
                "Both flanges must fit the height: flange thickness under {} mm",
                height_mm / 2.
            )
        });
    }
    None
}
impl ProfileShape {
    pub fn is_rectangular(&self) -> bool {
        *self == Self::Rectangular
    }
    /// Channel, T and I/H sections: a flange thickness (`wall_mm`) and a web
    /// thickness (`web_mm`).
    pub fn has_web(&self) -> bool {
        matches!(self, Self::Channel | Self::Tee | Self::Beam)
    }
    /// The plain name of a channel, T or I/H section with its article, as
    /// used in refusals: "a channel", "a T section", "an I/H beam".
    pub fn open_section_name(&self) -> Option<&'static str> {
        match self {
            Self::Channel => Some("a channel"),
            Self::Tee => Some("a T section"),
            Self::Beam => Some("an I/H beam"),
            _ => None,
        }
    }
}
/// The saw kerf of profile stock that sets none (CAD-443).
pub const DEFAULT_SAW_KERF_MM: f64 = 3.;
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum StockKind {
    Panel {
        thickness_mm: f64,
        length_mm: f64,
        width_mm: f64,
        grain: Grain,
    },
    Sheet {
        thickness_mm: f64,
        length_mm: f64,
        width_mm: f64,
        inside_bend_radius_mm: f64,
        k_factor: f64,
    },
    Profile {
        designation: String,
        length_mm: f64,
        width_mm: f64,
        height_mm: f64,
        wall_mm: Option<f64>,
        #[serde(default, skip_serializing_if = "ProfileShape::is_rectangular")]
        shape: ProfileShape,
        /// The owned section sketch of `ProfileShape::Sketch`; none otherwise.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        section: Option<Box<ProfileSketch>>,
        /// Outside corner radius of a rectangular section (CAD-434); none
        /// for sharp corners. A hollow section's inside radius is derived:
        /// the outside radius less the wall, sharp when that is not positive.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        corner_radius_mm: Option<f64>,
        /// Web thickness of a channel, T or I/H section (CAD-434), whose
        /// `wall_mm` is the flange thickness; none for every other shape.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        web_mm: Option<f64>,
        /// The standard table size a channel or I/H section was picked as
        /// (CAD-445), with its radii; none for a parametric section. The
        /// width, height and thicknesses then equal that table row.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        standard_size: Option<StandardSize>,
        /// Saw kerf of bar nesting (CAD-443): the bar length each cut
        /// takes. None uses the 3 mm default.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        saw_kerf_mm: Option<f64>,
    },
    Print {
        process: String,
        nozzle_mm: Option<f64>,
        layer_height_mm: f64,
    },
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PanelEdgeProfile {
    #[default]
    Square,
    Tongue,
    Groove,
}

/// Installed dimensions and factory edges of a rectangular panel.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelStockLayout {
    pub cover_length_mm: f64,
    pub cover_width_mm: f64,
    /// Length start, length end, width start, width end.
    pub edges: [PanelEdgeProfile; 4],
}

impl PanelStockLayout {
    pub fn validate_for_stock_dimensions(
        &self,
        length_mm: f64,
        width_mm: f64,
    ) -> Result<(), DocumentError> {
        let [left, right, bottom, top] = self.edges;
        for (physical, cover, edges) in [
            (length_mm, self.cover_length_mm, [left, right]),
            (width_mm, self.cover_width_mm, [bottom, top]),
        ] {
            if let Some(problem) = panel_cover_problem(physical, cover, edges) {
                return Err(DocumentError::Invalid(problem.into()));
            }
        }
        Ok(())
    }
}

/// A reduced installed dimension is the physical dimension less the protruding
/// tongue. The installed cover must leave room for that allowance.
pub fn panel_cover_problem(
    physical: f64,
    cover: f64,
    edges: [PanelEdgeProfile; 2],
) -> Option<&'static str> {
    if !physical.is_finite() || physical <= 0. {
        return Some("Enter a physical stock dimension greater than zero");
    }
    if !cover.is_finite() || cover <= 0. {
        return Some("Enter an installed cover greater than zero");
    }
    if cover > physical {
        return Some("Installed cover cannot exceed the physical stock dimension");
    }
    let allowance = physical - cover;
    if allowance > 0. && !edges.contains(&PanelEdgeProfile::Tongue) {
        return Some("Use the physical dimension when this axis has no tongue");
    }
    if cover < allowance {
        return Some("Installed cover must be at least as large as the tongue allowance");
    }
    None
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stock {
    pub material: EntityId,
    pub specification: StockKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paneling: Option<PanelStockLayout>,
}

pub const STOCK_APPEARANCE_CAPABILITY: &str = "materials.stock_appearance.1";
pub const MATERIAL_STOCK_PATTERN_CAPABILITY: &str = "materials.material_stock_pattern.1";
pub const MATERIAL_DRAWING_STYLE_CAPABILITY: &str = "materials.drawing_style.1";
const STOCK_APPEARANCE_TYPE: &str = "materials.stock_appearance";

/// Viewport appearance of stock. This is separate from manufacturing
/// stock so a display edit never changes the assigned stock fingerprint.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StockPattern {
    #[default]
    MaterialColor,
    SolidWood,
    Osb,
    Esb,
    Mdf,
    Plywood,
    MetalMesh,
    DiamondPlate,
}
impl StockPattern {
    pub const ALL: [Self; 8] = [
        Self::MaterialColor,
        Self::SolidWood,
        Self::Osb,
        Self::Esb,
        Self::Mdf,
        Self::Plywood,
        Self::MetalMesh,
        Self::DiamondPlate,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::MaterialColor => "Material color",
            Self::SolidWood => "Solid wood",
            Self::Osb => "OSB",
            Self::Esb => "ESB",
            Self::Mdf => "MDF",
            Self::Plywood => "Plywood",
            Self::MetalMesh => "Metal mesh",
            Self::DiamondPlate => "Diamond plate",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StockAppearance {
    pub stock: EntityId,
    pub pattern: StockPattern,
}

/// Derived viewport coordinates in millimeters, with grain along X and
/// the original stock faces at Z = 0 and Z = thickness.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StockFrame {
    pub origin_mm: [f64; 3],
    pub axes: [[f64; 3]; 3],
    pub thickness_mm: f64,
}
impl StockFrame {
    pub fn local_mm(self, point: [f64; 3]) -> [f64; 3] {
        let relative: [f64; 3] = std::array::from_fn(|i| point[i] - self.origin_mm[i]);
        self.axes
            .map(|axis| axis.into_iter().zip(relative).map(|(a, b)| a * b).sum())
    }

    pub fn placed(self, pose: crate::model::RigidPose) -> Self {
        Self {
            origin_mm: pose.point(self.origin_mm),
            axes: self.axes.map(|axis| pose.vector(axis)),
            ..self
        }
    }
}

/// Acknowledged source content, not a frozen copy. Changed definitions remain
/// live and produce a diagnostic until the user explicitly reassigns them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryRef {
    pub id: EntityId,
    pub content: ContentHash,
}
impl LibraryRef {
    pub fn capture(document: &Document, id: EntityId) -> Result<Self, DocumentError> {
        let entity = document.get(id).ok_or(DocumentError::Missing(id))?;
        Ok(Self {
            id,
            content: fingerprint(entity)?,
        })
    }
}
pub fn fingerprint(entity: &Entity) -> Result<ContentHash, DocumentError> {
    // Names/descriptions do not change manufacturing content or tag identity.
    serde_json::to_vec(&entity.data)
        .map(|v| ContentHash::of(&v))
        .map_err(|e| DocumentError::Invalid(e.to_string()))
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MaterialStyle {
    pub material: EntityId,
    pub appearance: Option<LibraryRef>,
    pub hatch: Option<LibraryRef>,
    /// An explicit shared pattern. An absent value preserves old stock appearances.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stock_pattern: Option<StockPattern>,
    /// Drawing fill for visible, uncut surfaces. Absent leaves the paper clear.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drawing_surface: Option<HatchStyle>,
    /// Section fill overriding the linked hatch without modifying its library entry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drawing_cut: Option<HatchStyle>,
}
impl MaterialStyle {
    pub fn new(material: EntityId) -> Self {
        Self {
            material,
            appearance: None,
            hatch: None,
            stock_pattern: None,
            drawing_surface: None,
            drawing_cut: None,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PartProperties {
    pub part: EntityId,
    pub material: Option<LibraryRef>,
    pub stock: Option<LibraryRef>,
    pub appearance: Option<LibraryRef>,
    pub hatch: Option<LibraryRef>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum LibraryDefinition {
    Appearance(Appearance),
    Hatch(HatchStyle),
    Stock(Stock),
    StockAppearance(StockAppearance),
    MaterialStyle(MaterialStyle),
    PartProperties(PartProperties),
}
impl LibraryDefinition {
    pub fn type_id(&self) -> &'static str {
        match self {
            Self::Appearance(_) => "materials.appearance",
            Self::Hatch(_) => "materials.hatch",
            Self::Stock(_) => "materials.stock",
            Self::StockAppearance(_) => STOCK_APPEARANCE_TYPE,
            Self::MaterialStyle(_) => "materials.material_style",
            Self::PartProperties(_) => "materials.part_properties",
        }
    }
    pub fn links(&self) -> Vec<Link> {
        let mut links = Vec::new();
        let mut add = |id, role| links.push(Link::new(id, role));
        match self {
            Self::Stock(s) => add(s.material, "material"),
            Self::StockAppearance(s) => add(s.stock, "stock"),
            Self::MaterialStyle(s) => {
                add(s.material, "material");
                for (r, role) in [(&s.appearance, "appearance"), (&s.hatch, "hatch")] {
                    if let Some(r) = r {
                        add(r.id, role);
                    }
                }
            }
            Self::PartProperties(s) => {
                add(s.part, "part");
                for (r, role) in [
                    (&s.material, "material"),
                    (&s.stock, "stock"),
                    (&s.appearance, "appearance"),
                    (&s.hatch, "hatch"),
                ] {
                    if let Some(r) = r {
                        add(r.id, role);
                    }
                }
            }
            _ => {}
        };
        links
    }
    pub fn entity(&self, id: EntityId, name: impl Into<String>) -> Result<Entity, DocumentError> {
        self.validate()?;
        let mut entity = Entity::new(
            name,
            EntityData::Extension {
                definition: Definition {
                    type_id: self.type_id().into(),
                    schema_version: 1,
                    data: serde_json::to_value(self)
                        .map_err(|e| DocumentError::Invalid(e.to_string()))?,
                },
                inputs: self.links(),
            },
        );
        entity.id = id;
        Ok(entity)
    }
    pub fn validate(&self) -> Result<(), DocumentError> {
        if let Self::Stock(Stock {
            specification,
            paneling: Some(paneling),
            ..
        }) = self
        {
            let StockKind::Panel {
                length_mm,
                width_mm,
                ..
            } = specification
            else {
                return Err(DocumentError::Invalid(
                    "Paneling settings require panel stock".into(),
                ));
            };
            paneling.validate_for_stock_dimensions(*length_mm, *width_mm)?;
        }
        let positive = |v: f64| v.is_finite() && v > 0.0;
        let unit = |v: f64| v.is_finite() && (0.0..=1.0).contains(&v);
        let valid_hatch = |h: &HatchStyle| {
            h.angle_deg.is_finite()
                && positive(h.spacing_mm)
                && positive(h.line_width_mm)
                && h.line_width_mm <= h.spacing_mm
        };
        let valid = match self {
            Self::Appearance(a) => unit(a.roughness) && unit(a.metallic),
            Self::Hatch(h) => valid_hatch(h),
            Self::Stock(s) => {
                !s.material.is_nil()
                    && match &s.specification {
                        StockKind::Panel {
                            thickness_mm,
                            length_mm,
                            width_mm,
                            ..
                        } => [*thickness_mm, *length_mm, *width_mm]
                            .into_iter()
                            .all(positive),
                        StockKind::Sheet {
                            thickness_mm,
                            length_mm,
                            width_mm,
                            inside_bend_radius_mm,
                            k_factor,
                        } => {
                            [*thickness_mm, *length_mm, *width_mm]
                                .into_iter()
                                .all(positive)
                                && inside_bend_radius_mm.is_finite()
                                && *inside_bend_radius_mm >= 0.0
                                && unit(*k_factor)
                        }
                        StockKind::Profile {
                            designation,
                            length_mm,
                            width_mm,
                            height_mm,
                            wall_mm,
                            shape,
                            section,
                            corner_radius_mm,
                            web_mm,
                            // Checked with its plain-language reason below.
                            standard_size: _,
                            saw_kerf_mm: _,
                        } => {
                            web_problem(*shape, *width_mm, *height_mm, *wall_mm, *web_mm).is_none()
                                && corner_radius_mm.is_none_or(|r| {
                                    corner_radius_problem(
                                        *shape, *width_mm, *height_mm, *wall_mm, r,
                                    )
                                    .is_none()
                                })
                                && !designation.trim().is_empty()
                                && designation.len() <= 256
                                && [*length_mm, *width_mm, *height_mm]
                                    .into_iter()
                                    .all(positive)
                                && wall_mm.is_none_or(|v| {
                                    positive(v) && v * 2.0 <= width_mm.min(*height_mm)
                                })
                                && match shape {
                                    ProfileShape::Rectangular => true,
                                    ProfileShape::Round => width_mm == height_mm,
                                    ProfileShape::Angle => wall_mm.is_some(),
                                    ProfileShape::ItemLine8_40x40 => {
                                        *width_mm == 40.
                                            && *height_mm == 40.
                                            && wall_mm.is_none()
                                            && *length_mm <= 6000.
                                    }
                                    ProfileShape::Sketch => wall_mm.is_none(),
                                    ProfileShape::Channel
                                    | ProfileShape::Tee
                                    | ProfileShape::Beam => true,
                                }
                                && (section.is_some() == (*shape == ProfileShape::Sketch))
                        }
                        StockKind::Print {
                            process,
                            nozzle_mm,
                            layer_height_mm,
                        } => {
                            !process.trim().is_empty()
                                && process.len() <= 256
                                && positive(*layer_height_mm)
                                && nozzle_mm.is_none_or(positive)
                        }
                    }
            }
            Self::MaterialStyle(s) => {
                !s.material.is_nil()
                    && s.drawing_surface.as_ref().is_none_or(valid_hatch)
                    && s.drawing_cut.as_ref().is_none_or(valid_hatch)
            }
            Self::StockAppearance(s) => !s.stock.is_nil(),
            Self::PartProperties(s) => !s.part.is_nil(),
        };
        if let Self::Stock(Stock {
            specification:
                StockKind::Profile {
                    width_mm,
                    height_mm,
                    wall_mm,
                    shape,
                    corner_radius_mm: Some(r),
                    ..
                },
            ..
        }) = self
            && let Some(problem) =
                corner_radius_problem(*shape, *width_mm, *height_mm, *wall_mm, *r)
        {
            return Err(DocumentError::Invalid(problem));
        }
        if let Self::Stock(Stock {
            specification:
                StockKind::Profile {
                    width_mm,
                    height_mm,
                    wall_mm,
                    shape,
                    web_mm,
                    ..
                },
            ..
        }) = self
            && let Some(problem) = web_problem(*shape, *width_mm, *height_mm, *wall_mm, *web_mm)
        {
            return Err(DocumentError::Invalid(problem));
        }
        if let Self::Stock(Stock {
            specification:
                StockKind::Profile {
                    width_mm,
                    height_mm,
                    wall_mm,
                    shape,
                    web_mm,
                    corner_radius_mm,
                    standard_size: Some(size),
                    ..
                },
            ..
        }) = self
            && let Some(problem) = standard_size_problem(
                *shape,
                *width_mm,
                *height_mm,
                *wall_mm,
                *web_mm,
                *corner_radius_mm,
                size,
            )
        {
            return Err(DocumentError::Invalid(problem));
        }
        if let Self::Stock(Stock {
            specification:
                StockKind::Profile {
                    length_mm,
                    saw_kerf_mm: Some(kerf),
                    ..
                },
            ..
        }) = self
            && !(kerf.is_finite() && *kerf >= 0. && kerf < length_mm)
        {
            return Err(DocumentError::Invalid(format!(
                "Enter a saw kerf from 0 mm to under the {length_mm} mm bar length"
            )));
        }
        if !valid || self.links().iter().any(|l| l.target.is_nil()) {
            return Err(DocumentError::Invalid(format!(
                "Invalid {} definition",
                self.type_id()
            )));
        }
        if let Self::Stock(Stock {
            specification:
                StockKind::Profile {
                    width_mm,
                    height_mm,
                    section: Some(section),
                    ..
                },
            ..
        }) = self
        {
            // The section is the canonical shape: an open, crossing or
            // unsupported sketch, or a stored size that disagrees with it,
            // is refused rather than published as a guessed section.
            let resolved = crate::model::resolve_sketch_section(&section.sketch)?;
            let [w, h] = resolved.size_mm;
            if (w - width_mm).abs() > SKETCH_PROFILE_SIZE_TOLERANCE_MM
                || (h - height_mm).abs() > SKETCH_PROFILE_SIZE_TOLERANCE_MM
            {
                return Err(DocumentError::Invalid(format!(
                    "The stock size {width_mm} × {height_mm} mm does not match its section sketch ({w} × {h} mm)"
                )));
            }
        }
        Ok(())
    }
}
/// Whether any stock, including stock inside a library symbol, uses a
/// sketch-based profile section.
pub fn requires_sketch_profile(document: &Document) -> bool {
    let sketch_stock = |data: &serde_json::Value| {
        data.pointer("/value/specification/shape")
            .and_then(serde_json::Value::as_str)
            == Some("sketch")
    };
    document.entities().any(|entity| match &entity.data {
        EntityData::Extension { definition, .. } if definition.type_id == "materials.stock" => {
            sketch_stock(&definition.data)
        }
        EntityData::Extension { definition, .. }
            if definition.type_id == crate::symbols::DEFINITION_TYPE =>
        {
            definition
                .data
                .pointer("/template/entities")
                .and_then(serde_json::Value::as_object)
                .is_some_and(|entities| {
                    entities.values().any(|entity| {
                        entity
                            .pointer("/data/definition/type_id")
                            .and_then(serde_json::Value::as_str)
                            == Some("materials.stock")
                            && entity
                                .pointer("/data/definition/data")
                                .is_some_and(sketch_stock)
                    })
                })
        }
        _ => false,
    })
}
pub fn read(entity: &Entity) -> Result<Option<LibraryDefinition>, DocumentError> {
    let EntityData::Extension { definition, inputs } = &entity.data else {
        return Ok(None);
    };
    if !is_type(&definition.type_id) {
        return Ok(None);
    }
    if definition.schema_version != 1 {
        return Err(DocumentError::Invalid(format!(
            "Unsupported {} schema {}",
            definition.type_id, definition.schema_version
        )));
    }
    let value: LibraryDefinition = serde_json::from_value(definition.data.clone())
        .map_err(|e| DocumentError::Invalid(format!("Library {}: {e}", entity.id)))?;
    value.validate()?;
    if value.type_id() != definition.type_id || *inputs != value.links() {
        return Err(DocumentError::Invalid(format!(
            "Library {} definition/link mismatch",
            entity.id
        )));
    }
    Ok(Some(value))
}
fn is_type(id: &str) -> bool {
    matches!(
        id,
        "materials.appearance"
            | "materials.hatch"
            | "materials.stock"
            | STOCK_APPEARANCE_TYPE
            | "materials.material_style"
            | "materials.part_properties"
    )
}
pub fn required_capability(document: &Document) -> bool {
    document.entities().any(
        |e| matches!(&e.data,EntityData::Extension{definition,..} if is_type(&definition.type_id))
            || matches!(&e.data,EntityData::Material{section_hatch:Some(h),..} if h.type_id=="materials.hatch.inline"),
    )
}

pub fn requires_stock_appearance(document: &Document) -> bool {
    any_library_data(document, STOCK_APPEARANCE_TYPE, |_| true)
}

pub fn requires_material_stock_pattern(document: &Document) -> bool {
    any_library_data(document, "materials.material_style", |data| {
        data.pointer("/value/stock_pattern")
            .is_some_and(|pattern| !pattern.is_null())
    })
}

pub fn requires_material_drawing_style(document: &Document) -> bool {
    any_library_data(document, "materials.material_style", |data| {
        ["/value/drawing_surface", "/value/drawing_cut"]
            .into_iter()
            .any(|path| data.pointer(path).is_some_and(|style| !style.is_null()))
    })
}

/// Whether any profile stock, including stock inside a library symbol, has
/// an outside corner radius.
pub fn requires_profile_corner_radius(document: &Document) -> bool {
    any_stock_data(document, |data| {
        data.pointer("/value/specification/corner_radius_mm")
            .is_some_and(|v| !v.is_null())
    })
}
/// Whether any stock, including stock inside symbol templates, is a
/// parametric channel, T or I/H section.
pub fn requires_open_section_profile(document: &Document) -> bool {
    any_stock_data(document, |data| {
        matches!(
            data.pointer("/value/specification/shape")
                .and_then(serde_json::Value::as_str),
            Some("channel" | "tee" | "beam")
        )
    })
}
/// Whether any stock, including stock inside symbol templates, was picked
/// from a standard section size table.
pub fn requires_standard_section_profile(document: &Document) -> bool {
    any_stock_data(document, |data| {
        data.pointer("/value/specification/standard_size")
            .is_some_and(|v| !v.is_null())
    })
}
/// Whether the stored data of any stock definition, direct or in a symbol
/// template, matches.
fn any_stock_data(document: &Document, matches: impl Fn(&serde_json::Value) -> bool) -> bool {
    any_library_data(document, "materials.stock", matches)
}

fn any_library_data(
    document: &Document,
    kind: &str,
    matches: impl Fn(&serde_json::Value) -> bool,
) -> bool {
    document.entities().any(|entity| match &entity.data {
        EntityData::Extension { definition, .. } if definition.type_id == kind => {
            matches(&definition.data)
        }
        EntityData::Extension { definition, .. }
            if definition.type_id == crate::symbols::DEFINITION_TYPE =>
        {
            definition
                .data
                .pointer("/template/entities")
                .and_then(serde_json::Value::as_object)
                .is_some_and(|entities| {
                    entities.values().any(|entity| {
                        entity
                            .pointer("/data/definition/type_id")
                            .and_then(serde_json::Value::as_str)
                            == Some(kind)
                            && entity
                                .pointer("/data/definition/data")
                                .is_some_and(&matches)
                    })
                })
        }
        _ => false,
    })
}
pub fn requires_item_line_8_profile(document: &Document) -> bool {
    let slotted_stock = |data: &serde_json::Value| {
        data.pointer("/value/specification/shape")
            .and_then(serde_json::Value::as_str)
            == Some("item_line_8_40x40")
    };
    document.entities().any(|entity| match &entity.data {
        EntityData::Extension { definition, .. } if definition.type_id == "materials.stock" => {
            slotted_stock(&definition.data)
        }
        EntityData::Extension { definition, .. }
            if definition.type_id == crate::symbols::DEFINITION_TYPE =>
        {
            definition
                .data
                .pointer("/template/entities")
                .and_then(serde_json::Value::as_object)
                .is_some_and(|entities| {
                    entities.values().any(|entity| {
                        entity
                            .pointer("/data/definition/type_id")
                            .and_then(serde_json::Value::as_str)
                            == Some("materials.stock")
                            && entity
                                .pointer("/data/definition/data")
                                .is_some_and(slotted_stock)
                    })
                })
        }
        _ => false,
    })
}

pub fn validate(document: &Document) -> Result<(), DocumentError> {
    let mut owners = BTreeSet::new();
    for entity in document.entities() {
        if let EntityData::Material {
            section_hatch: Some(hatch),
            ..
        } = &entity.data
            && hatch.type_id == "materials.hatch.inline"
        {
            if hatch.schema_version != 1 {
                return Err(DocumentError::Invalid(
                    "Unsupported inline section hatch schema".into(),
                ));
            }
            let style: HatchStyle = serde_json::from_value(hatch.data.clone())
                .map_err(|e| DocumentError::Invalid(e.to_string()))?;
            LibraryDefinition::Hatch(style).validate()?;
        }
        let owner = match read(entity)? {
            Some(LibraryDefinition::MaterialStyle(s)) => Some((0, s.material)),
            Some(LibraryDefinition::PartProperties(s)) => Some((1, s.part)),
            Some(LibraryDefinition::StockAppearance(s)) => Some((2, s.stock)),
            _ => None,
        };
        if let Some(owner) = owner
            && !owners.insert(owner)
        {
            return Err(DocumentError::Invalid(format!(
                "Duplicate material association for {}",
                owner.1
            )));
        }
    }
    Ok(())
}

/// Metadata ownership participates in cache invalidation only. These reverse
/// owner links are excluded from canonical dependencies and topological ordering.
pub(crate) fn invalidation_edges(
    document: &Document,
) -> Result<Vec<(EntityId, EntityId)>, DocumentError> {
    let mut edges = Vec::new();
    for entity in document.entities() {
        let owner = match read(entity)? {
            Some(LibraryDefinition::MaterialStyle(style)) => Some(style.material),
            Some(LibraryDefinition::PartProperties(properties)) => Some(properties.part),
            _ => None,
        };
        if let Some(owner) = owner {
            edges.push((owner, entity.id));
        }
    }
    Ok(edges)
}

#[cfg(test)]
mod corner_radius_tests;
#[cfg(test)]
mod open_section_tests;
