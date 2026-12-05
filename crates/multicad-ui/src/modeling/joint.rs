//! Wood joint inspector: miter panels to battens, or join panel pairs with a
//! butt (either panel through), miter or finger joint, or panels that meet
//! face to edge with loose tenons (Domino style). Every pair's cuts preview
//! and apply together; an applied joint reopens to change its settings.
mod guide;
#[cfg(test)]
mod placement_tests;
mod schematics;
#[cfg(test)]
mod selection_tests;
mod viewport;
use super::{
    FormStamp, PreviewState,
    diagram::{self, Choice},
    dimension::DimensionField,
    form::{self, FormAction, ModelEvent, ModelRequest},
};
use crate::{controls, egui};
use multicad_core::{
    commands::{Actor, Session},
    document::{Document, EntityId},
    model::{
        self, LooseTenonSpec, ModelPrepared, PanelJointDefinition, PanelJointKind, PanelJointPair,
        length,
    },
};

/// The typed intent sent to native preview and Apply.
#[derive(Clone, Debug)]
pub struct JointCommand {
    pub existing: Option<EntityId>,
    pub name: String,
    pub joint: PanelJointDefinition,
}
impl JointCommand {
    pub(super) fn prepare(&self, session: &Session, actor: Actor) -> Result<ModelPrepared, String> {
        let revision = session.revision();
        match self.existing {
            Some(id) => {
                model::prepare_panel_joint_edit(session, revision, actor, id, &self.joint.kind)
            }
            None => model::prepare_panel_joint(session, revision, actor, &self.name, &self.joint),
        }
        .map(|p| p.model)
        .map_err(|e| e.to_string())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    ButtA,
    ButtB,
    Miter,
    Finger,
    LooseTenon,
    Dowels,
}
/// Box seams use the same corner joint schematics. The first face runs
/// through a butt joint and is identified as A by the inspector.
pub(super) fn paint_box_seam(
    painter: &egui::Painter,
    rect: egui::Rect,
    kind: model::WoodBoxJoint,
    style: &egui::Style,
) {
    let kind = match kind {
        model::WoodBoxJoint::Butt => Kind::ButtA,
        model::WoodBoxJoint::Mitre => Kind::Miter,
        model::WoodBoxJoint::Finger => Kind::Finger,
    };
    schematics::paint(painter, rect, kind, style);
}

/// Loose-tenon settings in the Inspector.
#[derive(Clone, Debug)]
pub(super) struct TenonFields {
    thickness: DimensionField,
    width: DimensionField,
    length: DimensionField,
    count: u32,
    inset: DimensionField,
    offset: DimensionField,
    face_depth: DimensionField,
    edge_depth: DimensionField,
    face_play: DimensionField,
    edge_play: DimensionField,
    fit: DimensionField,
}
fn mm(v: f64) -> DimensionField {
    DimensionField::from_dimension(&length(v), "mm").expect("literal")
}
/// The example loose tenon: a Festool DOMINO 8 × 22 × 40 mm tenon cut with
/// the 8 mm DF 500 cutter, 15 mm into an 18 mm face (3 mm left behind) and
/// 28 mm into the mating end, tight in the end mortise and with 6 mm play
/// along the face mortise, two per joint 60 mm in from each end. These are
/// editable example values, not a tested machine compatibility claim.
impl Default for TenonFields {
    fn default() -> Self {
        Self {
            thickness: mm(8.),
            width: mm(22.),
            length: mm(40.),
            count: 2,
            inset: mm(60.),
            offset: mm(0.),
            face_depth: mm(15.),
            edge_depth: mm(28.),
            face_play: mm(6.),
            edge_play: mm(0.),
            fit: mm(0.),
        }
    }
}
impl TenonFields {
    pub(super) fn of(spec: &LooseTenonSpec) -> Result<Self, String> {
        let f = |d| DimensionField::from_dimension(d, "mm");
        Ok(Self {
            thickness: f(&spec.thickness)?,
            width: f(&spec.width)?,
            length: f(&spec.length)?,
            count: spec.count,
            inset: f(&spec.inset)?,
            offset: match &spec.offset {
                Some(o) => f(o)?,
                None => mm(0.),
            },
            face_depth: f(&spec.face_depth)?,
            edge_depth: f(&spec.edge_depth)?,
            face_play: f(&spec.face_play)?,
            edge_play: f(&spec.edge_play)?,
            fit: f(&spec.fit)?,
        })
    }
    pub(super) fn spec(&self, document: &Document) -> Result<LooseTenonSpec, String> {
        let r = |f: &DimensionField| f.resolve(document);
        let offset = r(&self.offset)?;
        Ok(LooseTenonSpec {
            thickness: r(&self.thickness)?,
            width: r(&self.width)?,
            length: r(&self.length)?,
            count: self.count,
            inset: r(&self.inset)?,
            offset: (self.offset.text.trim() != "0").then_some(offset),
            face_depth: r(&self.face_depth)?,
            edge_depth: r(&self.edge_depth)?,
            face_play: r(&self.face_play)?,
            edge_play: r(&self.edge_play)?,
            fit: r(&self.fit)?,
        })
    }
    pub(super) fn show(&mut self, ui: &mut egui::Ui) -> bool {
        let mut changed = false;
        ui.small(crate::localization::text("Tenon: a rounded slot shape, thickness = cutter diameter, width including the rounded ends."));
        changed |= self.thickness.show(
            ui,
            crate::localization::text("Tenon thickness"),
            crate::localization::text("Cutter diameter"),
        );
        changed |= self.width.show(
            ui,
            crate::localization::text("Tenon width"),
            crate::localization::text("Along the joint, including the rounded ends"),
        );
        changed |= self.length.show(
            ui,
            crate::localization::text("Tenon length"),
            crate::localization::text("Mortise to mortise"),
        );
        changed |= crate::numeric_field::NumericField::new(
            crate::localization::text("Tenons per pair"),
            "count",
        )
        .value(ui, &mut self.count, 1..=model::MAX_TENONS)
        .input
        .changed();
        changed |= self.inset.show(
            ui,
            crate::localization::text("End inset"),
            crate::localization::text(
                "From each end of the contact to the first and last tenon center",
            ),
        );
        changed |= self.offset.show(
            ui,
            crate::localization::text("Offset"),
            crate::localization::text(
                "Tenon center across the edge panel's thickness, from its middle",
            ),
        );
        changed |= self.face_depth.show(
            ui,
            crate::localization::text("Face mortise depth"),
            crate::localization::text("Into the panel whose face receives the joint"),
        );
        changed |= self.edge_depth.show(
            ui,
            crate::localization::text("End mortise depth"),
            crate::localization::text("Into the end of the panel whose edge meets the face"),
        );
        changed |= self.face_play.show(
            ui,
            crate::localization::text("Face mortise play"),
            crate::localization::text("Extra length beyond the tenon width (0 = tight)"),
        );
        changed |= self.edge_play.show(
            ui,
            crate::localization::text("End mortise play"),
            crate::localization::text("Extra length beyond the tenon width (0 = tight)"),
        );
        changed |= self.fit.show(
            ui,
            crate::localization::text("Thickness fit"),
            crate::localization::text("Extra mortise thickness beyond the tenon thickness"),
        );
        changed
    }
}

pub(super) struct JointPanel {
    stamp: FormStamp,
    existing: Option<EntityId>,
    name: String,
    kind: Kind,
    mixed: bool,
    count: u32,
    fit: DimensionField,
    tenon: TenonFields,
    dowels: super::joinery_fields::DowelFields,
    pairs: Vec<[Option<EntityId>; 2]>,
    /// The (pair, side) the next viewport click fills; None once every
    /// pair is complete, so a click never silently replaces or adds one.
    active: Option<(usize, usize)>,
    /// Pick pair panels by clicking their faces in the viewport.
    place: bool,
    /// Why the last click was not used.
    pick_note: Option<String>,
    error: Option<String>,
}
/// Rectangular panel Parts: (Part, name).
fn panel_parts(document: &Document) -> Vec<(EntityId, String)> {
    model::panels(document)
        .filter_map(|e| {
            let panel = model::read_panel(document, e.id).ok()?;
            if matches!(panel.source, model::PanelSource::Profile { .. }) {
                return None;
            }
            let part = panel.output.body;
            Some((part, document.get(part)?.name.clone()))
        })
        .collect()
}
impl JointPanel {
    pub fn new(name: String) -> Self {
        Self {
            stamp: FormStamp::new(),
            existing: None,
            name,
            kind: Kind::ButtA,
            mixed: false,
            count: 5,
            fit: DimensionField::from_dimension(&length(0.2), "mm").expect("literal"),
            tenon: TenonFields::default(),
            dowels: Default::default(),
            pairs: vec![[None, None]],
            active: Some((0, 0)),
            place: true,
            pick_note: None,
            error: None,
        }
    }
    /// A new loose-tenon joint with the example Domino settings.
    pub fn loose_tenon(name: String) -> Self {
        let mut form = Self::new(name);
        form.kind = Kind::LooseTenon;
        form
    }
    pub fn panel_batten(name: String, pair: PanelJointPair) -> Self {
        let mut form = Self::new(name).with_pair(Some(pair.a), Some(pair.b));
        form.kind = Kind::Miter;
        form.mixed = true;
        form.place = false;
        form
    }
    /// Every chosen panel of every pair, in order.
    pub fn pair_parts(&self) -> Vec<EntityId> {
        self.pairs.iter().flatten().flatten().copied().collect()
    }
    /// Seed the first pair, for example from two selected panels.
    pub fn with_pair(mut self, a: Option<EntityId>, b: Option<EntityId>) -> Self {
        if self.existing.is_none() {
            self.pairs = vec![[a, b]];
            self.active = self.first_open_slot();
        }
        self
    }
    /// Open a saved joint by its own ID or by one of its dependent features.
    pub fn existing(document: &Document, feature: EntityId) -> Result<Self, String> {
        let (joint_id, joint) = if let Ok(joint) = model::read_panel_joint(document, feature) {
            (feature, joint)
        } else {
            let id = match model::read_panel_joint_cut(document, feature) {
                Ok(cut) => cut.joint,
                Err(error) => model::read_loose_tenon(document, feature)
                    .map(|t| t.joint)
                    .map_err(|_| error.to_string())?,
            };
            (
                id,
                model::read_panel_joint(document, id).map_err(|error| error.to_string())?,
            )
        };
        if joint.generated_by.is_some() {
            return Err("Edit this generated connection through the Cabinet inspector".into());
        }
        let mut form = Self::new(
            document
                .get(joint_id)
                .map(|e| e.name.clone())
                .unwrap_or_default(),
        );
        form.existing = Some(joint_id);
        form.pairs = joint.pairs.iter().map(|p| [Some(p.a), Some(p.b)]).collect();
        form.active = None;
        form.mixed = joint
            .pairs
            .iter()
            .any(|&pair| model::panel_batten_pair(document, pair).is_some());
        if form.mixed {
            form.place = false;
        }
        form.kind = match &joint.kind {
            PanelJointKind::ButtAThrough => Kind::ButtA,
            PanelJointKind::ButtBThrough => Kind::ButtB,
            PanelJointKind::Miter => Kind::Miter,
            PanelJointKind::Finger { count, fit } => {
                form.count = *count;
                form.fit = DimensionField::from_dimension(fit, "mm")?;
                Kind::Finger
            }
            PanelJointKind::LooseTenon(spec) => {
                form.tenon = TenonFields::of(spec)?;
                Kind::LooseTenon
            }
            PanelJointKind::Dowels(spec) => {
                form.dowels = super::joinery_fields::DowelFields::of(spec)?;
                Kind::Dowels
            }
        };
        Ok(form)
    }
    pub fn stamp(&self) -> FormStamp {
        self.stamp
    }
    pub fn inspecting_applied_miter(&self) -> bool {
        self.mixed && self.existing.is_some()
    }
    pub fn label(&self) -> &'static str {
        if self.mixed {
            return "Panel and batten joint";
        }
        if self.kind == Kind::Dowels {
            return "Paired dowels";
        }
        if self.kind == Kind::LooseTenon {
            "Loose tenon (Domino)"
        } else {
            "Panel joint"
        }
    }
    pub fn request(&self, document: &Document, enabled: bool) -> Result<JointCommand, String> {
        if self.inspecting_applied_miter() {
            return Err("The panel and batten miter is already applied".into());
        }
        if !enabled {
            return Err("The native modeling preview provider is unavailable".into());
        }
        if self.name.trim().is_empty() || self.name.len() > 1000 {
            return Err("Enter a joint name with 1–1000 bytes".into());
        }
        let pairs = self
            .pairs
            .iter()
            .enumerate()
            .map(|(i, [a, b])| match (a, b) {
                (Some(a), Some(b)) if a == b => Err(format!(
                    "Pair {} uses {} as both A and B; choose two different panels",
                    i + 1,
                    document.get(*a).map_or("one panel", |e| e.name.as_str())
                )),
                (Some(a), Some(b)) => Ok(PanelJointPair { a: *a, b: *b }),
                (None, _) => Err(format!("Choose panel A of pair {}", i + 1)),
                (_, None) => Err(format!("Choose panel B of pair {}", i + 1)),
            })
            .collect::<Result<Vec<_>, _>>()?;
        let kind = match self.kind {
            Kind::ButtA => PanelJointKind::ButtAThrough,
            Kind::ButtB => PanelJointKind::ButtBThrough,
            Kind::Miter => PanelJointKind::Miter,
            Kind::Finger => PanelJointKind::Finger {
                count: self.count,
                fit: self.fit.resolve(document)?,
            },
            Kind::LooseTenon => PanelJointKind::LooseTenon(Box::new(self.tenon.spec(document)?)),
            Kind::Dowels => PanelJointKind::Dowels(Box::new(self.dowels.spec(document)?)),
        };
        let joint = PanelJointDefinition {
            generated_by: None,
            kind,
            pairs,
        };
        if self.mixed {
            let parameters =
                multicad_core::parameters::evaluate(document).map_err(|error| error.to_string())?;
            for pair in 0..joint.pairs.len() {
                model::resolve_panel_joint_pair(document, &parameters, &joint, pair)
                    .map_err(|error| error.to_string())?;
            }
        }
        Ok(JointCommand {
            existing: self.existing,
            name: self.name.clone(),
            joint,
        })
    }
    fn name_field(&mut self, ui: &mut egui::Ui) -> bool {
        ui.label(crate::localization::text("Joint name"));
        ui.add_enabled(
            self.existing.is_none(),
            crate::controls::inspector_text_edit(&mut self.name)
                .desired_width(ui.available_width()),
        )
        .changed()
    }

    fn show_kind(&mut self, ui: &mut egui::Ui) -> bool {
        use crate::localization::text;

        ui.label(text("Joint type"));
        let locked = self.existing.map(|_| self.kind == Kind::LooseTenon);
        let choices = [
            (
                Kind::ButtA,
                "Butt (A runs through)",
                "A stays full length. B stops at A’s face.",
            ),
            (
                Kind::ButtB,
                "Butt (B runs through)",
                "B stays full length. A stops at B’s face.",
            ),
            (Kind::Miter, "Mitre", "Two angled cuts meet at the corner."),
            (
                Kind::Finger,
                "Fingers",
                "Alternating fingers and slots interlock at the corner.",
            ),
            (
                Kind::LooseTenon,
                "Loose tenon (Domino)",
                "A separate tenon fits into mating rounded slots.",
            ),
            (
                Kind::Dowels,
                "Paired dowels",
                "Two dowels align matching holes in A and B.",
            ),
        ]
        .map(|(kind, label, hint)| Choice {
            value: kind,
            label: text(label),
            hint: text(hint),
            art: kind,
        });
        diagram::painted_choices(
            ui,
            (self.stamp.tool, "wood-joint-type"),
            &mut self.kind,
            &choices,
            |kind| locked.is_none_or(|loose| loose == (kind == Kind::LooseTenon)),
            |ui, rect, kind| schematics::paint(&ui.painter_at(rect), rect, *kind, ui.style()),
        )
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        document: &Document,
        enabled: bool,
        preview: PreviewState<'_>,
    ) -> Option<ModelEvent> {
        controls::inspector_layout(ui);
        crate::controls::inspector_tool_label(ui, self.label());
        if self.mixed {
            let changed = self.name_field(ui);
            ui.label(crate::localization::text("Kind"));
            ui.strong(crate::localization::text("Miter"));
            for &[a, b] in &self.pairs {
                let (Some(a), Some(b)) = (a, b) else {
                    continue;
                };
                if let Some(pair) = model::panel_batten_pair(document, PanelJointPair { a, b }) {
                    part_row(ui, document, "Panel", pair.a, super::panel_face::TARGET);
                    part_row(ui, document, "Batten", pair.b, super::panel_face::ROLE_B);
                } else {
                    part_row(ui, document, "Panel A", a, super::panel_face::TARGET);
                    part_row(ui, document, "Panel B", b, super::panel_face::ROLE_B);
                }
            }
            if self.inspecting_applied_miter() {
                ui.separator();
                return ui
                    .button(crate::localization::text("Close"))
                    .clicked()
                    .then_some(ModelEvent::Cancel);
            }
            return self.show_actions(ui, document, enabled, preview, changed);
        }
        ui.small(if self.kind == Kind::Dowels {
            "One panel edge meets the other panel face. Paired circular blind holes follow the actual mating panels."
        } else if self.kind == Kind::LooseTenon {
            "One panel's edge must lie flat on the other panel's face. Each tenon gets a rounded mortise in both panels and the tenons become their own Part."
        } else {
            "Panels must overlap at a right-angle corner: each one runs through the other's thickness to the outside corner. Panels that only touch, butted face to edge, have no corner block; the viewport shows what is missing."
        });
        ui.checkbox(&mut self.place, crate::localization::text("Pick pairs in the viewport"))
            .on_hover_text(crate::localization::text("Click panel A, then panel B, on their visible faces. Use Pick beside A or B to replace one; Add pair for another corner."));
        let mut changed = self.name_field(ui);
        changed |= self.show_kind(ui);
        if self.kind == Kind::LooseTenon {
            changed |= self.tenon.show(ui);
        }
        if self.kind == Kind::Dowels {
            changed |= self.dowels.show(ui);
        }
        if self.kind == Kind::Finger {
            changed |= crate::numeric_field::NumericField::new(
                crate::localization::text("Fingers"),
                "count",
            )
            .value(ui, &mut self.count, 2..=model::MAX_FINGERS)
            .input
            .changed();
            changed |= self.fit.show(
                ui,
                crate::localization::text("Fit"),
                crate::localization::text("Total gap at each finger face"),
            );
        }
        ui.separator();
        ui.strong(crate::localization::text("Panel pairs"));
        let parts = panel_parts(document);
        let name_of = |id: Option<EntityId>| {
            id.and_then(|id| parts.iter().find(|(p, _)| *p == id).map(|(_, n)| n.clone()))
                .unwrap_or_else(|| "Choose a panel".into())
        };
        let mut remove = None;
        let editable = self.existing.is_none();
        let picking = self.place && editable;
        let text = crate::localization::text;
        let button_font = egui::TextStyle::Button.resolve(ui.style());
        let picker_width = [text("Pick"), text("Picking")]
            .into_iter()
            .map(|label| {
                ui.fonts_mut(|fonts| {
                    fonts
                        .layout_no_wrap(label.into(), button_font.clone(), egui::Color32::WHITE)
                        .size()
                        .x
                })
            })
            .fold(0., f32::max)
            + 2. * ui.spacing().button_padding.x;
        let diagnoses = self.diagnoses(document);
        let overhangs = self.overhangs(document);
        for i in 0..self.pairs.len() {
            ui.push_id(i, |ui| {
                ui.label(crate::localization::localized_format!("Pair {}", "Paar {}", i + 1));
                for (k, label) in ["A", "B"].into_iter().enumerate() {
                    let waiting = picking && self.active == Some((i, k));
                    ui.horizontal(|ui| {
                        let color = if k == 0 {
                            super::panel_face::TARGET
                        } else {
                            super::panel_face::ROLE_B
                        };
                        ui.colored_label(color, label);
                        let selector_width = (controls::inspector_width(ui)
                            - if picking { picker_width + ui.spacing().item_spacing.x } else { 0. })
                            .max(0.);
                        ui.add_enabled_ui(editable, |ui| {
                            ui.set_width(selector_width);
                            let before = self.pairs[i][k];
                            controls::inspector_combo(ui, label)
                                .selected_text(if waiting && before.is_none() {
                                    text("Waiting for a click…").to_owned()
                                } else {
                                    name_of(before)
                                })
                                .show_ui(ui, |ui| {
                                    for (id, name) in &parts {
                                        ui.selectable_value(&mut self.pairs[i][k], Some(*id), name);
                                    }
                                });
                            if self.pairs[i][k] != before {
                                changed = true;
                                if self.active == Some((i, k)) {
                                    self.active = self.next_open_slot(i);
                                }
                            }
                        });
                        if picking
                            && ui
                                .add_sized(
                                    egui::vec2(picker_width, ui.spacing().interact_size.y),
                                    egui::Button::selectable(waiting, if waiting { text("Picking") } else { text("Pick") }).truncate(),
                                )
                                .on_hover_text(crate::localization::localized_format!("Click a panel in the viewport to set pair {} panel {label}", "Eine Platte im 3D-Fenster anklicken, um in Paar {} die Platte {label} festzulegen.",
                                    i + 1
                                ))
                                .clicked()
                        {
                            self.active = (!waiting).then_some((i, k));
                            self.pick_note = None;
                        }
                    });
                }
                if let Some(Some(guide)) = diagnoses.get(i) {
                    guide::section(ui, guide);
                } else if let Some(Some(fit)) = overhangs.get(i) {
                    guide::fit_section(ui, document, fit, self.kind);
                }
                if editable && ui.small_button(crate::localization::text("Remove pair")).clicked() {
                    remove = Some(i);
                }
            });
        }
        if picking {
            ui.small(match self.active {
                Some((i, k)) => format!("Next click sets pair {} panel {}", i + 1, ["A", "B"][k]),
                None => "Every pair is chosen. Use Pick beside A or B to replace one, or Add pair."
                    .to_owned(),
            });
        }
        if let Some(note) = &self.pick_note {
            ui.colored_label(
                egui::Color32::LIGHT_RED,
                crate::localization::feedback(note),
            );
        }
        if let Some(i) = remove {
            self.remove_pair(i);
            changed = true;
        }
        if editable && ui.button(crate::localization::text("Add pair")).clicked() {
            self.pairs.push([None, None]);
            self.active = Some((self.pairs.len() - 1, 0));
            changed = true;
        }
        self.show_actions(ui, document, enabled, preview, changed)
    }

    fn show_actions(
        &mut self,
        ui: &mut egui::Ui,
        document: &Document,
        enabled: bool,
        preview: PreviewState<'_>,
        changed: bool,
    ) -> Option<ModelEvent> {
        ui.separator();
        let validation = self.request(document, enabled);
        if !self.mixed || validation.is_ok() {
            form::preview_status(ui, self.stamp, preview);
        }
        if let Err(error) = &validation
            && self.pick_note.as_deref() != Some(error.as_str())
        {
            ui.colored_label(
                egui::Color32::LIGHT_RED,
                crate::localization::feedback(error),
            );
        }
        let action = form::actions(ui, validation.is_ok(), changed, self.stamp, preview);
        if let Some(error) = &self.error {
            ui.colored_label(
                egui::Color32::LIGHT_RED,
                crate::localization::feedback(error),
            );
        }
        if action == Some(FormAction::Cancel) {
            return Some(ModelEvent::Cancel);
        }
        if changed {
            self.stamp.changed();
            self.error = None;
            if action != Some(FormAction::Preview) {
                return Some(ModelEvent::Changed);
            }
        }
        match action {
            Some(FormAction::Preview) => match self.request(document, enabled) {
                Ok(request) => Some(ModelEvent::Preview {
                    stamp: self.stamp,
                    request: ModelRequest::Joint(Box::new(request)),
                }),
                Err(error) => {
                    self.error = Some(error);
                    None
                }
            },
            Some(FormAction::Apply)
                if preview.ready(self.stamp) && self.request(document, enabled).is_ok() =>
            {
                Some(ModelEvent::Apply)
            }
            _ => None,
        }
    }
}

fn part_row(
    ui: &mut egui::Ui,
    document: &Document,
    role: &str,
    part: EntityId,
    color: egui::Color32,
) {
    if let Some(entity) = document.get(part) {
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(color, crate::localization::text(role));
            ui.label(&entity.name);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use multicad_core::{
        commands::{Actor, Channel},
        document::{Entity, EntityData},
        materials::{Grain, LibraryDefinition, Stock, StockKind, prepare_library},
        model::{
            BodyOutput, GrainAxis, PanelDefinition, PanelEdges, PanelPlane, PanelRequest,
            PanelSource,
        },
    };
    use multicad_model::Compiler;

    #[test]
    fn form_joins_a_corner_and_reopens_to_change_the_kind() {
        let actor = || Actor::local(Channel::Ui);
        let mut s = Session::new(Document::new("Joint form").unwrap()).unwrap();
        let birch = Entity::new(
            "Birch",
            EntityData::Material {
                density_kg_m3: None,
                color_rgba: [210, 180, 140, 255],
                section_hatch: None,
            },
        );
        let stock = LibraryDefinition::Stock(Stock {
            material: birch.id,
            paneling: None,
            specification: StockKind::Panel {
                thickness_mm: 18.,
                length_mm: 2500.,
                width_mm: 1250.,
                grain: Grain::None,
            },
        })
        .entity(EntityId::new(), "Ply 18")
        .unwrap();
        let stock_id = stock.id;
        s.commit(prepare_library(&s, 0, actor(), &[birch, stock]).unwrap())
            .unwrap();
        let mut parts = vec![];
        for (name, plane, l, w) in [
            ("Side", PanelPlane::Yz, 400., 300.),
            ("Bottom", PanelPlane::Xy, 600., 400.),
        ] {
            let request = PanelRequest::new(
                name,
                PanelDefinition {
                    output: BodyOutput {
                        body: EntityId::new(),
                    },
                    source: PanelSource::Rectangle {
                        stock: stock_id,
                        plane,
                        origin: [length(0.), length(0.), length(0.)],
                        length: length(l),
                        width: length(w),
                    },
                    grain: GrainAxis::U,
                    edges: PanelEdges::default(),
                    oversize: None,
                },
            );
            parts.push(request.body);
            let p = model::prepare_panel(&s, s.revision(), actor(), &request).unwrap();
            s.commit(p.prepared).unwrap();
        }
        let mut form = JointPanel::new("Corner".into());
        assert!(
            form.request(s.document(), true)
                .unwrap_err()
                .contains("pair 1")
        );
        assert_eq!(panel_parts(s.document()).len(), 2);
        form.pairs = vec![[Some(parts[0]), Some(parts[1])]];
        form.kind = Kind::Miter;
        let prepared = form
            .request(s.document(), true)
            .unwrap()
            .prepare(&s, actor())
            .unwrap();
        assert_eq!(prepared.outputs.len(), 2);
        let cut = prepared.outputs[0].feature;
        let model = Compiler::default()
            .compile(prepared.prepared.document(), 3)
            .unwrap();
        let head = model.snapshot().bodies[&parts[1]];
        let volume = model.solid(head).unwrap().volume_mm3().unwrap();
        assert!((volume - (600. * 400. * 18. - 18. * 18. * 400. / 2.)).abs() < 1e-3);
        s.commit(prepared.prepared).unwrap();
        let mut edit = JointPanel::existing(s.document(), cut).unwrap();
        assert_eq!(edit.kind, Kind::Miter);
        edit.kind = Kind::Finger;
        edit.count = 3;
        let prepared = edit
            .request(s.document(), true)
            .unwrap()
            .prepare(&s, actor())
            .unwrap();
        assert_eq!(prepared.outputs.len(), 2);
    }
}
