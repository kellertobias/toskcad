//! Inspector-only Loft roles. The canonical source still stores two aligned lists.
use super::{Document, EntityId, ProfileSource, egui, inputs};
use crate::{
    controls,
    icons::{Icon, mini_button},
    localization::{localized_format, text},
};

// The native loft supports sixteen total sections, including both endpoints.
const MAX_INTERMEDIATE_SECTIONS: usize = 14;

#[derive(Clone, Copy, PartialEq, Eq)]
enum PickTarget {
    Start,
    End,
    AddIntermediate,
    Intermediate(usize),
}

struct Section {
    profile: ProfileSource,
    seam: EntityId,
}

pub(super) struct Sections {
    start: Option<Section>,
    intermediate: Vec<Section>,
    end: Option<Section>,
    pick: Option<PickTarget>,
    pick_revision: u64,
}

impl Sections {
    pub fn from_request(
        document: &Document,
        profiles: &[ProfileSource],
        seams: &[EntityId],
    ) -> Self {
        let mut sections = profiles.iter().enumerate().filter_map(|(index, profile)| {
            let seam = seams
                .get(index)
                .copied()
                .or_else(|| inputs::initial_seam(document, profile))?;
            Some(Section {
                profile: profile.clone(),
                seam,
            })
        });
        let start = sections.next();
        let end = sections.next_back();
        Self {
            start,
            intermediate: sections.collect(),
            end,
            pick: None,
            pick_revision: 0,
        }
    }

    fn iter(&self) -> impl Iterator<Item = &Section> {
        self.start.iter().chain(&self.intermediate).chain(&self.end)
    }

    pub fn profiles(&self) -> impl Iterator<Item = &ProfileSource> {
        self.iter().map(|section| &section.profile)
    }

    pub fn missing_endpoints(&self) -> bool {
        self.start.is_none() || self.end.is_none()
    }

    pub fn persist(
        &self,
        profiles: &mut Vec<ProfileSource>,
        seams: &mut Vec<EntityId>,
    ) -> Result<(), String> {
        if self.missing_endpoints() {
            return Err("Select a start and an end profile".into());
        }
        (*profiles, *seams) = self
            .iter()
            .map(|section| (section.profile.clone(), section.seam))
            .unzip();
        Ok(())
    }

    pub fn pick_revision(&self) -> Option<u64> {
        self.pick.map(|_| self.pick_revision)
    }

    fn arm(&mut self, target: PickTarget) {
        self.pick_revision = self.pick_revision.wrapping_add(1);
        self.pick = Some(target);
    }

    pub fn cancel(&mut self) -> bool {
        if self.pick.take().is_none() {
            return false;
        }
        self.pick_revision = self.pick_revision.wrapping_add(1);
        true
    }

    pub fn pick(&mut self, document: &Document, profile: ProfileSource) -> Result<bool, String> {
        let target = self.pick.ok_or("Start a Loft profile selection first")?;
        let previous = match target {
            PickTarget::Start => self.start.as_ref(),
            PickTarget::End => self.end.as_ref(),
            PickTarget::AddIntermediate => None,
            PickTarget::Intermediate(index) => self.intermediate.get(index),
        };
        if previous.is_some_and(|section| section.profile == profile) {
            self.cancel();
            return Ok(false);
        }
        if self.profiles().any(|existing| *existing == profile) {
            return Err("This profile is already assigned to a Loft section".into());
        }
        let seam = previous
            .filter(|section| section.profile.sketch == profile.sketch)
            .map(|section| section.seam)
            .filter(|seam| profile.region.outer.curves.contains(seam))
            .or_else(|| inputs::initial_seam(document, &profile))
            .ok_or("Select a closed sketch profile with an outer boundary")?;
        let section = Section { profile, seam };
        match target {
            PickTarget::Start => self.start = Some(section),
            PickTarget::End => self.end = Some(section),
            PickTarget::AddIntermediate => self.intermediate.push(section),
            PickTarget::Intermediate(index) => self.intermediate[index] = section,
        }
        self.cancel();
        Ok(true)
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        document: &Document,
        choices: &[ProfileSource],
    ) -> bool {
        let mut changed = false;
        if self.pick.is_some() {
            ui.small(text("Click a closed sketch profile in the viewport."));
            if ui.button(text("Cancel selection")).clicked() {
                self.cancel();
            }
        }
        if section_row(
            ui,
            document,
            choices,
            self.start.as_mut(),
            text("Select start"),
            self.pick == Some(PickTarget::Start),
            &mut changed,
        ) {
            self.arm(PickTarget::Start);
        }
        let count = self.intermediate.len();
        let mut remove = None;
        let mut reorder = None;
        let mut arm = None;
        for (index, section) in self.intermediate.iter_mut().enumerate() {
            ui.push_id(("loft-intermediate", index), |ui| {
                let label =
                    localized_format!("Select section {}", "Querschnitt {} auswählen", index + 2);
                let target = PickTarget::Intermediate(index);
                if section_row(
                    ui,
                    document,
                    choices,
                    Some(section),
                    &label,
                    self.pick == Some(target),
                    &mut changed,
                ) {
                    arm = Some(target);
                }
                ui.horizontal(|ui| {
                    if index > 0
                        && mini_button(ui, Icon::ArrowUp, text("Move section earlier")).clicked()
                    {
                        reorder = Some((index, index - 1));
                    }
                    if index + 1 < count
                        && mini_button(ui, Icon::ArrowDown, text("Move section later")).clicked()
                    {
                        reorder = Some((index, index + 1));
                    }
                    if ui.small_button(text("Remove section")).clicked() {
                        remove = Some(index);
                    }
                });
            });
        }
        if let Some(target) = arm {
            self.arm(target);
        }
        if let Some(index) = remove {
            self.cancel();
            self.intermediate.remove(index);
            changed = true;
        } else if let Some((from, to)) = reorder {
            self.cancel();
            self.intermediate.swap(from, to);
            changed = true;
        }
        if ui
            .add_enabled(
                self.intermediate.len() < MAX_INTERMEDIATE_SECTIONS,
                egui::Button::new(text("Add intermediate section"))
                    .selected(self.pick == Some(PickTarget::AddIntermediate)),
            )
            .clicked()
        {
            self.arm(PickTarget::AddIntermediate);
        }
        if section_row(
            ui,
            document,
            choices,
            self.end.as_mut(),
            text("Select end"),
            self.pick == Some(PickTarget::End),
            &mut changed,
        ) {
            self.arm(PickTarget::End);
        }
        changed
    }
}

fn section_row(
    ui: &mut egui::Ui,
    document: &Document,
    choices: &[ProfileSource],
    section: Option<&mut Section>,
    label: &str,
    active: bool,
    changed: &mut bool,
) -> bool {
    let mut clicked = false;
    ui.horizontal_wrapped(|ui| {
        clicked = ui.add(egui::Button::new(label).selected(active)).clicked();
        if let Some(section) = &section {
            ui.label(inputs::profile_label(document, &section.profile, choices));
        }
    });
    if let Some(Section { profile, seam }) = section {
        controls::inspector_combo(ui, ("loft-seam", label))
            .selected_text(localized_format!("Start: {}", "Anfang: {}", inputs::curve_label(document, profile.sketch, *seam)))
            .show_ui(ui, |ui| {
                for curve in &profile.region.outer.curves {
                    let choice = ui.selectable_value(seam, *curve, inputs::curve_label(document, profile.sketch, *curve));
                    *changed |= choice.changed();
                    if choice.clicked() {
                        ui.close();
                    }
                }
            })
            .response
            .on_hover_text(text("Start curves are explicit correspondence choices; native Preview rejects incompatible sections."));
    }
    clicked
}
