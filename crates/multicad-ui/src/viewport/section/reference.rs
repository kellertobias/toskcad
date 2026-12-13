use super::*;
use multicad_core::{
    commands::{Actor, Channel, Session},
    document::{EntityData, EntityId},
    references::ReferenceReport,
    sketch::{self, Frame},
};

#[derive(Clone)]
pub(super) struct Reference {
    pub id: Option<EntityId>,
    pub(super) name: String,
    origin: [f64; 3],
    normal: [f64; 3],
    pub(super) editing: bool,
    revision: u64,
    pub frame: Option<Frame>,
    error: Option<String>,
}

impl Reference {
    pub fn new(revision: u64, origin: [f64; 3], axis: usize) -> Self {
        Self {
            id: None,
            name: "Section plane".into(),
            origin,
            normal: std::array::from_fn(|i| f64::from(i == axis)),
            editing: true,
            revision,
            frame: None,
            error: None,
        }
    }

    pub fn resolve(&mut self, session: &Session, report: Option<&ReferenceReport>) {
        let Some(id) = self.id else { return };
        if self.editing {
            if self.revision != session.revision() {
                self.error = Some("The model changed. Reload the plane before saving.".into());
                self.frame = None;
            }
            return;
        }
        let doc = session.document();
        match sketch::inspect_plane(
            doc,
            id,
            session.revision(),
            report.filter(|r| r.revision == session.revision()),
        ) {
            Ok(frame) => {
                self.name.clone_from(&doc.get(id).unwrap().name);
                self.frame = Some(frame);
                self.normal = frame.n;
                self.origin = frame.origin;
                self.error = None;
                self.revision = session.revision();
            }
            Err(e) => {
                self.frame = None;
                self.error = Some(e.to_string());
            }
        }
    }

    pub fn plane(&self, flip: bool) -> Option<SectionPlane> {
        let (origin, normal) = if self.editing && self.error.is_none() {
            (self.origin, self.normal)
        } else {
            let frame = self.frame?;
            (frame.origin, frame.n)
        };
        let direction = SectionPlane::new(normal, 0.)
            .ok()?
            .normal
            .map(|v| if flip { -v } else { v });
        SectionPlane::new(direction, sketch::dot(direction, origin)).ok()
    }

    fn save(&mut self, session: &mut Session) -> Result<(), String> {
        let (id, prepared) = sketch::prepare_reference_plane(
            session,
            self.revision,
            Actor::local(Channel::Ui),
            self.id,
            &self.name,
            self.origin,
            self.normal,
        )
        .map_err(|e| e.to_string())?;
        session.commit(prepared).map_err(|e| e.to_string())?;
        self.id = Some(id);
        self.editing = false;
        self.resolve(session, None);
        Ok(())
    }

    pub fn fields(&mut self, ui: &mut egui::Ui, session: &mut Session, can_edit: bool) {
        if self.editing {
            ui.label("Plane name");
            ui.text_edit_singleline(&mut self.name);
            for (title, values, speed) in [
                ("Origin · mm", &mut self.origin, 1.),
                ("Normal direction", &mut self.normal, 0.01),
            ] {
                ui.label(title);
                ui.horizontal(|ui| {
                    for (axis, value) in ["X", "Y", "Z"].into_iter().zip(values) {
                        let label = ui.label(axis);
                        if ui
                            .add(egui::DragValue::new(value).speed(speed).max_decimals(5))
                            .labelled_by(label.id)
                            .changed()
                        {
                            self.error = None;
                        }
                    }
                });
            }
            ui.horizontal(|ui| {
                for (i, label) in ["YZ", "XZ", "XY"].into_iter().enumerate() {
                    if ui.button(label).clicked() {
                        self.normal = std::array::from_fn(|j| f64::from(j == i));
                        self.error = None;
                    }
                }
            });
            if ui
                .add_enabled(
                    can_edit && self.revision == session.revision(),
                    egui::Button::new("Save plane"),
                )
                .clicked()
                && let Err(error) = self.save(session)
            {
                self.error = Some(error);
            }
            if self.id.is_some() && ui.button("Reload plane").clicked() {
                self.editing = false;
            }
        } else if self.frame.is_some() {
            ui.small(format!(
                "Origin  {:.2}, {:.2}, {:.2} mm",
                self.origin[0], self.origin[1], self.origin[2]
            ));
            let independent = self
                .id
                .and_then(|id| session.document().get(id))
                .is_some_and(|e| matches!(e.data, EntityData::Plane { anchor: None, .. }));
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(can_edit && independent, egui::Button::new("Edit plane"))
                    .clicked()
                {
                    self.editing = true;
                }
                if ui.button("Copy plane").clicked() {
                    self.editing = true;
                    self.id = None;
                    self.name.push_str(" copy");
                }
            });
        }
        if let Some(error) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        } else if self.plane(false).is_none() {
            ui.colored_label(
                ui.visuals().error_fg_color,
                "Enter a nonzero normal and a valid origin.",
            );
        }
        if !can_edit {
            ui.small("Finish the current edit before saving a plane.");
        }
    }
}
impl SectionView {
    pub(crate) fn use_plane(
        &mut self,
        session: &Session,
        id: EntityId,
        report: Option<&ReferenceReport>,
    ) -> Result<(), String> {
        let mut r = Reference::new(session.revision(), [0.; 3], 2);
        r.id = Some(id);
        r.editing = false;
        r.resolve(session, report);
        if let Some(error) = r.error {
            return Err(error);
        }
        self.reference = Some(r);
        self.enabled = true;
        self.flipped = false;
        Ok(())
    }
    pub(crate) fn set_scope(&mut self, scope: Option<BTreeSet<EntityId>>) {
        self.scope = scope;
        self.enabled = true;
    }
    pub(crate) fn reverse(&mut self) {
        self.flipped = !self.flipped;
        self.enabled = true;
    }
    pub(crate) fn disable(&mut self) {
        self.enabled = false;
    }

    pub(crate) fn resolve(&mut self, session: &Session, report: Option<&ReferenceReport>) {
        if let Some(reference) = &mut self.reference {
            reference.resolve(session, report);
        }
    }
    pub(super) fn reference_controls(
        &mut self,
        ui: &mut egui::Ui,
        session: &mut Session,
        can_edit: bool,
    ) {
        let revision = session.revision();
        let mut selected = self.reference.as_ref().and_then(|r| r.id);
        let mut change = false;
        egui::ComboBox::from_id_salt("section-datum")
            .selected_text(
                self.reference
                    .as_ref()
                    .map_or("Quick section", |r| r.name.as_str()),
            )
            .show_ui(ui, |ui| {
                change |= ui
                    .selectable_value(&mut selected, None, "Quick section")
                    .clicked();
                for e in session
                    .document()
                    .entities()
                    .filter(|e| matches!(e.data, EntityData::Plane { .. }))
                {
                    ui.push_id(e.id, |ui| {
                        change |= ui
                            .selectable_value(&mut selected, Some(e.id), &e.name)
                            .clicked();
                    });
                }
            });
        if change {
            self.reference = selected.map(|id| {
                let mut reference = Reference::new(revision, [0.; 3], 2);
                reference.id = Some(id);
                reference.editing = false;
                reference
            });
            self.enabled = true;
        }
        if ui.button("New reference plane").clicked() {
            self.reference = Some(Reference::new(
                revision,
                std::array::from_fn(|i| if i == self.axis { self.offset_mm } else { 0. }),
                self.axis,
            ));
            self.enabled = true;
        }
        if let Some(reference) = &mut self.reference {
            reference.fields(ui, session, can_edit);
            if ui.button("Use quick section").clicked() {
                self.reference = None;
            }
        }
    }
}

#[test]
fn oblique_reference_follows_edits_and_reversal_without_changing_the_document() {
    use multicad_core::document::Document;
    let mut session = Session::new(Document::new("Section").unwrap()).unwrap();
    let mut source = Reference::new(0, [5., 0., 5.], 2);
    source.normal = [1., 0., 1.];
    source.save(&mut session).unwrap();
    let mut view = SectionView {
        enabled: true,
        reference: Some(source),
        ..Default::default()
    };
    assert!(view.plane().unwrap().contains([11., 0., 0.]));
    assert!(!view.plane().unwrap().contains([0., 0., 9.]));
    view.flipped = true;
    assert!(!view.plane().unwrap().contains([11., 0., 0.]));
    assert!(view.plane().unwrap().contains([0., 0., 9.]));
    assert_eq!(session.revision(), 1);
    let r = view.reference.as_mut().unwrap();
    r.origin = [10., 0., 5.];
    r.save(&mut session).unwrap();
    assert!(view.plane().unwrap().contains([11., 0., 0.]));
    session
        .undo(session.revision(), Actor::local(Channel::Ui))
        .unwrap();
    view.resolve(&session, None);
    assert!(!view.plane().unwrap().contains([11., 0., 0.]));
    session
        .undo(session.revision(), Actor::local(Channel::Ui))
        .unwrap();
    view.resolve(&session, None);
    assert!(view.plane().is_none());
}
