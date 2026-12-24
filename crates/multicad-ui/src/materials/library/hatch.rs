//! Shared hatch controls and independent paper styles for each material.
use super::{Draft, Property, color, default_choice, number_keyed, positive, sample};
use crate::localization::text;
use eframe::egui;
use multicad_core::{
    commands::Session,
    document::{Document, EntityData, EntityId},
    materials::{HatchPattern, HatchStyle, LibraryDefinition, MaterialStyle, read},
};
use std::collections::BTreeMap;

// Each form can have a partially typed number with the same visible label.
type Keys = [&'static str; 3];
pub(super) const SHARED: Keys = ["Angle", "Spacing (paper)", "Line width (paper)"];
const CUT: Keys = ["cut.angle", "cut.spacing", "cut.width"];
const SURFACE: Keys = ["surface.angle", "surface.spacing", "surface.width"];

pub(super) fn default_cut(document: &Document, draft: &Draft) -> Option<HatchStyle> {
    if let Some(link) = draft.style.as_ref().and_then(|(_, s)| s.hatch.as_ref()) {
        return match read(document.get(link.id)?).ok()? {
            Some(LibraryDefinition::Hatch(h)) => Some(h),
            _ => None,
        };
    }
    if let EntityData::Material {
        section_hatch: Some(legacy),
        ..
    } = &draft.entity.data
        && legacy.type_id == "materials.hatch.inline"
        && legacy.schema_version == 1
    {
        return serde_json::from_value(legacy.data.clone()).ok();
    }
    None
}

pub(super) fn drawing_styles(
    ui: &mut egui::Ui,
    s: &Session,
    draft: &mut Draft,
    rgb: [u8; 3],
    link: &mut Option<EntityId>,
) -> bool {
    let material = draft.entity.id;
    let new_style = || (EntityId::new(), MaterialStyle::new(material));
    let mut custom = draft
        .style
        .as_ref()
        .is_some_and(|(_, style)| style.drawing_cut.is_some());
    if ui
        .checkbox(&mut custom, text("Customize cut faces"))
        .on_hover_text(text(
            "Override the default section hatch on drawings. Clear to restore it.",
        ))
        .changed()
    {
        let cut = custom.then(|| default_cut(s.document(), draft).unwrap_or_default());
        draft.style.get_or_insert_with(new_style).1.drawing_cut = cut;
        clear_fields(&mut draft.malformed_numbers, CUT);
    }
    let mut link_changed = false;
    if let Some(cut) = draft
        .style
        .as_mut()
        .and_then(|(_, style)| style.drawing_cut.as_mut())
    {
        ui.push_id("drawing-cut", |ui| {
            edit(ui, cut, &mut draft.malformed_numbers, CUT)
        });
    } else {
        link_changed = default_choice(ui, "Default section hatch", link, s, Property::Hatch);
    }

    let mut visible = draft
        .style
        .as_ref()
        .is_some_and(|(_, style)| style.drawing_surface.is_some());
    if ui
        .checkbox(&mut visible, text("Color visible surfaces"))
        .on_hover_text(text(
            "Fill uncut faces in drawing views with a color or pattern.",
        ))
        .changed()
    {
        draft.style.get_or_insert_with(new_style).1.drawing_surface =
            visible.then_some(HatchStyle {
                pattern: HatchPattern::Solid,
                color_rgb: Some(rgb),
                ..HatchStyle::default()
            });
        clear_fields(&mut draft.malformed_numbers, SURFACE);
    }
    if let Some(surface) = draft
        .style
        .as_mut()
        .and_then(|(_, style)| style.drawing_surface.as_mut())
    {
        ui.push_id("drawing-surface", |ui| {
            edit(ui, surface, &mut draft.malformed_numbers, SURFACE)
        });
    }
    link_changed
}

fn clear_fields(malformed: &mut BTreeMap<&'static str, String>, keys: Keys) {
    for key in keys {
        malformed.remove(key);
    }
}

pub(super) fn edit(
    ui: &mut egui::Ui,
    h: &mut HatchStyle,
    malformed: &mut BTreeMap<&'static str, String>,
    keys: Keys,
) {
    sample::hatch_picker(ui, h);
    if h.pattern != HatchPattern::None {
        ui.label(text(if h.pattern == HatchPattern::Solid {
            "Fill color"
        } else {
            "Hatch color"
        }));
        let mut rgb = h.color_rgb.unwrap_or([0; 3]);
        let label = match keys {
            CUT => "Cut face hex color",
            SURFACE => "Visible surface hex color",
            _ => "Hex color",
        };
        if color::edit_labeled(ui, &mut rgb, label) {
            h.color_rgb = Some(rgb);
        }
        if h.color_rgb.is_some() && ui.small_button(text("Use default color")).clicked() {
            h.color_rgb = None;
        }
    }
    if matches!(h.pattern, HatchPattern::None | HatchPattern::Solid) {
        clear_fields(malformed, keys);
        // A previous invalid spacing must not block Apply from a hidden field.
        if LibraryDefinition::Hatch(h.clone()).validate().is_err() {
            *h = HatchStyle {
                pattern: h.pattern,
                color_rgb: h.color_rgb,
                ..HatchStyle::default()
            };
        }
        return;
    }
    number_keyed(
        ui,
        (keys[0], SHARED[0]),
        &mut h.angle_deg,
        "deg",
        |_| None,
        malformed,
    );
    number_keyed(
        ui,
        (keys[1], SHARED[1]),
        &mut h.spacing_mm,
        "mm",
        positive,
        malformed,
    );
    let spacing = h.spacing_mm;
    number_keyed(
        ui,
        (keys[2], SHARED[2]),
        &mut h.line_width_mm,
        "mm",
        |value| {
            positive(value)
                .or((value > spacing).then_some("Enter a line width no greater than the spacing"))
        },
        malformed,
    );
}
