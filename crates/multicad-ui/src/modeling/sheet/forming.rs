//! Flange ends and stress relief, shared by edge and sketch-line bends.
use super::{DimensionField, Document, FlangeReview, FlangeRow, RowKind, field, model, of};
use crate::{
    egui,
    localization::{localized_format, text},
};
use multicad_core::parameters::Unit;

pub(super) struct ReliefFields {
    width: DimensionField,
    depth: DimensionField,
    /// Toggling off an untouched suggestion restores the full-width flange.
    suggested_inset: Option<String>,
}

impl ReliefFields {
    pub(super) fn saved(relief: &model::Relief) -> Result<Self, String> {
        Ok(Self {
            width: of(&relief.width, "mm")?,
            depth: of(&relief.depth, "mm")?,
            suggested_inset: None,
        })
    }

    pub(super) fn resolve(&self, document: &Document) -> Result<model::Relief, String> {
        Ok(model::Relief {
            width: self.width.resolve(document)?,
            depth: self.depth.resolve(document)?,
        })
    }
}

impl FlangeRow {
    fn suggest_relief(&mut self, document: &Document, review: &FlangeReview) {
        let parameters = multicad_core::parameters::evaluate(document).ok();
        let mm = |field: &DimensionField| {
            field
                .resolve(document)
                .ok()?
                .value_in(Unit::Millimeter, parameters.as_ref())
                .ok()
        };
        let radius = if self.kind == RowKind::Hem {
            mm(&self.gap).map(|gap| gap / 2.)
        } else {
            self.radius.as_ref().and_then(mm)
        }
        .unwrap_or(review.inside_radius_mm);
        let t = review.thickness_mm;
        // Respect existing asymmetric insets, including a flush end. A new
        // full-width flange needs space on both ends for the two notches.
        let width = std::iter::once(&self.inset)
            .chain(&self.end_inset)
            .filter_map(mm)
            .filter(|v| *v > 0.)
            .fold(t, f64::min);
        let suggested_inset =
            if self.end_inset.is_none() && self.inset.text.trim().parse::<f64>() == Ok(0.) {
                self.inset = field(width, "mm");
                Some(self.inset.text.clone())
            } else {
                None
            };
        self.relief = Some(ReliefFields {
            width: field(width, "mm"),
            depth: field(t + radius, "mm"),
            suggested_inset,
        });
    }

    fn remove_relief(&mut self) {
        if self.relief.take().and_then(|r| r.suggested_inset).as_ref() == Some(&self.inset.text)
            && self.end_inset.is_none()
        {
            self.inset = field(0., "mm");
        }
    }

    pub(super) fn show_relief(
        &mut self,
        ui: &mut egui::Ui,
        document: &Document,
        review: Option<&FlangeReview>,
    ) -> bool {
        let mut changed = false;
        if self.kind != RowKind::Hem {
            let mut custom = self.radius.is_some();
            if ui
                .add_enabled(
                    custom || review.is_some(),
                    egui::Checkbox::new(
                        &mut custom,
                        localized_format!("Override bend radius", "Biegeradius überschreiben"),
                    ),
                )
                .changed()
            {
                self.radius = review
                    .filter(|_| custom)
                    .map(|r| field(r.inside_radius_mm, "mm"));
                changed = true;
            }
            if let Some(radius) = &mut self.radius {
                changed |= radius.show_named(
                    ui,
                    "flange-radius",
                    text("Inside radius"),
                    &localized_format!(
                        "Applies only to this flange.",
                        "Gilt nur für diese Lasche."
                    ),
                );
            }
        }
        let mut separate = self.end_inset.is_some();
        if ui
            .checkbox(
                &mut separate,
                localized_format!("Separate end gaps", "Endabstände getrennt einstellen"),
            )
            .changed()
        {
            self.end_inset = separate.then(|| self.inset.clone());
            changed = true;
        }
        if let Some(end) = &mut self.end_inset {
            let help = localized_format!(
                "Use zero to leave this end flush and omit its relief.",
                "Bei null bleibt das Ende bündig und ohne Freischnitt."
            );
            changed |= self.inset.show_named(
                ui,
                "flange-start",
                &localized_format!("Start gap", "Anfangsabstand"),
                &help,
            );
            changed |= end.show_named(
                ui,
                "flange-end",
                &localized_format!("End gap", "Endabstand"),
                &help,
            );
        } else {
            changed |= self.inset.show_named(
                ui,
                "flange-inset",
                text("Corner inset"),
                text("Gap at both ends of the edge, so flanges on neighboring edges do not touch"),
            );
        }
        let mut enabled = self.relief.is_some();
        if ui
            .add_enabled(
                enabled || review.is_some(),
                egui::Checkbox::new(
                    &mut enabled,
                    localized_format!("Bend relief", "Biegefreistich"),
                ),
            )
            .changed()
        {
            if let Some(review) = review.filter(|_| enabled) {
                self.suggest_relief(document, review);
            } else {
                self.remove_relief();
            }
            changed = true;
        }
        if let Some(relief) = &mut self.relief {
            ui.small(localized_format!(
                "Cuts a rectangular notch at each end with a gap.",
                "Schneidet an jedem Ende mit Abstand eine rechteckige Aussparung."
            ));
            changed |= relief.width.show_named(
                ui,
                "flange-relief-width",
                &localized_format!("Relief width", "Freistichbreite"),
                &localized_format!(
                    "Must fit the gap along the bend line.",
                    "Muss in den Abstand entlang der Biegelinie passen."
                ),
            );
            changed |= relief.depth.show_named(
                ui,
                "flange-relief-depth",
                &localized_format!("Relief depth", "Freistichtiefe"),
                &localized_format!(
                    "Distance into the stationary sheet.",
                    "Tiefe im feststehenden Blech."
                ),
            );
        }
        changed
    }
}
