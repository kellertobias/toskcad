//! A study drives one joint and moves every linked part in the same preview.
use super::*;
use crate::{
    assembly::motion::{Axis, is_movable},
    localization::{localized_format, text},
    numeric_field::NumericField,
};
use multicad_core::model::JointKind;

#[derive(Default, Copy, Clone, PartialEq, Eq)]
pub(super) enum StudyPage {
    #[default]
    Range,
    Links,
    Checks,
}

pub(super) struct Joint {
    id: EntityId,
    owner: EntityId,
    kind: JointKind,
    label: String,
}

fn motion_joints(document: &Document) -> Vec<Joint> {
    let mut joints: Vec<_> = document
        .entities()
        .filter_map(|entity| {
            let (source, _) = model::read_joint(document, entity.id).ok()?;
            is_movable(document, entity.id, source.owner, &source.parameters).then(|| Joint {
                id: entity.id,
                owner: source.owner,
                kind: source.parameters.kind,
                label: format!(
                    "{} · {}",
                    widgets::name(document, source.owner),
                    entity.name
                ),
            })
        })
        .collect();
    joints.sort_by(|a, b| (&a.label, a.id).cmp(&(&b.label, b.id)));
    for group in joints
        .chunk_by_mut(|a, b| a.label == b.label)
        .filter(|group| group.len() > 1)
    {
        for (index, joint) in group.iter_mut().enumerate() {
            joint.label.push_str(&format!(" · {}", index + 1));
        }
    }
    joints
}

fn allowed(kind: JointKind) -> impl Iterator<Item = JointCoordinate> {
    Axis::ALL
        .into_iter()
        .map(Axis::coordinate)
        .filter(move |&coord| kind.allows(coord))
}

fn coordinate(ui: &mut egui::Ui, kind: JointKind, axis: &mut JointCoordinate) -> bool {
    if allowed(kind).count() == 1 {
        ui.small(text(coordinate_name(*axis)));
        return false;
    }
    let old = *axis;
    let label = ui.label(text("Coordinate"));
    controls::inspector_combo(ui, "study-coordinate")
        .selected_text(text(coordinate_name(old)))
        .show_ui(ui, |ui| {
            for c in allowed(kind) {
                if ui
                    .selectable_value(axis, c, text(coordinate_name(c)))
                    .clicked()
                {
                    ui.close();
                }
            }
        })
        .response
        .labelled_by(label.id);
    *axis != old
}

impl InspectionPanel {
    pub(in crate::assembly) fn begin_new_study(&mut self, session: &Session) {
        self.joints = motion_joints(session.document());
        let names = session
            .document()
            .entities()
            .map(|entity| entity.name.as_str())
            .collect::<std::collections::BTreeSet<_>>();
        self.edit_name = (1..)
            .map(|index| localized_format!("Motion study {index}", "Bewegungsstudie {index}"))
            .find(|name| !names.contains(name.as_str()));
        self.joint = self
            .joint
            .filter(|id| self.joints.iter().any(|j| j.id == *id))
            .or_else(|| self.joints.first().map(|j| j.id));
        self.reset_range(session);
    }

    fn reset_range(&mut self, session: &Session) {
        let Some(joint) = self
            .joint
            .and_then(|id| self.joints.iter().find(|j| j.id == id))
        else {
            return;
        };
        if !joint.kind.allows(self.coordinate) {
            self.coordinate = allowed(joint.kind).next().expect("movable joint");
        }
        let axis = Axis::ALL
            .into_iter()
            .find(|a| a.coordinate() == self.coordinate)
            .unwrap();
        let angular = self.coordinate == JointCoordinate::Rotation;
        let (start, end) = model::read_joint(session.document(), joint.id)
            .ok()
            .and_then(|(source, _)| axis.bounds(&source.parameters, session.parameters()).ok())
            .filter(|&(min, max, limited)| limited && min < max)
            .map(|(min, max, _)| (min, max))
            .unwrap_or((0., if angular { 90. } else { 100. }));
        let unit = axis.unit_text();
        self.start = widgets::literal(start, unit);
        self.end = widgets::literal(end, unit);
        self.step = widgets::literal((end - start) / 10., unit);
        for key in ["range-start", "range-end", "range-step"] {
            self.fields.forget(key);
        }
        for link in &mut self.followers {
            if !angular && !matches!(link.motion.drive, MotionDrive::Ratio { .. }) {
                link.set_drive(MotionDrive::Ratio { ratio: 1. });
            }
        }
        if self.pairs.is_empty() {
            self.a = self.path_for(joint.owner);
            self.b = self
                .catalog
                .iter()
                .find(|(path, _)| Some(path) != self.a.as_ref())
                .map(|(p, _)| p.clone());
        }
    }

    fn path_for(&self, owner: EntityId) -> Option<OccurrencePath> {
        self.catalog
            .iter()
            .find(|(path, _)| path.root == owner || path.members.contains(&owner))
            .map(|(path, _)| path.clone())
    }

    pub(super) fn show_linked_parts(&self, ui: &mut egui::Ui) {
        let Some(input) = self.position else { return };
        if self.followers.is_empty() {
            return;
        }
        let title = localized_format!(
            "Linked parts · {}",
            "Gekoppelte Teile · {}",
            self.followers.len()
        );
        controls::inspector_collapsing_open(
            ui,
            "linked-parts",
            &title,
            self.followers.len() <= 3,
            |ui| {
                for link in &self.followers {
                    let motion = link.motion;
                    let Some(joint) = self.joints.iter().find(|j| j.id == motion.joint) else {
                        continue;
                    };
                    let unit = if motion.coordinate == JointCoordinate::Rotation {
                        SampleUnit::Radians
                    } else {
                        SampleUnit::Millimeters
                    };
                    let mode = match motion.drive {
                        MotionDrive::Ratio { ratio } => format!(
                            "{} {}",
                            ratio,
                            ratio_unit(self.coordinate, motion.coordinate)
                        ),
                        MotionDrive::CrankSlider { .. } => {
                            localized_format!("Crank slider", "Schubkurbel")
                        }
                        MotionDrive::CrankRod { .. } => {
                            localized_format!("Connecting rod angle", "Pleuelwinkel")
                        }
                    };
                    ui.small(&joint.label);
                    ui.label(format!(
                        "{} · {mode}",
                        sample_position(motion.position(input), unit)
                    ));
                }
            },
        );
    }

    pub(super) fn show_study_inputs(&mut self, ui: &mut egui::Ui, session: &Session) -> bool {
        let width = (controls::inspector_width(ui) - 8.) / 3.;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.;
            ui.spacing_mut().button_padding.x = 2.;
            for (page, name) in [
                (StudyPage::Range, localized_format!("Range", "Bereich")),
                (StudyPage::Links, localized_format!("Links", "Kopplung")),
                (StudyPage::Checks, localized_format!("Checks", "Prüfung")),
            ] {
                if ui
                    .add_sized(
                        [width.max(1.), 24.],
                        egui::Button::selectable(self.study_page == page, name).truncate(),
                    )
                    .clicked()
                {
                    self.study_page = page;
                }
            }
        });
        if self.joints.is_empty() {
            controls::form_instruction(
                ui,
                &localized_format!(
                    "Create a moving relationship before posing joints.",
                    "Erstelle zuerst eine bewegliche Beziehung."
                ),
            );
            return false;
        }
        if self.study_page == StudyPage::Range && self.pairs.is_empty() {
            ui.small(localized_format!(
                "Add a pair in Checks to preview or save.",
                "Füge unter Prüfung ein Paar für Vorschau oder Speichern hinzu."
            ));
        }
        match self.study_page {
            StudyPage::Range => self.show_range(ui, session),
            StudyPage::Links => self.show_followers(ui, session.document()),
            StudyPage::Checks => self.show_pair_inputs(ui, session),
        }
    }

    fn show_range(&mut self, ui: &mut egui::Ui, session: &Session) -> bool {
        if let Some(name) = &mut self.edit_name {
            let label = ui.label(localized_format!("Study name", "Studienname"));
            ui.add(
                controls::inspector_text_edit(name).desired_width(controls::inspector_width(ui)),
            )
            .labelled_by(label.id);
        }
        let choices = self
            .joints
            .iter()
            .filter(|joint| !self.followers.iter().any(|f| f.motion.joint == joint.id))
            .map(|joint| (joint.id, joint.label.clone()))
            .collect::<Vec<_>>();
        let mut changed = widgets::choose(
            ui,
            "range-joint",
            "Driven relationship",
            &mut self.joint,
            &choices,
            None,
        );
        if let Some(joint) = self.joints.iter().find(|j| Some(j.id) == self.joint) {
            if changed && !joint.kind.allows(self.coordinate) {
                self.coordinate = allowed(joint.kind).next().unwrap();
            }
            changed |= coordinate(ui, joint.kind, &mut self.coordinate);
        }
        if changed {
            self.reset_range(session);
        }
        let unit = if self.coordinate == JointCoordinate::Rotation {
            "deg"
        } else {
            "mm"
        };
        for (key, label, value) in [
            ("range-start", "Start", &mut self.start),
            ("range-end", "End (included)", &mut self.end),
            ("range-step", "Explicit step", &mut self.step),
        ] {
            self.fields
                .dimension(ui, session.document(), key, label, value, unit);
        }
        if let Ok(AssemblyInspectionQuery::Range(query)) = self.query(session)
            && let Ok(values) = query.sample_values()
        {
            ui.small(localized_format!(
                "{} samples · {} pairs · final interval may be shorter",
                "{} Proben · {} Paare · Das letzte Intervall kann kürzer sein",
                values.len(),
                query.pairs.len()
            ));
        }
        changed
    }

    fn show_followers(&mut self, ui: &mut egui::Ui, document: &Document) -> bool {
        if let Some(driver) = self
            .joints
            .iter()
            .find(|joint| Some(joint.id) == self.joint)
        {
            ui.small(localized_format!(
                "Driver · {}",
                "Antrieb · {}",
                driver.label
            ));
        }
        let mut changed = false;
        let available = self.joints.iter().filter(|j| {
            Some(j.id) != self.joint && !self.followers.iter().any(|f| f.motion.joint == j.id)
        });
        let mut add = None;
        ui.add_enabled_ui(
            available.clone().next().is_some() && self.followers.len() < MAX_MOTION_FOLLOWERS,
            |ui| {
                controls::inspector_combo(ui, "add-follower")
                    .selected_text(localized_format!("Add follower", "Mitnehmer hinzufügen"))
                    .show_ui(ui, |ui| {
                        for joint in available {
                            if ui.selectable_label(false, &joint.label).clicked() {
                                add = Some(joint);
                                ui.close();
                            }
                        }
                    });
            },
        );
        if let Some(joint) = add {
            let axis = if joint.kind.allows(self.coordinate) {
                self.coordinate
            } else {
                allowed(joint.kind).next().unwrap()
            };
            self.followers.push(Follower::new(MotionFollower {
                joint: joint.id,
                coordinate: axis,
                offset: 0.,
                drive: MotionDrive::Ratio { ratio: 1. },
            }));
            if self.pairs.is_empty()
                && let (Some(a), Some(b)) = (&self.a, self.path_for(joint.owner))
                && *a != b
            {
                self.b = Some(b.clone());
                self.pairs.push(OccurrencePair { a: a.clone(), b });
            }
            changed = true;
        }
        if self.followers.is_empty() && self.joints.len() == 1 {
            ui.small(localized_format!(
                "Add a moving relationship to a second part to link it here.",
                "Füge einem zweiten Teil eine bewegliche Beziehung hinzu, um es hier zu koppeln."
            ));
        } else if self.followers.is_empty() {
            ui.small(localized_format!(
                "Choose another moving part. Use 0.5 for half travel, 1 for matching hinges, or −1 to reverse.",
                "Wähle ein weiteres bewegliches Teil. 0.5 halbiert den Weg, 1 koppelt Scharniere, −1 kehrt die Richtung um."
            ));
        }
        let mut remove = None;
        for (index, link) in self.followers.iter_mut().enumerate() {
            let Some(joint) = self.joints.iter().find(|j| j.id == link.motion.joint) else {
                continue;
            };
            ui.push_id(joint.id, |ui| {
                controls::inspector_collapsing_open(ui, "motion-link", &joint.label, true, |ui| {
                    changed |= link.show(ui, joint.kind, self.coordinate);
                    let remove_link = controls::inspector_action(
                        ui,
                        localized_format!("Remove follower", "Mitnehmer entfernen"),
                        true,
                    );
                    // Each expanded section has its own action. Make the target
                    // unambiguous to keyboard and accessibility clients.
                    let label = &joint.label;
                    let description =
                        localized_format!("Unlink {label}", "Kopplung von {label} lösen");
                    ui.ctx().accesskit_node_builder(remove_link.id, |node| {
                        node.set_label(description.clone());
                    });
                    if remove_link.on_hover_text(description).clicked() {
                        remove = Some(index);
                    }
                });
            });
        }
        if let Some(index) = remove {
            self.followers.remove(index);
            changed = true;
        }
        if let [pair] = self.pairs.as_slice() {
            ui.small(localized_format!(
                "Clearance check · {} / {}",
                "Abstandsprüfung · {} / {}",
                path_name(document, &pair.a),
                path_name(document, &pair.b)
            ));
        }
        changed
    }
}

pub(super) struct Follower {
    motion: MotionFollower,
    malformed: [Option<String>; 3],
}

fn ratio_unit(driver: JointCoordinate, follower: JointCoordinate) -> &'static str {
    match (
        driver == JointCoordinate::Rotation,
        follower == JointCoordinate::Rotation,
    ) {
        (true, false) => "mm/rad",
        (false, true) => "rad/mm",
        _ => "×",
    }
}

impl Follower {
    pub(super) fn new(motion: MotionFollower) -> Self {
        Self {
            motion,
            malformed: Default::default(),
        }
    }

    pub(super) fn value(&self) -> Result<MotionFollower, String> {
        if self.malformed.iter().any(Option::is_some) {
            return Err(localized_format!(
                "Check the numbers in Links.",
                "Prüfe die Zahlen unter Kopplung."
            ));
        }
        Ok(self.motion)
    }

    fn set_drive(&mut self, drive: MotionDrive) {
        self.motion.drive = drive;
        self.malformed[0] = None;
        self.malformed[1] = None;
    }

    fn show(&mut self, ui: &mut egui::Ui, kind: JointKind, driver: JointCoordinate) -> bool {
        let mut changed = coordinate(ui, kind, &mut self.motion.coordinate);
        let angular = self.motion.coordinate == JointCoordinate::Rotation;
        if changed {
            self.motion.offset = 0.;
            self.malformed[2] = None;
            self.set_drive(MotionDrive::Ratio { ratio: 1. });
        }
        if driver == JointCoordinate::Rotation {
            let mut crank = !matches!(self.motion.drive, MotionDrive::Ratio { .. });
            let label = if angular {
                localized_format!("Connecting rod angle", "Pleuelwinkel")
            } else {
                localized_format!("Crank slider", "Schubkurbel")
            };
            if ui.checkbox(&mut crank, label).changed() {
                changed = true;
                self.set_drive(if !crank {
                    MotionDrive::Ratio { ratio: 1. }
                } else if angular {
                    MotionDrive::CrankRod {
                        radius_mm: 10.,
                        rod_mm: 40.,
                        reversed: false,
                    }
                } else {
                    MotionDrive::CrankSlider {
                        radius_mm: 10.,
                        rod_mm: 40.,
                        reversed: false,
                    }
                });
            }
        }
        match &mut self.motion.drive {
            MotionDrive::Ratio { ratio } => {
                let unit = ratio_unit(driver, self.motion.coordinate);
                changed |= NumericField::new(&localized_format!("Multiplier", "Faktor"), unit)
                    .draft_value(ui, ratio, &mut self.malformed[0])
                    .input
                    .changed();
                if *ratio == 0. {
                    ui.colored_label(
                        ui.visuals().error_fg_color,
                        localized_format!(
                            "Enter a nonzero multiplier.",
                            "Der Faktor darf nicht null sein."
                        ),
                    );
                }
            }
            MotionDrive::CrankSlider {
                radius_mm,
                rod_mm,
                reversed,
            }
            | MotionDrive::CrankRod {
                radius_mm,
                rod_mm,
                reversed,
            } => {
                changed |=
                    NumericField::new(&localized_format!("Crank radius", "Kurbelradius"), "mm")
                        .draft_value(ui, radius_mm, &mut self.malformed[0])
                        .input
                        .changed();
                changed |= NumericField::new(&localized_format!("Rod length", "Pleuellänge"), "mm")
                    .draft_value(ui, rod_mm, &mut self.malformed[1])
                    .input
                    .changed();
                changed |= ui
                    .checkbox(
                        reversed,
                        localized_format!("Reverse direction", "Richtung umkehren"),
                    )
                    .changed();
                if *radius_mm <= 0. || *rod_mm <= *radius_mm {
                    ui.colored_label(
                        ui.visuals().error_fg_color,
                        localized_format!(
                            "The radius must be positive and shorter than the rod.",
                            "Der Radius muss positiv und kürzer als das Pleuel sein."
                        ),
                    );
                }
            }
        }
        let mut offset = if angular {
            self.motion.offset.to_degrees()
        } else {
            self.motion.offset
        };
        if NumericField::new(
            &localized_format!("Offset at zero", "Versatz bei null"),
            if angular { "deg" } else { "mm" },
        )
        .draft_value(ui, &mut offset, &mut self.malformed[2])
        .input
        .changed()
        {
            if self.malformed[2].is_none() {
                self.motion.offset = if angular { offset.to_radians() } else { offset };
            }
            changed = true;
        }
        changed
    }
}
