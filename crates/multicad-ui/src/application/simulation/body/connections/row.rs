use super::{NumericField, egui, positive, text};
use multicad_core::simulation::ScrewRow;

#[derive(Default)]
pub(super) struct RowEditor {
    pub enabled: bool,
    axis: usize,
    arm: String,
    offset: String,
    pullout: String,
    head: String,
    tensile: String,
    bending: String,
}

impl From<ScrewRow> for RowEditor {
    fn from(row: ScrewRow) -> Self {
        Self {
            enabled: true,
            axis: row.axis,
            arm: row.lever_mm.to_string(),
            offset: row.eccentricity_mm.to_string(),
            pullout: row.pullout_n.to_string(),
            head: row.head_n.to_string(),
            tensile: row.tensile_n.to_string(),
            bending: row.bending_nm.to_string(),
        }
    }
}

impl RowEditor {
    pub(super) fn show(
        &mut self,
        ui: &mut egui::Ui,
        normal: usize,
    ) -> Result<Option<ScrewRow>, &'static str> {
        let switched = ui
            .checkbox(&mut self.enabled, text("Combined loads"))
            .changed();
        if !self.enabled {
            return Ok(None);
        }
        let fields = egui::CollapsingHeader::new(text("Geometry and limits per screw"))
            .id_salt("screw-row").open(switched.then_some(true))
            .show(ui, |ui| {
                ui.horizontal(|ui|{
                    ui.label(text("Row direction"));
                    for (axis,name) in ["X","Y","Z"].into_iter().enumerate(){
                        ui.add_enabled_ui(axis != normal, |ui| ui.selectable_value(&mut self.axis, axis, name));
                    }
                });
                ui.columns(2, |cols| {
                    NumericField::new(text("Contact arm"),"mm")
                        .help(text("Distance from the centered screw row to the compression line for this load direction."))
                        .show(&mut cols[0],&mut self.arm);
                    NumericField::new(text("Bending arm"),"mm")
                        .help(text("Effective local lever for screw bending under shear. Enter zero only for negligible bending."))
                        .show(&mut cols[1], &mut self.offset);
                    NumericField::new(text("Pullout"),"N")
                        .help(text("Withdrawal resistance for this material, grain direction and thread engagement."))
                        .show(&mut cols[0], &mut self.pullout);
                    NumericField::new(text("Head pull-through"),"N")
                        .help(text("Resistance to the head or washer pulling through the attached part."))
                        .show(&mut cols[1], &mut self.head);
                    NumericField::new(text("Tension"),"N").show(&mut cols[0], &mut self.tensile);
                    NumericField::new(text("Bending"),"N·m").show(&mut cols[1], &mut self.bending);
                });
                ui.weak(text("Use design limits for the installed screw and substrate, with matching safety factors."));
            });
        if self.axis == normal {
            return Err("Choose a screw row perpendicular to the screw axis.");
        }
        let error = if fields.body_response.is_none() {
            "Complete Geometry and limits per screw."
        } else {
            "Enter positive screw limits and contact arm. The bending arm may be zero."
        };
        Ok(Some(ScrewRow {
            axis: self.axis,
            lever_mm: positive(&self.arm).ok_or(error)?,
            eccentricity_mm: super::nonnegative(&self.offset).ok_or(error)?,
            pullout_n: positive(&self.pullout).ok_or(error)?,
            head_n: positive(&self.head).ok_or(error)?,
            tensile_n: positive(&self.tensile).ok_or(error)?,
            bending_nm: positive(&self.bending).ok_or(error)?,
        }))
    }
}
