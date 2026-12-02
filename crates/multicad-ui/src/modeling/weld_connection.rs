//! Weldment connection inspector: connect two members with a paired miter,
//! a square butt joint or a cope, or edit an existing connection. The cuts
//! are derived natively from both members.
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
    (ConnectionKind::Miter, "Miter"),
    (ConnectionKind::Butt, "Butt"),
    (ConnectionKind::Cope, "Cope"),
    (ConnectionKind::Overlap, "Overlap"),
    (ConnectionKind::Notch, "Notch"),
    (ConnectionKind::TabSlot, "Tab and slot"),
];

struct BattenGeometry {
    a: ResolvedMember,
    b: ResolvedMember,
    gap_mm: f64,
}
impl BattenGeometry {
    fn validate(&self, kind: ConnectionKind) -> Result<(), String> {
        model::resolve_connection(kind, &self.a, &self.b, self.gap_mm)
            .map(|_| ())
            .map_err(|error| error.to_string())
    }
}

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

fn resolved_batten(session: &Session, part: EntityId) -> Result<Option<ResolvedMember>, String> {
    let document = session.document();
    let parameters = session.parameters();
    let feature = model::member_feature(document, part).ok_or("The selected batten is missing")?;
    let member = model::read_member(document, feature).map_err(|error| error.to_string())?;
    let path = match &member.path {
        MemberPath::Points { .. } => model::point_path(&member.path, parameters),
        MemberPath::FrameMember { frame, member } => {
            model::frame_member_path(document, parameters, *frame, *member).map(Some)
        }
        // The native preview solves legacy sketch-driven paths.
        MemberPath::SketchLine { .. } => Ok(None),
    }
    .map_err(|error| error.to_string())?;
    path.map(|path| model::resolve_member(document, parameters, &member, path))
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

pub(super) struct ConnectionPanel {
    stamp: FormStamp,
    existing: Option<EntityId>,
    battens: Option<Vec<EntityId>>,
    name: String,
    kind: ConnectionKind,
    members: [Option<EntityId>; 2],
    gap: DimensionField,
    error: Option<String>,
}
impl ConnectionPanel {
    pub fn new(document: &Document, name: String) -> Self {
        let parts = member_parts(document);
        Self::with_members(
            name,
            [parts.first().map(|p| p.0), parts.get(1).map(|p| p.0)],
            None,
        )
    }
    pub fn battens(name: String, battens: Vec<EntityId>) -> Self {
        let members = match battens.as_slice() {
            [a, b] => [Some(*a), Some(*b)],
            _ => [None; 2],
        };
        Self::with_members(name, members, Some(battens))
    }
    fn with_members(
        name: String,
        members: [Option<EntityId>; 2],
        battens: Option<Vec<EntityId>>,
    ) -> Self {
        Self {
            stamp: FormStamp::new(),
            existing: None,
            battens,
            name,
            kind: ConnectionKind::Miter,
            members,
            gap: DimensionField::from_dimension(&length(0.), "mm").expect("literal field"),
            error: None,
        }
    }
    /// Load an existing connection into the form.
    fn open(&mut self, document: &Document, id: EntityId) -> Result<(), String> {
        let c = model::read_connection(document, id).map_err(|e| e.to_string())?;
        self.existing = Some(id);
        self.name = document.get(id).map(|e| e.name.clone()).unwrap_or_default();
        self.kind = c.kind;
        self.members = c.members.map(Some);
        self.gap = DimensionField::from_dimension(c.gap.as_ref().unwrap_or(&length(0.)), "mm")?;
        Ok(())
    }
    pub fn stamp(&self) -> FormStamp {
        self.stamp
    }
    pub fn label(&self) -> &'static str {
        self.battens
            .as_ref()
            .map_or("Miter / butt / cope", |_| "Batten joint")
    }
    pub fn batten_pair(&self) -> Option<[EntityId; 2]> {
        let [Some(a), Some(b)] = self.members else {
            return None;
        };
        self.battens.as_ref().filter(|_| a != b).map(|_| [a, b])
    }
    pub fn batten_preview_caption(&self, document: &Document) -> Option<String> {
        let [a, b] = self.batten_pair()?;
        let kind = match self.kind {
            ConnectionKind::Miter => "Mitre",
            ConnectionKind::Butt => "Butt",
            ConnectionKind::Cope => "Cope",
            ConnectionKind::Overlap => "Overlap",
            _ => return None,
        };
        let kind = crate::localization::text(kind);
        Some(crate::localization::localized_format!(
            "{kind} joint preview · {} and {} · pending Apply",
            "{kind}: Verbindungsvorschau · {} und {} · noch zu übernehmen",
            document.get(a)?.name,
            document.get(b)?.name,
        ))
    }
    fn batten_geometry(
        &self,
        session: &Session,
        members: [EntityId; 2],
    ) -> Result<Option<BattenGeometry>, String> {
        let [a, b] = members;
        let gap_mm = ConnectionDefinition {
            kind: self.kind,
            members,
            gap: Some(self.gap.resolve(session.document())?),
        }
        .gap_mm(session.parameters())
        .map_err(|error| error.to_string())?;
        Ok(resolved_batten(session, a)?
            .zip(resolved_batten(session, b)?)
            .map(|(a, b)| BattenGeometry { a, b, gap_mm }))
    }
    pub fn validate_batten_pair(&self, session: &Session) -> Result<(), String> {
        if let Some(pair) = self.batten_pair()
            && let Some(geometry) = self.batten_geometry(session, pair)?
        {
            geometry.validate(self.kind)?;
        }
        Ok(())
    }
    pub fn request(&self, document: &Document, enabled: bool) -> Result<WeldmentCommand, String> {
        if !enabled {
            return Err("The native modeling preview provider is unavailable".into());
        }
        if self.name.trim().is_empty() || self.name.len() > 1000 {
            return Err("Enter a name with 1–1000 bytes".into());
        }
        let [Some(a), Some(b)] = self.members else {
            return Err(if self.battens.is_some() {
                "Choose two of the selected battens for this joint.".into()
            } else {
                "Choose both members".into()
            });
        };
        if a == b {
            return Err("Choose two different members".into());
        }
        let gap = self.gap.resolve(document)?;
        let zero = matches!(gap, Dimension::Literal { value, .. } if value == 0.);
        Ok(WeldmentCommand::Connection {
            existing: self.existing,
            name: self.name.clone(),
            connection: ConnectionDefinition {
                kind: self.kind,
                members: [a, b],
                gap: (!zero).then_some(gap),
            },
        })
    }
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        session: &Session,
        enabled: bool,
        preview: PreviewState<'_>,
    ) -> Option<ModelEvent> {
        controls::inspector_layout(ui);
        let document = session.document();
        let mut changed = false;
        crate::controls::inspector_tool_label(ui, self.label());
        let is_batten = self.battens.is_some();
        if !is_batten {
            ui.small(crate::localization::text("Cuts both member ends from their actual geometry. The members stay separate Parts, and the cuts follow later path edits."));
        }
        let existing = if is_batten {
            Vec::new()
        } else {
            connection_list(document)
        };
        if !existing.is_empty() {
            let mut pick = self.existing;
            if combo(
                ui,
                "weld-connection-existing",
                "New connection",
                &existing,
                &mut pick,
            ) && let Some(id) = pick
            {
                if let Err(e) = self.open(document, id) {
                    self.error = Some(e);
                }
                changed = true;
            }
        }
        ui.label(crate::localization::text("Name"));
        changed |= ui
            .add_enabled(
                self.existing.is_none(),
                crate::controls::inspector_text_edit(&mut self.name)
                    .desired_width(ui.available_width()),
            )
            .changed();
        if !is_batten {
            ui.horizontal(|ui| {
                for (kind, label) in STYLES {
                    changed |= ui
                        .radio_value(&mut self.kind, kind, crate::localization::text(label))
                        .changed();
                }
            });
        }
        let (first, second) = match self.kind {
            ConnectionKind::Miter => ("First member", "Second member"),
            ConnectionKind::Butt => ("Terminating member", "Continuing member"),
            ConnectionKind::Cope => ("Branch", "Receiving member"),
            ConnectionKind::Overlap => ("First member", "Second member"),
            ConnectionKind::Notch => ("Notched member", "Butting member"),
            ConnectionKind::TabSlot => ("Tabbed tube", "Slotted tube"),
        };
        let description = match self.kind {
            ConnectionKind::Miter => {
                "Both members end at the joint and are cut on the bisecting plane. Their sections must mirror each other."
            }
            ConnectionKind::Butt => {
                "The terminating member ends square against a flat face of the continuing member, which is cut square to cover a corner."
            }
            ConnectionKind::Cope => {
                "The branch is fitted to the actual outside of the receiving member, plus the gap."
            }
            ConnectionKind::Overlap => {
                "Both members end square and run past each other to the far side of the other, side by side. They must not intersect."
            }
            ConnectionKind::Notch => {
                "The angle or channel runs on with its outside leg; its other leg is removed over the butting member's width. The butting member ends on the inside of that leg."
            }
            ConnectionKind::TabSlot => {
                "The tabbed tube ends on a face of the slotted tube; two tabs of its walls run through slots in that wall. The gap is the slot clearance."
            }
        };
        if let Some(battens) = &self.battens {
            let (first, second) = match self.kind {
                ConnectionKind::Butt => ("Terminating batten", "Continuing batten"),
                ConnectionKind::Cope => ("Branch batten", "Receiving batten"),
                _ => ("First batten", "Second batten"),
            };
            let (first, second) = (
                crate::localization::text(first),
                crate::localization::text(second),
            );
            let parts: Vec<_> = battens
                .iter()
                .filter_map(|&id| document.get(id).map(|part| (id, part.name.clone())))
                .collect();
            if parts.len() == 2 {
                for ((_, name), role) in self
                    .members
                    .iter()
                    .filter_map(|id| parts.iter().find(|(part, _)| Some(*part) == *id))
                    .zip([first, second])
                {
                    ui.label(format!("{role} · {name}"));
                }
            } else {
                let names: Vec<_> = parts.iter().map(|(_, name)| name.as_str()).collect();
                ui.small(crate::localization::localized_format!(
                    "Selected battens · {}",
                    "Ausgewählte Kanthölzer · {}",
                    names.join(", ")
                ));
                ui.small(crate::localization::text(
                    "Choose two of the selected battens for this joint.",
                ));
                for (slot, (role, id)) in [(first, "batten-a"), (second, "batten-b")]
                    .into_iter()
                    .enumerate()
                {
                    let mut choices = parts.clone();
                    choices.retain(|(id, _)| Some(*id) != self.members[1 - slot]);
                    ui.label(role);
                    changed |= combo(ui, id, "Choose a batten", &choices, &mut self.members[slot]);
                }
            }
            if self.batten_pair().is_some()
                && ui
                    .button(crate::localization::text("Swap battens"))
                    .clicked()
            {
                self.members.swap(0, 1);
                changed = true;
            }
        } else {
            ui.small(description);
            let parts = member_parts(document);
            if parts.len() < 2 {
                ui.colored_label(
                    egui::Color32::LIGHT_RED,
                    "Create at least two members with Tube / profile first.",
                );
            }
            for (slot, (role, id)) in [(first, "weld-connection-a"), (second, "weld-connection-b")]
                .into_iter()
                .enumerate()
            {
                ui.label(role);
                changed |= combo(ui, id, "Choose a member", &parts, &mut self.members[slot]);
            }
        }
        changed |= self.gap.show(
            ui,
            crate::localization::text("Gap"),
            crate::localization::text(
                "Clearance between the cut end and the face it meets; a miter gap is shared",
            ),
        );
        let mut style_error = None;
        if is_batten {
            let geometry = self
                .batten_pair()
                .map(|members| self.batten_geometry(session, members));
            ui.label(crate::localization::text("Joint type"));
            ui.horizontal_wrapped(|ui| {
                for (kind, label) in STYLES.into_iter().filter(|(kind, _)| {
                    !matches!(kind, ConnectionKind::Notch | ConnectionKind::TabSlot)
                }) {
                    let label = if kind == ConnectionKind::Miter {
                        "Mitre"
                    } else {
                        label
                    };
                    let error = geometry.as_ref().and_then(|geometry| match geometry {
                        Ok(Some(geometry)) => geometry.validate(kind).err(),
                        Ok(None) => None,
                        Err(error) => Some(error.clone()),
                    });
                    let response = ui.add_enabled(
                        geometry.is_some() && error.is_none(),
                        egui::RadioButton::new(kind == self.kind, crate::localization::text(label)),
                    );
                    if response.clicked() && kind != self.kind {
                        self.kind = kind;
                        changed = true;
                    }
                    if let Some(error) = &error {
                        response.on_disabled_hover_text(crate::localization::feedback(error));
                    }
                    if self.kind == kind {
                        style_error = error;
                    }
                }
            });
            if geometry.is_some() {
                ui.small(crate::localization::text(description));
            }
        }
        ui.separator();
        form::preview_status(ui, self.stamp, preview);
        let validation = self
            .request(document, enabled)
            .and_then(|request| style_error.map_or(Ok(request), Err));
        if let Err(error) = &validation {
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
        let member = |name: &str, a: [f64; 3], b: [f64; 3]| {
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
                    extend_start: None,
                    extend_end: None,
                },
            )
        };
        let requests = [
            member("A", [0., 0., 0.], [500., 0., 0.]),
            member("B", [500., 0., 0.], [500., 400., 0.]),
        ];
        let p = model::prepare_members(&s, s.revision(), actor(), &requests, None).unwrap();
        s.commit(p.prepared).unwrap();

        let form = ConnectionPanel::new(s.document(), "Corner".into());
        assert_eq!(form.members.map(|m| m.is_some()), [true, true]);
        let command = form.request(s.document(), true).unwrap();
        let prepared = command.prepare(&s, actor()).unwrap();
        assert_eq!(prepared.outputs.len(), 2);
        let list = Compiler::default()
            .compile(prepared.prepared.document(), s.revision() + 1)
            .unwrap()
            .member_cut_list(prepared.prepared.document())
            .unwrap();
        let a = list.iter().find(|r| r.name == "A").unwrap();
        assert_eq!(a.ends[1].kind, Some(ConnectionKind::Miter));
        assert!((a.length_mm - 515.).abs() < 1e-6);
        s.commit(prepared.prepared).unwrap();

        // Reopening the connection edits it in place.
        let id = model::connections(s.document()).next().unwrap().id;
        let mut edit = ConnectionPanel::new(s.document(), String::new());
        edit.open(s.document(), id).unwrap();
        assert_eq!(edit.name, "Corner");
        edit.kind = ConnectionKind::Butt;
        let WeldmentCommand::Connection { existing, .. } =
            edit.request(s.document(), true).unwrap()
        else {
            unreachable!()
        };
        assert_eq!(existing, Some(id));
        // The same member twice is refused before preview.
        edit.members[1] = edit.members[0];
        assert!(edit.request(s.document(), true).is_err());
    }
}
