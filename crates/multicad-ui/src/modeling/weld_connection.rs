//! Shared Joint inspector for independently placed battens and profiles.
//! Each interface retains its ordered member pair and native end treatment.
use super::{
    FormStamp, PreviewState,
    dimension::DimensionField,
    form::{self, FormAction, ModelEvent, ModelRequest},
    weldment::WeldmentCommand,
};
use crate::{controls, egui};
use multicad_core::{
    commands::Session,
    constraint_sketch::Dimension,
    document::{Document, EntityId},
    materials::{ProfileShape, StockKind},
    model::{self, ConnectionDefinition, ConnectionKind, MemberPath, ResolvedMember, length},
};

const STYLES: [(ConnectionKind, &str); 6] = [
    (ConnectionKind::Miter, "Mitre"),
    (ConnectionKind::Butt, "Butt"),
    (ConnectionKind::Cope, "Cope"),
    (ConnectionKind::Overlap, "Overlap"),
    (ConnectionKind::Notch, "Notch"),
    (ConnectionKind::TabSlot, "Tab and slot"),
];

pub(crate) fn is_batten_part(document: &Document, part: EntityId) -> bool {
    model::member_feature(document, part)
        .and_then(|feature| model::read_member(document, feature).ok())
        .and_then(|member| model::read_profile_stock(document, member.stock).ok())
        .is_some_and(|stock| {
            matches!(
                stock.specification,
                StockKind::Profile {
                    shape: ProfileShape::Rectangular,
                    wall_mm: None,
                    ..
                }
            )
        })
}

fn resolved_member(session: &Session, part: EntityId) -> Result<Option<ResolvedMember>, String> {
    let document = session.document();
    let parameters = session.parameters();
    let feature = model::member_feature(document, part).ok_or("The selected member is missing")?;
    let member = model::read_member(document, feature).map_err(|error| error.to_string())?;
    if matches!(
        model::read_profile_stock(document, member.stock)
            .map_err(|error| error.to_string())?
            .specification,
        StockKind::Profile {
            shape: ProfileShape::ItemLine8_40x40,
            ..
        }
    ) {
        return Err("Slotted aluminum profiles use Connect profiles.".into());
    }
    let path = match &member.path {
        MemberPath::Points { .. } => model::point_path(&member.path, parameters),
        MemberPath::FrameMember { frame, member } => {
            model::frame_member_path(document, parameters, *frame, *member).map(Some)
        }
        // The native preview solves legacy sketch-driven paths.
        MemberPath::SketchLine { .. } => Ok(None),
    }
    .map_err(|error| error.to_string())?;
    path.map(|path| {
        let pose = model::panel_pose_after(document, parameters, part, feature)?;
        model::resolve_member(document, parameters, &member, path).map(|m| m.transformed(pose))
    })
    .transpose()
    .map_err(|error| error.to_string())
}

fn member_parts(document: &Document) -> Vec<(EntityId, String)> {
    model::members(document)
        .filter_map(|e| model::read_member(document, e.id).ok())
        .map(|m| {
            let name = document
                .get(m.output.body)
                .map_or("Member".into(), |e| e.name.clone());
            (m.output.body, name)
        })
        .collect()
}
fn connection_list(document: &Document) -> Vec<(EntityId, String)> {
    model::connections(document)
        .map(|e| (e.id, e.name.clone()))
        .collect()
}
fn combo(
    ui: &mut egui::Ui,
    id: &str,
    empty: &str,
    items: &[(EntityId, String)],
    value: &mut Option<EntityId>,
) -> bool {
    let selected = value
        .and_then(|v| items.iter().find(|(s, _)| *s == v))
        .map_or_else(
            || crate::localization::text(empty).into(),
            |(_, n)| n.clone(),
        );
    let mut changed = false;
    controls::inspector_combo(ui, id)
        .selected_text(selected)
        .show_ui(ui, |ui| {
            for (s, n) in items {
                changed |= ui.selectable_value(value, Some(*s), n).changed();
            }
        });
    changed
}

struct JointDraft {
    kind: ConnectionKind,
    members: [Option<EntityId>; 2],
    gap: DimensionField,
    fit_miters_to_stock: bool,
}
struct JointGeometry {
    a: ResolvedMember,
    b: ResolvedMember,
    gap: f64,
    fit_miters_to_stock: bool,
}
impl JointGeometry {
    fn resolve(&self, kind: ConnectionKind) -> Result<model::ResolvedConnection, String> {
        let result = if self.fit_miters_to_stock && kind == ConnectionKind::Miter {
            model::resolve_stock_miter(&self.a, &self.b, self.gap)
        } else {
            model::resolve_connection(kind, &self.a, &self.b, self.gap)
        };
        result.map_err(|error| error.to_string())
    }
}
impl JointDraft {
    fn new(members: [Option<EntityId>; 2], fit_miters_to_stock: bool) -> Self {
        Self {
            kind: ConnectionKind::Miter,
            members,
            gap: DimensionField::from_dimension(&length(0.), "mm").expect("literal field"),
            fit_miters_to_stock,
        }
    }

    fn pair(&self) -> Option<[EntityId; 2]> {
        let [Some(a), Some(b)] = self.members else {
            return None;
        };
        (a != b).then_some([a, b])
    }

    fn definition(&self, document: &Document) -> Result<ConnectionDefinition, String> {
        let members = self
            .pair()
            .ok_or("Choose two different members for this joint")?;
        let gap = self.gap.resolve(document)?;
        let zero = matches!(gap, Dimension::Literal { value, .. } if value == 0.);
        Ok(ConnectionDefinition {
            kind: self.kind,
            members,
            gap: (!zero).then_some(gap),
            trim_to_stock: self.fit_miters_to_stock && self.kind == ConnectionKind::Miter,
        })
    }

    fn geometry(&self, session: &Session) -> Result<Option<JointGeometry>, String> {
        let connection = self.definition(session.document())?;
        let [a, b] = connection.members;
        let gap = connection
            .gap_mm(session.parameters())
            .map_err(|error| error.to_string())?;
        Ok(resolved_member(session, a)?
            .zip(resolved_member(session, b)?)
            .map(|(a, b)| JointGeometry {
                a,
                b,
                gap,
                fit_miters_to_stock: self.fit_miters_to_stock,
            }))
    }

    fn preview(
        &self,
        session: &Session,
        kind: ConnectionKind,
    ) -> Result<Option<model::ResolvedConnection>, String> {
        self.geometry(session)?
            .map(|geometry| geometry.resolve(kind))
            .transpose()
    }
}

pub(super) struct ConnectionPanel {
    stamp: FormStamp,
    existing: Option<EntityId>,
    selected: Vec<EntityId>,
    wood: bool,
    name: String,
    drafts: Vec<JointDraft>,
    active: usize,
    error: Option<String>,
}
impl ConnectionPanel {
    #[cfg(test)]
    pub fn new(document: &Document, name: String) -> Self {
        Self::selected(document, name, vec![], false)
    }

    pub fn selected(
        document: &Document,
        name: String,
        selected: Vec<EntityId>,
        wood: bool,
    ) -> Self {
        let members = match selected.as_slice() {
            [a, b] => [Some(*a), Some(*b)],
            [a] => [Some(*a), None],
            [] => {
                let parts = member_parts(document);
                match parts.as_slice() {
                    [(a, _), (b, _)] => [Some(*a), Some(*b)],
                    _ => [None; 2],
                }
            }
            _ => [None; 2],
        };
        Self {
            stamp: FormStamp::new(),
            existing: None,
            selected,
            wood,
            name,
            drafts: vec![JointDraft::new(members, !wood)],
            active: 0,
            error: None,
        }
    }

    fn open(&mut self, document: &Document, id: EntityId) -> Result<(), String> {
        let connection = model::read_connection(document, id).map_err(|error| error.to_string())?;
        let gap =
            DimensionField::from_dimension(connection.gap.as_ref().unwrap_or(&length(0.)), "mm")?;
        self.existing = Some(id);
        self.name = document
            .get(id)
            .map(|entity| entity.name.clone())
            .unwrap_or_default();
        self.active = 0;
        self.drafts = vec![JointDraft {
            kind: connection.kind,
            members: connection.members.map(Some),
            gap,
            fit_miters_to_stock: connection.trim_to_stock
                || (!self.wood && connection.kind != ConnectionKind::Miter),
        }];
        Ok(())
    }

    pub fn stamp(&self) -> FormStamp {
        self.stamp
    }

    pub fn label(&self) -> &'static str {
        if self.wood {
            "Batten joint"
        } else {
            "Member joint"
        }
    }

    pub fn affected_parts(&self) -> std::collections::BTreeSet<EntityId> {
        self.drafts
            .iter()
            .flat_map(|draft| draft.members)
            .flatten()
            .collect()
    }

    pub fn preview_caption(&self, document: &Document) -> Option<String> {
        if self.drafts.len() > 1 {
            return Some(crate::localization::localized_format!(
                "{} member joints · pending Apply",
                "Profilverbindungen: {} · noch zu übernehmen",
                self.drafts.len()
            ));
        }
        let draft = &self.drafts[0];
        let [a, b] = draft.pair()?;
        let kind = crate::localization::text(style_label(draft.kind));
        Some(crate::localization::localized_format!(
            "{kind} joint preview · {} and {} · pending Apply",
            "{kind}: Verbindungsvorschau · {} und {} · noch zu übernehmen",
            document.get(a)?.name,
            document.get(b)?.name,
        ))
    }

    pub fn interfaces(&self, session: &Session) -> Vec<([f64; 3], String)> {
        self.drafts
            .iter()
            .enumerate()
            .filter_map(|(index, draft)| {
                let resolved = draft.preview(session, draft.kind).ok().flatten()?;
                Some((
                    resolved.point,
                    format!(
                        "{} · {}",
                        index + 1,
                        crate::localization::text(style_label(draft.kind))
                    ),
                ))
            })
            .collect()
    }

    pub fn validate_interfaces(&self, session: &Session) -> Result<(), String> {
        for (index, draft) in self.drafts.iter().enumerate() {
            draft.preview(session, draft.kind).map_err(|error| {
                if self.drafts.len() == 1 {
                    error
                } else {
                    format!(
                        "{} {} · {error}",
                        crate::localization::text("Joint"),
                        index + 1
                    )
                }
            })?;
        }
        Ok(())
    }

    fn joining_block_members(&self, document: &Document) -> Result<[EntityId; 2], String> {
        if self.existing.is_some() || self.drafts.len() > 1 {
            return Err("Finish the current joint edit before placing a joining block.".into());
        }
        let pair = self.drafts[self.active]
            .pair()
            .ok_or("Choose two Line 8 aluminum slot profiles.")?;
        if pair.into_iter().all(|part| {
            model::member_feature(document, part)
                .and_then(|feature| model::read_member(document, feature).ok())
                .and_then(|member| model::read_profile_stock(document, member.stock).ok())
                .and_then(|stock| model::ProfileSection::from_stock(&stock).ok())
                .is_some_and(|section| section.is_item_line_8_40x40())
        }) {
            Ok(pair)
        } else {
            Err("Joining blocks require two compatible Line 8 aluminum slot profiles.".into())
        }
    }

    fn weld_target(&self, session: &Session) -> Result<EntityId, String> {
        let joint = self
            .existing
            .ok_or("Choose a saved member joint before adding a weld.")?;
        let mut saved =
            model::read_connection(session.document(), joint).map_err(|error| error.to_string())?;
        if matches!(saved.gap, Some(Dimension::Literal { value: 0., .. })) {
            saved.gap = None;
        }
        let draft = &self.drafts[0];
        if draft.definition(session.document())? != saved {
            return Err("Apply the joint changes before adding a weld.".into());
        }
        draft.preview(session, saved.kind)?;
        Ok(joint)
    }

    fn show_metal_actions(
        &self,
        ui: &mut egui::Ui,
        session: &Session,
        enabled: bool,
    ) -> Option<ModelEvent> {
        use crate::localization::text;
        if self.wood {
            return None;
        }
        let block = self.joining_block_members(session.document());
        let weld = self.weld_target(session);
        let mut action = None;
        ui.horizontal_wrapped(|ui| {
            let mut joining = ui.add_enabled(
                enabled && block.is_ok(),
                egui::Button::new(text("Joining block")),
            );
            let mut adding =
                ui.add_enabled(enabled && weld.is_ok(), egui::Button::new(text("Add weld")));
            if let Err(error) = &block {
                joining = joining.on_disabled_hover_text(text(error));
            }
            if let Err(error) = &weld {
                adding = adding.on_disabled_hover_text(text(error));
            }
            if joining.clicked() {
                action = block.as_ref().ok().copied().map(ModelEvent::JoiningBlock);
            } else if adding.clicked() {
                action = weld.as_ref().ok().copied().map(ModelEvent::AddJointWeld);
            }
        });
        if self.drafts[self.active].pair().is_some() {
            if self.existing.is_some() {
                if let Err(error) = &weld {
                    ui.small(text(error));
                }
            } else if let Err(error) = &block {
                ui.small(text(error));
            }
        }
        action
    }

    pub fn request(&self, document: &Document, enabled: bool) -> Result<WeldmentCommand, String> {
        if !enabled {
            return Err("The native modeling preview provider is unavailable".into());
        }
        if self.name.trim().is_empty() || self.name.len() > 1000 {
            return Err("Enter a name with 1–1000 bytes".into());
        }
        if self.drafts.len() == 1 {
            return Ok(WeldmentCommand::Connection {
                existing: self.existing,
                name: self.name.clone(),
                connection: self.drafts[0].definition(document)?,
            });
        }
        self.drafts
            .iter()
            .enumerate()
            .map(|(index, draft)| {
                Ok((
                    format!("{} · {}", self.name, index + 1),
                    draft.definition(document)?,
                ))
            })
            .collect::<Result<Vec<_>, _>>()
            .map(WeldmentCommand::Connections)
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        session: &Session,
        enabled: bool,
        preview: PreviewState<'_>,
    ) -> Option<ModelEvent> {
        use crate::localization::text;
        controls::inspector_form_layout(ui);
        let document = session.document();
        let mut changed = false;
        controls::inspector_tool_label(ui, self.label());
        let parts: Vec<_> = member_parts(document)
            .into_iter()
            .filter(|(id, _)| self.selected.len() < 2 || self.selected.contains(id))
            .filter(|(id, _)| !self.wood || is_batten_part(document, *id))
            .collect();
        let existing: Vec<_> = connection_list(document)
            .into_iter()
            .filter(|(id, _)| {
                self.selected.is_empty()
                    || model::read_connection(document, *id).is_ok_and(|connection| {
                        connection
                            .members
                            .iter()
                            .all(|member| self.selected.contains(member))
                    })
            })
            .collect();
        if !existing.is_empty() {
            let mut pick = self.existing;
            if combo(
                ui,
                "weld-connection-existing",
                "Edit a saved joint",
                &existing,
                &mut pick,
            ) && let Some(id) = pick
            {
                if let Err(error) = self.open(document, id) {
                    self.error = Some(error);
                }
                changed = true;
            }
        }
        if let Some(action) = self.show_metal_actions(ui, session, enabled) {
            return Some(action);
        }
        ui.label(text("Name"));
        changed |= ui
            .add_enabled(
                self.existing.is_none(),
                controls::inspector_text_edit(&mut self.name)
                    .desired_width(controls::inspector_width(ui)),
            )
            .changed();
        if self.selected.len() > 2 {
            let names: Vec<_> = parts.iter().map(|(_, name)| name.as_str()).collect();
            let summary = if self.wood {
                crate::localization::localized_format!(
                    "Selected battens · {}",
                    "Ausgewählte Kanthölzer · {}",
                    names.join(", ")
                )
            } else {
                crate::localization::localized_format!(
                    "Selected profiles · {}",
                    "Ausgewählte Profile · {}",
                    names.join(", ")
                )
            };
            ui.small(summary);
            ui.small(text(if self.wood {
                "Choose two of the selected battens for this joint."
            } else {
                "Choose two of the selected profiles for this joint."
            }));
        }
        if self.drafts.len() > 1 {
            ui.horizontal_wrapped(|ui| {
                for index in 0..self.drafts.len() {
                    ui.selectable_value(
                        &mut self.active,
                        index,
                        format!("{} {}", text("Joint"), index + 1),
                    );
                }
            });
        }
        let draft = &mut self.drafts[self.active];
        changed |= show_joint_draft(
            ui,
            session,
            &parts,
            draft,
            self.wood,
            self.selected.len() == 2,
        );
        let add_enabled = self.existing.is_none()
            && parts.len() > 2
            && self.drafts.len() < model::MAX_FRAME_MEMBERS
            && self.drafts.iter().all(|draft| draft.pair().is_some());
        if parts.len() > 2 && self.existing.is_none() {
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(add_enabled, egui::Button::new(text("Add joint")))
                    .clicked()
                {
                    self.drafts.push(JointDraft::new([None; 2], !self.wood));
                    self.active = self.drafts.len() - 1;
                    changed = true;
                }
                if self.drafts.len() > 1 && ui.button(text("Remove joint")).clicked() {
                    self.drafts.remove(self.active);
                    self.active = self.active.min(self.drafts.len() - 1);
                    changed = true;
                }
            });
        }
        show_interfaces(ui, session, &self.drafts);
        ui.separator();
        form::preview_status(ui, self.stamp, preview);
        let validation = self.request(document, enabled).and_then(|request| {
            self.validate_interfaces(session)?;
            Ok(request)
        });
        let preview_error = match preview {
            PreviewState::Failed { stamp, message } if stamp == self.stamp => Some(message),
            _ => None,
        };
        if let Err(error) = &validation
            && preview_error != Some(error.as_str())
        {
            ui.colored_label(
                ui.visuals().error_fg_color,
                crate::localization::feedback(error),
            );
        }
        let action = form::actions(ui, validation.is_ok(), changed, self.stamp, preview);
        if let Some(error) = &self.error
            && preview_error != Some(error.as_str())
            && validation.as_ref().err() != Some(error)
        {
            ui.colored_label(
                ui.visuals().error_fg_color,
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
            Some(FormAction::Preview) => match validation {
                Ok(request) => Some(ModelEvent::Preview {
                    stamp: self.stamp,
                    request: ModelRequest::Weldment(Box::new(request)),
                }),
                Err(error) => {
                    self.error = Some(error);
                    None
                }
            },
            Some(FormAction::Apply) if preview.ready(self.stamp) && validation.is_ok() => {
                Some(ModelEvent::Apply)
            }
            _ => None,
        }
    }
}

fn style_label(kind: ConnectionKind) -> &'static str {
    STYLES
        .iter()
        .find(|(candidate, _)| *candidate == kind)
        .expect("all joint types")
        .1
}

fn show_joint_draft(
    ui: &mut egui::Ui,
    session: &Session,
    parts: &[(EntityId, String)],
    draft: &mut JointDraft,
    wood: bool,
    fixed_pair: bool,
) -> bool {
    use crate::localization::text;
    let mut changed = false;
    let roles = match draft.kind {
        ConnectionKind::Butt => ["Terminating member", "Continuing member"],
        ConnectionKind::Cope => ["Branch", "Receiving member"],
        ConnectionKind::Notch => ["Notched member", "Butting member"],
        ConnectionKind::TabSlot => ["Tabbed tube", "Slotted tube"],
        _ => ["First member", "Second member"],
    };
    for (slot, (role, id)) in roles
        .into_iter()
        .zip(["joint-first-member", "joint-second-member"])
        .enumerate()
    {
        if fixed_pair
            && let Some(member) = draft.members[slot]
            && let Some((_, name)) = parts.iter().find(|(part, _)| *part == member)
        {
            ui.label(format!("{} · {name}", text(role)));
        } else {
            ui.label(text(role));
            let other = draft.members[1 - slot];
            let choices: Vec<_> = parts
                .iter()
                .filter(|(id, _)| Some(*id) != other)
                .cloned()
                .collect();
            changed |= combo(
                ui,
                id,
                "Choose a member",
                &choices,
                &mut draft.members[slot],
            );
        }
    }
    if draft.pair().is_some() && ui.button(text("Swap members")).clicked() {
        draft.members.swap(0, 1);
        changed = true;
    }
    ui.label(text("Joint type"));
    let geometry = draft.geometry(session);
    ui.horizontal_wrapped(|ui| {
        for (kind, label) in STYLES {
            if wood && matches!(kind, ConnectionKind::Notch | ConnectionKind::TabSlot) {
                continue;
            }
            let error = match &geometry {
                Ok(Some(geometry)) => geometry.resolve(kind).err(),
                Ok(None) => None,
                Err(error) => Some(error.clone()),
            };
            let response = ui.add_enabled(
                error.is_none(),
                egui::RadioButton::new(kind == draft.kind, text(label)),
            );
            if response.clicked() && draft.kind != kind {
                draft.kind = kind;
                changed = true;
            }
            if let Some(error) = error {
                response.on_disabled_hover_text(crate::localization::feedback(&error));
            }
        }
    });
    changed |= draft.gap.show(
        ui,
        text("Gap"),
        text("Clearance between the cut end and the face it meets; a miter gap is shared"),
    );
    changed
}

fn show_interfaces(ui: &mut egui::Ui, session: &Session, drafts: &[JointDraft]) {
    use crate::localization::text;
    let document = session.document();
    if drafts.iter().all(|draft| draft.pair().is_none()) {
        return;
    }
    ui.strong(text("Joint interfaces"));
    for (index, draft) in drafts.iter().enumerate() {
        let Some(pair) = draft.pair() else { continue };
        let names = pair.map(|id| document.get(id).map_or("Member", |part| part.name.as_str()));
        let resolved = draft.preview(session, draft.kind).ok().flatten();
        let ends = resolved.as_ref().map(|connection| {
            connection
                .treatments
                .each_ref()
                .map(|treatment| match treatment {
                    Some(treatment) if treatment.end == model::MemberEnd::Start => "Start",
                    Some(_) => "End",
                    None => "Through",
                })
        });
        let members = if let Some([first, second]) = ends {
            format!(
                "{} ({}) · {} ({})",
                names[0],
                text(first),
                names[1],
                text(second)
            )
        } else {
            format!("{} · {}", names[0], names[1])
        };
        ui.label(format!(
            "{} · {} · {members}",
            index + 1,
            text(style_label(draft.kind))
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use multicad_core::{
        commands::{Actor, Channel, Session},
        document::{Entity, EntityData},
        materials::{LibraryDefinition, ProfileShape, Stock, StockKind, prepare_library},
        model::{MemberDefinition, MemberPath, MemberRequest},
    };
    use multicad_model::Compiler;

    #[test]
    fn form_miters_two_members_and_reopens_the_connection() {
        let mut s = Session::new(Document::new("Connection form").unwrap()).unwrap();
        let steel = Entity::new(
            "Steel",
            EntityData::Material {
                density_kg_m3: None,
                color_rgba: [120, 124, 130, 255],
                section_hatch: None,
            },
        );
        let shs = LibraryDefinition::Stock(Stock {
            material: steel.id,
            paneling: None,
            specification: StockKind::Profile {
                designation: "SHS 30".into(),
                length_mm: 6000.,
                width_mm: 30.,
                height_mm: 30.,
                wall_mm: Some(2.),
                shape: ProfileShape::Rectangular,
                section: None,
                corner_radius_mm: None,
                web_mm: None,
                standard_size: None,
                saw_kerf_mm: None,
            },
        })
        .entity(EntityId::new(), "SHS 30")
        .unwrap();
        let stock = shs.id;
        let actor = || Actor::local(Channel::Ui);
        s.commit(prepare_library(&s, 0, actor(), &[steel, shs]).unwrap())
            .unwrap();
        let member = |name: &str, a: [f64; 3], b: [f64; 3], extensions: [Option<f64>; 2]| {
            let [extend_start, extend_end] = extensions.map(|extension| extension.map(length));
            MemberRequest::new(
                name,
                MemberDefinition {
                    output: model::BodyOutput {
                        body: EntityId::new(),
                    },
                    stock,
                    path: MemberPath::Points {
                        start: a.map(length),
                        end: b.map(length),
                    },
                    anchor: Default::default(),
                    rotation: None,
                    extend_start,
                    extend_end,
                },
            )
        };
        let requests = [
            member("A", [0., 0., 0.], [500., 0., 0.], [None, Some(20.)]),
            member("B", [500., 0., 0.], [500., 400., 0.], [Some(20.), None]),
        ];
        let p = model::prepare_members(&s, s.revision(), actor(), &requests, None).unwrap();
        s.commit(p.prepared).unwrap();

        let form = ConnectionPanel::new(s.document(), "Corner".into());
        assert_eq!(form.drafts[0].members.map(|m| m.is_some()), [true, true]);
        let command = form.request(s.document(), true).unwrap();
        let prepared = command.prepare(&s, actor()).unwrap();
        assert_eq!(prepared.outputs.len(), 2);
        let list = Compiler::default()
            .compile(prepared.prepared.document(), s.revision() + 1)
            .unwrap()
            .member_cut_list(prepared.prepared.document())
            .unwrap();
        let a = list.iter().find(|r| r.name == "A").unwrap();
        let b = list.iter().find(|r| r.name == "B").unwrap();
        assert_eq!(a.ends[1].kind, Some(ConnectionKind::Miter));
        assert_eq!(b.ends[0].kind, Some(ConnectionKind::Miter));
        assert!((a.length_mm - 515.).abs() < 1e-6);
        assert!((b.length_mm - 415.).abs() < 1e-6);
        s.commit(prepared.prepared).unwrap();

        // Reopening the connection edits it in place.
        let id = model::connections(s.document()).next().unwrap().id;
        let mut edit = ConnectionPanel::new(s.document(), String::new());
        edit.open(s.document(), id).unwrap();
        assert_eq!(edit.name, "Corner");
        assert!(edit.drafts[0].fit_miters_to_stock);
        edit.drafts[0].kind = ConnectionKind::Butt;
        let WeldmentCommand::Connection { existing, .. } =
            edit.request(s.document(), true).unwrap()
        else {
            unreachable!()
        };
        assert_eq!(existing, Some(id));
        // The same member twice is refused before preview.
        edit.drafts[0].members[1] = edit.drafts[0].members[0];
        assert!(edit.request(s.document(), true).is_err());
    }
}
