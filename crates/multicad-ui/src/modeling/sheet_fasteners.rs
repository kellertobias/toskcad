//! Add or edit a mounting pattern while keeping other sheet hardware.
use super::{
    FormStamp, PreviewState,
    dimension::DimensionField,
    form::{self, FormAction, ModelEvent, ModelRequest},
};
use crate::localization::{localized_format, text};
use crate::{egui, viewport::Scene};
use multicad_core::{
    commands::{Actor, Session},
    document::{Document, EntityData, EntityId},
    model::{
        self, CaptiveKind, CutoutFace, HardwarePreset, HardwareSide, MountingPattern,
        SheetAttachment, Thread,
    },
};

#[derive(Clone, Debug)]
pub struct FastenerCommand {
    feature: EntityId,
    pub(super) part: EntityId,
    edit: Option<usize>,
    pattern: MountingPattern,
}

impl FastenerCommand {
    pub(super) fn prepare(
        &self,
        session: &Session,
        actor: Actor,
    ) -> Result<model::ModelPrepared, String> {
        let mut sheet = model::read_sheet(session.document(), self.feature)
            .map_err(|error| error.to_string())?;
        if sheet.output.body != self.part {
            return Err("The selected sheet Part changed".into());
        }
        if let Some(index) = self.edit {
            *sheet
                .fasteners
                .get_mut(index)
                .ok_or("The selected pattern changed")? = self.pattern.clone();
        } else {
            sheet.fasteners.push(self.pattern.clone());
        }
        model::prepare_sheet_fasteners(
            session,
            session.revision(),
            actor,
            self.feature,
            &sheet.fasteners,
        )
        .map(|prepared| prepared.model)
        .map_err(|error| error.to_string())
    }
}

/// Hardware Parts are generated in definition coordinates. Only one physical
/// occurrence at that pose can use these Parts without separate placements.
pub(super) fn check_placement(
    document: &Document,
    part: EntityId,
    scene: &Scene,
) -> Result<(), String> {
    if !document.entities().any(
        |entity| matches!(entity.data, EntityData::Instance { component, .. } if component == part),
    ) {
        return Ok(());
    }
    let info = scene
        .assembly_evaluation()
        .ok_or("Placed sheets require a current native placement check")?;
    let mut occurrences = info.leaves.iter().filter(|leaf| leaf.component == part);
    if occurrences
        .next()
        .is_some_and(|leaf| leaf.pose == Default::default())
        && occurrences.next().is_none()
    {
        Ok(())
    } else {
        Err(
            "Adding fasteners requires an unplaced sheet or one occurrence at its definition pose"
                .into(),
        )
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Screw,
    Standoff,
    Captive(CaptiveKind),
}

impl Kind {
    fn label(self) -> &'static str {
        match self {
            Self::Screw => "Socket-head screw",
            Self::Standoff => "Hex standoff",
            Self::Captive(CaptiveKind::ThreadedStud) => "Threaded stud",
            Self::Captive(CaptiveKind::SpacerStud) => "Spacer stud",
            Self::Captive(CaptiveKind::ThreadedNut) => "Threaded nut",
        }
    }
}

pub(super) struct FastenerPanel {
    stamp: FormStamp,
    feature: EntityId,
    part: EntityId,
    name: String,
    flanges: Vec<u32>,
    existing: Vec<MountingPattern>,
    edit: Option<usize>,
    kind: Kind,
    attachment: SheetAttachment,
    body: DimensionField,
    height: DimensionField,
    hole: DimensionField,
    upset: DimensionField,
    custom_clearance: bool,
    suppressed: bool,
    face: CutoutFace,
    side: HardwareSide,
    thread: Thread,
    length: DimensionField,
    washers: bool,
    nut: bool,
    points: Vec<[DimensionField; 2]>,
}

fn choice<T: Copy + Eq>(
    ui: &mut egui::Ui,
    title: &'static str,
    selected: &mut T,
    values: impl IntoIterator<Item = T>,
    label: fn(T) -> &'static str,
) -> bool {
    let before = *selected;
    ui.horizontal(|ui| {
        ui.label(text(title));
        egui::ComboBox::from_id_salt(("sheet-fastener", title))
            .width(ui.available_width())
            .selected_text(text(label(before)))
            .show_ui(ui, |ui| {
                for item in values {
                    ui.selectable_value(selected, item, text(label(item)));
                }
            });
    });
    *selected != before
}

fn field(mm: f64) -> DimensionField {
    DimensionField::from_dimension(&model::length(mm), "mm").expect("valid length field")
}

fn face_label(face: CutoutFace) -> String {
    match face {
        CutoutFace::Base => text("Base sheet").into(),
        CutoutFace::Flange { index } => localized_format!("Flange {}", "Flansch {}", index + 1),
    }
}

fn pattern_label(pattern: &MountingPattern) -> String {
    let kind = match &pattern.preset {
        HardwarePreset::Captive {
            item,
            thread,
            attachment,
            ..
        } => format!(
            "{} {} · {}",
            thread.label(),
            text(Kind::Captive(*item).label()),
            text(attachment.label())
        ),
        HardwarePreset::Screw {
            thread,
            washers,
            nut,
            ..
        } => {
            let mut label = format!("{} {}", thread.label(), text(Kind::Screw.label()));
            if *washers {
                label.push_str(" + ");
                label.push_str(text("Washers"));
            }
            if *nut {
                label.push_str(" + ");
                label.push_str(text("Hex nuts"));
            }
            label
        }
        HardwarePreset::Standoff { thread, .. } => {
            format!("{} {}", thread.label(), text(Kind::Standoff.label()))
        }
        HardwarePreset::Insert { designation, .. } => designation.clone(),
    };
    localized_format!(
        "{kind} · {} · {} points",
        "{kind} · {} · {} Punkte",
        face_label(pattern.face),
        pattern.points.len()
    )
}

impl FastenerPanel {
    pub(super) fn new(document: &Document, target: EntityId) -> Result<Self, String> {
        let selected = document.get(target).ok_or("Select a sheet-metal Part")?;
        let target = match selected.data {
            EntityData::Instance { component, .. } => component,
            _ => target,
        };
        let feature = model::sheet_feature(document, target).unwrap_or(target);
        let sheet = model::read_sheet(document, feature)
            .map_err(|_| "Select a sheet-metal Part, feature, or placed sheet".to_owned())?;
        let part = sheet.output.body;
        let name = document
            .get(part)
            .ok_or("The sheet Part is missing")?
            .name
            .clone();
        let suppressed = document.get(feature).is_some_and(|entity| {
            matches!(
                entity.data,
                EntityData::Feature {
                    suppressed: true,
                    ..
                }
            )
        });
        Ok(Self {
            stamp: FormStamp::new(),
            feature,
            part,
            name,
            flanges: sheet.flanges.iter().map(|flange| flange.edge).collect(),
            existing: sheet.fasteners,
            edit: None,
            kind: Kind::Screw,
            attachment: SheetAttachment::SpotWeld,
            body: field(8.),
            height: field(1.),
            hole: field(5.),
            upset: field(1.5),
            custom_clearance: false,
            suppressed,
            face: CutoutFace::Base,
            side: HardwareSide::Material,
            thread: Thread::M3,
            length: field(12.),
            washers: false,
            nut: false,
            points: vec![[field(10.), field(10.)]],
        })
    }

    pub(super) fn stamp(&self) -> FormStamp {
        self.stamp
    }

    fn needs_hole(&self) -> bool {
        self.attachment != SheetAttachment::SpotWeld
            || (self.kind == Kind::Captive(CaptiveKind::ThreadedNut) && self.custom_clearance)
    }

    fn select_pattern(&mut self, document: &Document, index: Option<usize>) -> Result<(), String> {
        let mut next = Self::new(document, self.feature)?;
        next.edit = index;
        next.stamp = self.stamp;
        if let Some(i) = index {
            let pattern = self.existing.get(i).ok_or("Missing pattern")?;
            let read = |value| DimensionField::from_dimension(value, "mm");
            next.face = pattern.face;
            next.side = pattern.side;
            next.points = pattern
                .points
                .iter()
                .map(|[u, v]| Ok([read(u)?, read(v)?]))
                .collect::<Result<_, String>>()?;
            match &pattern.preset {
                HardwarePreset::Screw {
                    thread,
                    length,
                    washers,
                    nut,
                } => {
                    next.thread = *thread;
                    next.length = read(length)?;
                    next.washers = *washers;
                    next.nut = *nut;
                }
                HardwarePreset::Standoff {
                    thread,
                    length,
                    across_flats,
                } => {
                    next.kind = Kind::Standoff;
                    next.thread = *thread;
                    next.length = read(length)?;
                    next.body = read(across_flats)?;
                }
                HardwarePreset::Captive {
                    item,
                    thread,
                    attachment,
                    body_diameter,
                    height,
                    length,
                    hole_diameter,
                    upset_height,
                } => {
                    next.kind = Kind::Captive(*item);
                    next.thread = *thread;
                    next.attachment = *attachment;
                    next.body = read(body_diameter)?;
                    next.height = read(height)?;
                    if let Some(value) = length {
                        next.length = read(value)?;
                    }
                    if let Some(value) = hole_diameter {
                        next.custom_clearance = true;
                        next.hole = read(value)?;
                    }
                    if let Some(value) = upset_height {
                        next.upset = read(value)?;
                    }
                }
                HardwarePreset::Insert { .. } => {
                    return Err("Edit catalogue inserts via MCP".into());
                }
            }
        }
        *self = next;
        Ok(())
    }

    fn choose_pattern(&mut self, ui: &mut egui::Ui, document: &Document) -> bool {
        if self.existing.is_empty() {
            return false;
        }
        let mut choice = self.edit;
        let new = text("Add pattern");
        egui::ComboBox::from_id_salt("sheet-fastener-edit")
            .width(ui.available_width())
            .selected_text(choice.map_or_else(
                || new.to_owned(),
                |i| localized_format!("Edit pattern {}", "Muster {} bearbeiten", i + 1),
            ))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut choice, None, new);
                for (index, pattern) in self.existing.iter().enumerate() {
                    let label = format!("{} · {}", index + 1, pattern_label(pattern));
                    ui.add_enabled_ui(
                        !matches!(pattern.preset, HardwarePreset::Insert { .. }),
                        |ui| {
                            ui.selectable_value(&mut choice, Some(index), label);
                        },
                    )
                    .response
                    .on_disabled_hover_text(text("Edit catalogue inserts via MCP"));
                }
            });
        if choice == self.edit {
            return false;
        }
        if let Err(error) = self.select_pattern(document, choice) {
            ui.colored_label(egui::Color32::LIGHT_RED, error);
            return false;
        }
        true
    }

    fn dimensions(&mut self, ui: &mut egui::Ui) -> bool {
        let mut changed = false;
        match self.kind {
            Kind::Screw => {
                changed |= self.length.show_named(
                    ui,
                    "screw-length",
                    "Screw length",
                    "Length below the head",
                );
                changed |= ui.checkbox(&mut self.washers, text("Washers")).changed();
                changed |= ui.checkbox(&mut self.nut, text("Hex nuts")).changed();
            }
            Kind::Standoff => {
                changed |= self.body.show_named(
                    ui,
                    "standoff-width",
                    "Across flats",
                    "Width of the hexagonal body",
                );
                changed |= self.length.show_named(
                    ui,
                    "standoff-length",
                    "Height",
                    "Height above the sheet",
                );
            }
            Kind::Captive(item) => {
                changed |= choice(
                    ui,
                    "Attachment",
                    &mut self.attachment,
                    [
                        SheetAttachment::SpotWeld,
                        SheetAttachment::PressFit,
                        SheetAttachment::Rivet,
                    ],
                    SheetAttachment::label,
                );
                changed |= self.body.show_named(
                    ui,
                    "captive-od",
                    "Body diameter",
                    "Installed outside diameter",
                );
                let height = match item {
                    CaptiveKind::ThreadedStud => "Shoulder height",
                    CaptiveKind::SpacerStud => "Spacer height",
                    CaptiveKind::ThreadedNut => "Nut height",
                };
                changed |=
                    self.height
                        .show_named(ui, "captive-height", height, "Height above the sheet");
                if item != CaptiveKind::ThreadedNut {
                    changed |= self.length.show_named(
                        ui,
                        "captive-thread",
                        "Thread length",
                        "Exposed length beyond the body",
                    );
                }
                if self.attachment == SheetAttachment::SpotWeld {
                    if item == CaptiveKind::ThreadedNut {
                        changed |= ui
                            .checkbox(&mut self.custom_clearance, text("Custom clearance hole"))
                            .changed();
                        if !self.custom_clearance {
                            ui.small(localized_format!(
                                "Clearance Ø{} mm",
                                "Durchgangsbohrung Ø{} mm",
                                self.thread.data().clearance
                            ));
                        }
                    } else {
                        ui.small(text("Welded studs leave the sheet intact."));
                    }
                }
                if self.needs_hole() {
                    changed |= self.hole.show_named(
                        ui,
                        "captive-hole",
                        "Hole diameter",
                        "Use the supplier's mounting hole diameter",
                    );
                }
                if self.attachment == SheetAttachment::Rivet {
                    changed |= self.upset.show_named(
                        ui,
                        "captive-upset",
                        "Rear collar height",
                        "Set collar on the opposite side, same diameter as body",
                    );
                }
                ui.small(text("Nominal shape. Check dimensions and sheet thickness against the supplier's data."));
            }
        }
        changed
    }

    pub(super) fn request(
        &self,
        document: &Document,
        enabled: bool,
    ) -> Result<FastenerCommand, String> {
        if !enabled {
            return Err("The native modeling preview provider is unavailable".into());
        }
        if self.suppressed {
            return Err("Unsuppress the sheet-metal feature before adding fasteners".into());
        }
        if self.edit.is_none() && self.existing.len() >= model::MAX_PATTERNS {
            return Err(format!(
                "This sheet already has the limit of {} patterns",
                model::MAX_PATTERNS
            ));
        }
        let points = self
            .points
            .iter()
            .map(|[u, v]| Ok([u.resolve(document)?, v.resolve(document)?]))
            .collect::<Result<_, String>>()?;
        Ok(FastenerCommand {
            feature: self.feature,
            part: self.part,
            edit: self.edit,
            pattern: MountingPattern {
                preset: match self.kind {
                    Kind::Screw => HardwarePreset::Screw {
                        thread: self.thread,
                        length: self.length.resolve(document)?,
                        washers: self.washers,
                        nut: self.nut,
                    },
                    Kind::Standoff => HardwarePreset::Standoff {
                        thread: self.thread,
                        length: self.length.resolve(document)?,
                        across_flats: self.body.resolve(document)?,
                    },
                    Kind::Captive(item) => HardwarePreset::Captive {
                        item,
                        thread: self.thread,
                        attachment: self.attachment,
                        body_diameter: self.body.resolve(document)?,
                        height: self.height.resolve(document)?,
                        length: (item != CaptiveKind::ThreadedNut)
                            .then(|| self.length.resolve(document))
                            .transpose()?,
                        hole_diameter: self
                            .needs_hole()
                            .then(|| self.hole.resolve(document))
                            .transpose()?,
                        upset_height: (self.attachment == SheetAttachment::Rivet)
                            .then(|| self.upset.resolve(document))
                            .transpose()?,
                    },
                },
                face: self.face,
                side: self.side,
                points,
            },
        })
    }

    pub(super) fn remember(&mut self, command: &FastenerCommand) {
        match &command.pattern.preset {
            HardwarePreset::Screw { length, .. } => self.length.remember(length),
            HardwarePreset::Standoff {
                length,
                across_flats,
                ..
            } => {
                self.length.remember(length);
                self.body.remember(across_flats);
            }
            HardwarePreset::Captive {
                length,
                body_diameter,
                height,
                hole_diameter,
                upset_height,
                ..
            } => {
                self.body.remember(body_diameter);
                self.height.remember(height);
                if let Some(value) = length {
                    self.length.remember(value);
                }
                if let Some(value) = hole_diameter {
                    self.hole.remember(value);
                }
                if let Some(value) = upset_height {
                    self.upset.remember(value);
                }
            }
            HardwarePreset::Insert { .. } => {}
        }
        for ([u, v], [saved_u, saved_v]) in self.points.iter_mut().zip(&command.pattern.points) {
            u.remember(saved_u);
            v.remember(saved_v);
        }
    }

    pub(super) fn show(
        &mut self,
        ui: &mut egui::Ui,
        document: &Document,
        enabled: bool,
        preview: PreviewState<'_>,
    ) -> Option<ModelEvent> {
        ui.label(&self.name);
        let mut changed = self.choose_pattern(ui, document);
        ui.small(text("Mounting points use the selected face's local coordinates. Preview checks that the new hardware fits the sheet."));
        if choice(
            ui,
            "Fastener",
            &mut self.kind,
            [
                Kind::Screw,
                Kind::Standoff,
                Kind::Captive(CaptiveKind::ThreadedStud),
                Kind::Captive(CaptiveKind::SpacerStud),
                Kind::Captive(CaptiveKind::ThreadedNut),
            ],
            Kind::label,
        ) {
            changed = true;
            self.height = field(match self.kind {
                Kind::Captive(CaptiveKind::SpacerStud) => 8.,
                Kind::Captive(CaptiveKind::ThreadedNut) => 4.,
                _ => 1.,
            });
        }
        ui.horizontal(|ui| {
            ui.label(crate::localization::text("Mounting face"));
            egui::ComboBox::from_id_salt("sheet-fastener-face")
                .selected_text(face_label(self.face))
                .show_ui(ui, |ui| {
                    changed |= ui
                        .selectable_value(
                            &mut self.face,
                            CutoutFace::Base,
                            crate::localization::text("Base sheet"),
                        )
                        .changed();
                    for (index, edge) in self.flanges.iter().enumerate() {
                        let face = CutoutFace::Flange {
                            index: index as u32,
                        };
                        changed |= ui
                            .selectable_value(
                                &mut self.face,
                                face,
                                localized_format!(
                                    "Flange {} · base edge {}",
                                    "Flansch {} · Basiskante {}",
                                    index + 1,
                                    edge + 1
                                ),
                            )
                            .changed();
                    }
                });
        });
        changed |= choice(
            ui,
            "Mounting side",
            &mut self.side,
            [HardwareSide::Material, HardwareSide::Base],
            |side| match side {
                HardwareSide::Material => "Material side",
                HardwareSide::Base => "Base side",
            },
        );
        changed |= choice(
            ui,
            "Metric thread",
            &mut self.thread,
            [Thread::M3, Thread::M4, Thread::M5, Thread::M6],
            Thread::label,
        );
        changed |= self.dimensions(ui);

        let mut remove = None;
        let can_remove = self.points.len() > 1;
        let [u_help, v_help] = match self.face {
            CutoutFace::Base => [
                "Along the base sheet's U axis",
                "Along the base sheet's V axis",
            ],
            CutoutFace::Flange { .. } => [
                "Along the edge from the flange start",
                "Along the leg from the end of its last bend",
            ],
        };
        for (index, [u, v]) in self.points.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                ui.label(crate::localization::localized_format!(
                    "Mounting point {}",
                    "Montagepunkt {}",
                    index + 1
                ));
                if can_remove
                    && ui
                        .small_button(crate::localization::text("Remove"))
                        .clicked()
                {
                    remove = Some(index);
                }
            });
            changed |= u.show_named(ui, ("screw-point-u", index), "U", u_help);
            changed |= v.show_named(ui, ("screw-point-v", index), "V", v_help);
        }
        if let Some(index) = remove {
            self.points.remove(index);
            changed = true;
        }
        if ui
            .add_enabled(
                self.points.len() < model::MAX_PATTERN_POINTS,
                egui::Button::new(crate::localization::text("Add mounting point")),
            )
            .clicked()
        {
            self.points
                .push([field(10. * (self.points.len() + 1) as f64), field(10.)]);
            changed = true;
        }

        if changed {
            self.stamp.changed();
        }
        let request = self.request(document, enabled);
        if let Err(error) = &request {
            ui.colored_label(
                egui::Color32::LIGHT_RED,
                crate::localization::feedback(error),
            );
        }
        form::preview_status(ui, self.stamp, preview);
        match form::actions(ui, request.is_ok(), changed, self.stamp, preview) {
            Some(FormAction::Cancel) => Some(ModelEvent::Cancel),
            Some(FormAction::Apply) => Some(ModelEvent::Apply),
            Some(FormAction::Preview) => request.ok().map(|request| {
                self.remember(&request);
                ModelEvent::Preview {
                    stamp: self.stamp,
                    request: ModelRequest::SheetFasteners(Box::new(request)),
                }
            }),
            None if changed => Some(ModelEvent::Changed),
            None => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modeling::{ModelToolController, native_fixture::NativeBackend};
    use multicad_core::{
        commands::Channel,
        project_file::{self, ProjectResources},
    };
    use std::time::{Duration, Instant};

    #[test]
    fn captive_pattern_reopens_and_changes_attachment_in_place() {
        let project = project_file::read(
            &mut include_bytes!("../../../../examples/front-panel.tcd").as_slice(),
            Default::default(),
            &project_file::supported_capabilities(),
        )
        .unwrap()
        .project;
        let mut session = Session::new(project.document).unwrap();
        let target = session
            .document()
            .entities()
            .find(|entity| entity.name == "Sheet-metal front panel")
            .unwrap()
            .id;
        let mut panel = FastenerPanel::new(session.document(), target).unwrap();
        let index = panel.existing.len();
        panel.kind = Kind::Captive(CaptiveKind::SpacerStud);
        panel.height = field(9.);
        panel.attachment = SheetAttachment::Rivet;
        let request = panel.request(session.document(), true).unwrap();
        let prepared = request
            .prepare(&session, Actor::local(Channel::Ui))
            .unwrap();
        session.commit(prepared.prepared).unwrap();
        let feature = panel.feature;
        let hardware = model::sheet_hardware(session.document(), feature).unwrap();
        let mut panel = FastenerPanel::new(session.document(), target).unwrap();
        panel
            .select_pattern(session.document(), Some(index))
            .unwrap();
        assert_eq!(
            panel.request(session.document(), true).unwrap().pattern,
            request.pattern
        );
        panel.attachment = SheetAttachment::SpotWeld;
        let request = panel.request(session.document(), true).unwrap();
        assert!(matches!(
            request.pattern.preset,
            HardwarePreset::Captive {
                hole_diameter: None,
                upset_height: None,
                attachment: SheetAttachment::SpotWeld,
                ..
            }
        ));
        let prepared = request
            .prepare(&session, Actor::local(Channel::Ui))
            .unwrap();
        session.commit(prepared.prepared).unwrap();
        assert_eq!(
            model::sheet_hardware(session.document(), feature).unwrap(),
            hardware
        );
        let (_, _, _, part) = hardware.iter().find(|row| row.0 as usize == index).unwrap();
        assert!(
            session
                .document()
                .get(*part)
                .unwrap()
                .name
                .contains("Spot weld")
        );
    }

    #[test]
    fn native_preview_appends_a_metric_pattern_to_the_shipped_placed_sheet() {
        let project = project_file::read(
            &mut include_bytes!("../../../../examples/front-panel.tcd").as_slice(),
            Default::default(),
            &project_file::supported_capabilities(),
        )
        .unwrap()
        .project;
        let mut session = Session::new(project.document).unwrap();
        let resources: &ProjectResources = &project.resources;
        let target = session
            .document()
            .entities()
            .find(|entity| entity.name == "Sheet-metal front panel")
            .unwrap()
            .id;
        let panel = FastenerPanel::new(session.document(), target).unwrap();
        let feature = panel.feature;
        let existing = panel.existing;
        let original_hardware = model::sheet_hardware(session.document(), feature).unwrap();
        let mut controller = ModelToolController::default();
        controller.set_backend(Box::new(NativeBackend::new()));
        controller
            .begin_sheet_fasteners(&session, resources, target, Channel::Ui)
            .unwrap();
        let ctx = egui::Context::default();
        for time in [0., 0.5] {
            ctx.run_ui(
                egui::RawInput {
                    time: Some(time),
                    ..Default::default()
                },
                |ui| {
                    controller.tick_auto_preview(ui, &session, resources, false);
                },
            )
            .drop_without_applying_deltas();
        }
        assert!(!controller.can_apply(&session, resources));
        let deadline = Instant::now() + Duration::from_secs(20);
        while !controller.can_apply(&session, resources) {
            controller.poll(&session, resources);
            assert!(controller.error().is_none(), "{:?}", controller.error());
            assert!(
                Instant::now() < deadline,
                "Native fastener preview timed out"
            );
            std::thread::sleep(Duration::from_millis(4));
        }
        assert_eq!(session.revision(), 0);
        assert_eq!(
            model::read_sheet(session.document(), feature)
                .unwrap()
                .fasteners,
            existing
        );
        controller.apply(&mut session, resources).unwrap();
        let result = model::read_sheet(session.document(), feature).unwrap();
        assert_eq!(&result.fasteners[..existing.len()], existing);
        let added = result.fasteners.last().unwrap();
        assert_eq!(result.fasteners.len(), existing.len() + 1);
        assert!(matches!(
            added.preset,
            HardwarePreset::Screw {
                thread: Thread::M3,
                ..
            }
        ));
        assert_eq!(added.points, vec![[model::length(10.), model::length(10.)]]);
        let hardware = model::sheet_hardware(session.document(), feature).unwrap();
        assert_eq!(hardware.len(), original_hardware.len() + 1);
        assert!(original_hardware.iter().all(|item| hardware.contains(item)));
        session
            .undo(session.revision(), Actor::local(Channel::Ui))
            .unwrap();
        assert_eq!(
            model::sheet_hardware(session.document(), feature).unwrap(),
            original_hardware
        );
    }
}
