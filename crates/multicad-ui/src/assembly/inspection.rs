use super::{
    AssemblySelection,
    clearance_view::{self, ClearanceMarker},
    widgets::{self, Fields},
};
use crate::{
    controls, egui,
    icons::{self, Icon},
    viewport::{Scene, SceneBackend, SceneReply, SceneStamp, VisibilityFilter},
};
use multicad_core::{
    assembly_inspection::*,
    commands::{Prepared, Session},
    constraint_sketch::Dimension,
    document::{Document, Entity, EntityId},
    model::{self, JointCoordinate, OccurrencePath},
    parameters::Unit,
    project_file::ProjectResources,
};
use std::sync::Arc;
pub trait AssemblyInspectionBackend {
    fn request(
        &mut self,
        document: &Document,
        query: &AssemblyInspectionQuery,
    ) -> Result<u64, String>;
    fn poll(&mut self) -> Option<AssemblyInspectionReply>;
    fn cancel(&mut self);
}
pub type AssemblyInspectionBackendFactory =
    Arc<dyn Fn() -> Box<dyn AssemblyInspectionBackend> + Send + Sync>;
struct SampleView {
    value: f64,
    stamp: SceneStamp,
    source: InspectionStamp,
    prepared: Prepared,
    scene: Option<Arc<Scene>>,
    pending: bool,
}
pub(super) struct InspectionPanel {
    range: bool,
    saved_study: bool,
    edit_name: Option<String>,
    catalog: Vec<(OccurrencePath, String)>,
    a: Option<OccurrencePath>,
    b: Option<OccurrencePath>,
    pairs: Vec<OccurrencePair>,
    joint: Option<EntityId>,
    coordinate: JointCoordinate,
    start: Dimension,
    end: Dimension,
    step: Dimension,
    tolerance: f64,
    required: Dimension,
    fields: Fields,
    backend: Option<Box<dyn AssemblyInspectionBackend>>,
    expected: Option<(u64, AssemblyInspectionQuery)>,
    report: Option<AssemblyInspectionReport>,
    /// Current-pose result shown in the viewport (index into the report).
    selected: Option<usize>,
    position: Option<f64>,
    sample_view: Option<SampleView>,
    reset_sample_backend: bool,
    reveal: bool,
    fit_requested: bool,
    pub error: Option<String>,
    pub pending: bool,
}
impl InspectionPanel {
    pub(super) fn editing_study(&self) -> bool {
        self.edit_name.is_some()
    }

    pub(super) fn begin_edit(&mut self, name: &str) {
        self.invalidate();
        self.saved_study = false;
        self.edit_name = Some(name.into());
    }

    pub(super) fn replacement(&self, session: &Session, id: EntityId) -> Result<Entity, String> {
        let name = self
            .edit_name
            .as_deref()
            .ok_or("Select a motion study")?
            .trim();
        let original = session.document().get(id).ok_or("Select a motion study")?;
        let AssemblyInspectionQuery::Range(query) = self.query(session)? else {
            return Err("Select a motion study".into());
        };
        // Check the actual joint's limits in either travel direction without
        // ever committing a pose as part of editing the study.
        query.prepare_position(session.document(), query.start)?;
        query.prepare_position(session.document(), query.end)?;
        let mut entity = SavedMotionStudy {
            pairs: query.pairs,
            joint: query.joint,
            coordinate: query.coordinate,
            start: self.start.clone(),
            end: self.end.clone(),
            step: self.step.clone(),
            contact_tolerance_mm: query.contact_tolerance_mm,
            required_clearance_mm: self.required_mm(session)?,
        }
        .entity(id, name)?;
        entity.description.clone_from(&original.description);
        Ok(entity)
    }

    pub(super) fn seed_study(&mut self, study: SavedMotionStudy) {
        self.saved_study = true;
        self.a = study.pairs.first().map(|pair| pair.a.clone());
        self.b = study.pairs.first().map(|pair| pair.b.clone());
        self.pairs = study.pairs;
        self.joint = Some(study.joint);
        self.coordinate = study.coordinate;
        self.start = study.start;
        self.end = study.end;
        self.step = study.step;
        self.tolerance = study.contact_tolerance_mm;
        self.required = widgets::literal(study.required_clearance_mm, "mm");
    }

    pub fn new(
        range: bool,
        document: &Document,
        scene: Option<&Arc<Scene>>,
        selection: &AssemblySelection,
        factory: Option<&AssemblyInspectionBackendFactory>,
    ) -> Self {
        let catalog = scene
            .and_then(|s| s.assembly_evaluation())
            .map(|info| {
                info.leaves
                    .iter()
                    .map(|leaf| (leaf.path.clone(), path_name(document, &leaf.path)))
                    .collect()
            })
            .unwrap_or_default();
        let pairs = selection
            .occurrences
            .windows(2)
            .take(1)
            .map(|p| OccurrencePair {
                a: p[0].clone(),
                b: p[1].clone(),
            })
            .collect();
        Self {
            range,
            saved_study: false,
            edit_name: None,
            catalog,
            a: selection.occurrences.first().cloned(),
            b: selection.occurrences.get(1).cloned(),
            pairs,
            joint: selection.joint,
            coordinate: JointCoordinate::Z,
            start: widgets::literal(0., "mm"),
            end: widgets::literal(100., "mm"),
            step: widgets::literal(10., "mm"),
            tolerance: 1e-7,
            required: widgets::literal(0., "mm"),
            fields: Fields::default(),
            backend: factory.map(|f| f()),
            expected: None,
            report: None,
            selected: None,
            position: None,
            sample_view: None,
            reset_sample_backend: false,
            reveal: false,
            fit_requested: false,
            error: None,
            pending: false,
        }
    }
    /// Viewport evidence for the selected current-pose result. `None` when no
    /// result is selected; an error when the viewed model is not the evaluated
    /// one, so stale markers are never drawn.
    pub fn marker(
        &self,
        session: &Session,
        scene: &Scene,
    ) -> Option<Result<ClearanceMarker, String>> {
        self.marker_for(session, session.document(), scene)
    }

    pub fn marker_for(
        &self,
        session: &Session,
        document: &Document,
        scene: &Scene,
    ) -> Option<Result<ClearanceMarker, String>> {
        let report = match self.report.as_ref()? {
            AssemblyInspectionReport::Current(report) => {
                if let Err(error) = report.stamp.check(document, session.revision()) {
                    return Some(Err(error));
                }
                report
            }
            AssemblyInspectionReport::Range(report) => {
                if !self.sample_view.as_ref().is_some_and(|view| {
                    Some(view.value) == self.position
                        && view.scene.is_some()
                        && view.stamp == scene.stamp()
                }) {
                    return Some(Err(
                        "Wait for the selected sampled pose's native display".into()
                    ));
                }
                if let Err(error) = report.stamp.check(session.document(), session.revision()) {
                    return Some(Err(error));
                }
                let sample = report
                    .samples
                    .iter()
                    .find(|s| Some(s.value) == self.position)?;
                let pair = sample.result.as_ref().ok()?;
                if !clearance_view::scene_matches(&pair.stamp, scene) {
                    return Some(Err(
                        "Native display does not match the selected sampled pose".into(),
                    ));
                }
                pair
            }
        };
        let required = match self.required_mm(session) {
            Ok(value) => value,
            Err(error) => return Some(Err(error)),
        };
        Some(
            ClearanceMarker::build(report, self.selected?, scene).map(|mut marker| {
                marker.required_minimum_mm = Some(required);
                marker
            }),
        )
    }
    fn required_mm(&self, session: &Session) -> Result<f64, String> {
        let value = self
            .required
            .value_in(Unit::Millimeter, Some(session.parameters()))?;
        if !value.is_finite() || value < 0. {
            return Err("Required minimum clearance must be finite and nonnegative".into());
        }
        Ok(value)
    }
    fn range_query(&self) -> Option<&MotionRangeQuery> {
        match (&self.report, &self.expected) {
            (Some(AssemblyInspectionReport::Range(report)), _) => Some(&report.query),
            (_, Some((_, AssemblyInspectionQuery::Range(query)))) => Some(query),
            _ => None,
        }
    }

    pub fn sample_pending(&self) -> bool {
        self.position.is_some_and(|value| {
            self.sample_view
                .as_ref()
                .is_none_or(|view| view.pending || view.value != value)
        })
    }

    pub fn display_scene(&self, session: &Session) -> Option<Arc<Scene>> {
        self.range_query()?
            .expected
            .check(session.document(), session.revision())
            .ok()?;
        let view = self.sample_view.as_ref()?;
        // A saved study keeps its last evaluated frame while scrubbing. A
        // witness, unlike a frame, must always match the exact target pose.
        if self.position.is_none() || (!self.saved_study && Some(view.value) != self.position) {
            return None;
        }
        view.scene.clone()
    }
    pub fn sync_sample(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        backend: &mut dyn SceneBackend,
        generation: &mut u64,
    ) -> Result<(), String> {
        let result = self.request_sample_scene(session, resources, backend, generation);
        if result.is_err() {
            // A failed submission is retried only after an explicit selection.
            self.position = None;
            self.selected = None;
            self.sample_view = None;
        }
        result
    }
    fn request_sample_scene(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        backend: &mut dyn SceneBackend,
        generation: &mut u64,
    ) -> Result<(), String> {
        if std::mem::take(&mut self.reset_sample_backend) {
            backend.cancel();
        }
        let Some(value) = self.position else {
            if self.sample_view.take().is_some() {
                backend.cancel();
            }
            return Ok(());
        };
        // Coalesce drag updates instead of starving a native rebuild by
        // cancelling it every frame. Only the latest target runs next.
        if self
            .sample_view
            .as_ref()
            .is_some_and(|view| view.value == value || self.saved_study && view.pending)
        {
            return Ok(());
        }
        backend.cancel();
        let query = self.range_query().ok_or("No motion range is available")?;
        query
            .expected
            .check(session.document(), session.revision())?;
        let candidate = query.prepare_position(session.document(), value)?;
        let candidate_stamp =
            InspectionStamp::capture(candidate.prepared.document(), session.revision())?;
        if let Some(AssemblyInspectionReport::Range(report)) = &self.report
            && let Some(sample) = report.samples.iter().find(|sample| sample.value == value)
            && let Ok(pair_report) = &sample.result
            && (Some(candidate_stamp) != sample.candidate_stamp
                || candidate_stamp != pair_report.stamp)
        {
            return Err(
                "Sample display source differs from the inspected pose; Preview again".into(),
            );
        }
        *generation = generation
            .checked_add(1)
            .ok_or("Sample preview generation limit reached")?;
        let stamp = SceneStamp {
            document: candidate_stamp.document,
            revision: candidate_stamp.revision,
            generation: *generation,
        };
        backend.request_evaluation(
            candidate.prepared.document(),
            resources,
            stamp,
            &Default::default(),
        )?;
        let previous = self.sample_view.take().and_then(|view| view.scene);
        self.sample_view = Some(SampleView {
            value,
            stamp,
            source: candidate_stamp,
            prepared: candidate.prepared,
            scene: if self.saved_study { previous } else { None },
            pending: true,
        });
        self.error = None;
        Ok(())
    }
    pub fn accept_scene(&mut self, session: &Session, reply: SceneReply) {
        let Some(view) = &self.sample_view else {
            return;
        };
        if !view.pending
            || view.stamp != reply.stamp
            || (!self.saved_study && Some(view.value) != self.position)
        {
            return;
        }
        let result = (|| {
            self.range_query()
                .ok_or("Motion range was cleared")?
                .expected
                .check(session.document(), session.revision())?;
            let scene = reply.result?;
            if scene.stamp() != view.stamp || !clearance_view::scene_matches(&view.source, &scene) {
                return Err("Native display does not match the selected sampled pose".into());
            }
            super::proof::validate(view.prepared.document(), session.revision(), &scene)?;
            VisibilityFilter::default().apply(&scene, view.prepared.document(), session.revision())
        })();
        match result {
            Ok(scene) => {
                let view = self.sample_view.as_mut().expect("matching sample");
                view.pending = false;
                view.scene = Some(scene);
            }
            Err(_) if Some(view.value) != self.position => {
                self.sample_view = None;
            }
            Err(error) => {
                self.sample_view = None;
                self.position = None;
                self.selected = None;
                self.error = Some(error);
            }
        }
    }
    pub fn take_fit(&mut self) -> bool {
        std::mem::take(&mut self.fit_requested)
    }
    pub fn reveal(&self) -> bool {
        self.reveal
    }
    pub fn invalidate(&mut self) {
        if let Some(b) = &mut self.backend {
            b.cancel();
        }
        self.expected = None;
        self.report = None;
        self.selected = None;
        self.position = None;
        self.sample_view = None;
        self.reset_sample_backend = true;
        self.fit_requested = false;
        self.pending = false;
        self.error = None;
    }
    pub fn request(&mut self, session: &Session) -> Result<(), String> {
        self.request_for(session, session.document())
    }

    pub fn request_for(&mut self, session: &Session, document: &Document) -> Result<(), String> {
        self.invalidate();
        let query = self.query_for(session, document)?;
        let request = self
            .backend
            .as_mut()
            .ok_or("The native assembly inspection provider is unavailable")?
            .request(document, &query)?;
        if self.saved_study
            && let AssemblyInspectionQuery::Range(range) = &query
        {
            self.position = Some(range.start);
        }
        self.expected = Some((request, query));
        self.pending = true;
        self.error = None;
        Ok(())
    }
    fn query(&self, session: &Session) -> Result<AssemblyInspectionQuery, String> {
        self.query_for(session, session.document())
    }

    fn query_for(
        &self,
        session: &Session,
        document: &Document,
    ) -> Result<AssemblyInspectionQuery, String> {
        self.required_mm(session)?;
        if let Some(error) = self.fields.validation_error(session.document(), false) {
            return Err(error);
        }
        let stamp = InspectionStamp::capture(document, session.revision())?;
        let query = if self.range {
            let joint = self.joint.ok_or("Choose a driven relationship")?;
            let (source, _) =
                model::read_joint(session.document(), joint).map_err(|e| e.to_string())?;
            if !source.parameters.kind.allows(self.coordinate) {
                return Err("This relationship locks the selected coordinate".into());
            }
            let unit = if self.coordinate == JointCoordinate::Rotation {
                Unit::Radian
            } else {
                Unit::Millimeter
            };
            AssemblyInspectionQuery::Range(MotionRangeQuery {
                expected: stamp,
                pairs: self.pairs.clone(),
                contact_tolerance_mm: self.tolerance,
                joint,
                coordinate: self.coordinate,
                start: self.start.value_in(unit, Some(session.parameters()))?,
                end: self.end.value_in(unit, Some(session.parameters()))?,
                step: self.step.value_in(unit, Some(session.parameters()))?,
            })
        } else {
            AssemblyInspectionQuery::Current(PairQuery {
                expected: stamp,
                pairs: self.pairs.clone(),
                contact_tolerance_mm: self.tolerance,
            })
        };
        query.validate()?;
        for pair in match &query {
            AssemblyInspectionQuery::Current(q) => &q.pairs,
            AssemblyInspectionQuery::Range(q) => &q.pairs,
        } {
            if [&pair.a, &pair.b]
                .into_iter()
                .any(|p| !self.catalog.iter().any(|(known, _)| known == p))
            {
                return Err(
                    "A selected physical occurrence is unavailable in the current native model"
                        .into(),
                );
            }
        }
        Ok(query)
    }
    pub fn poll(&mut self, session: &Session) {
        self.poll_for(session, session.document());
    }

    pub fn poll_for(&mut self, session: &Session, document: &Document) {
        for _ in 0..16 {
            let Some(reply) = self.backend.as_mut().and_then(|b| b.poll()) else {
                break;
            };
            let Some((request, query)) = &self.expected else {
                continue;
            };
            if *request != reply.request {
                continue;
            }
            let result = (|| {
                query.stamp().check(document, session.revision())?;
                if reply.stamp != query.stamp()
                    || reply.query != *query
                    || self.query_for(session, document)? != *query
                {
                    return Err(
                        "Native inspection reply belongs to different source or inputs".into(),
                    );
                }
                let report = reply.result?;
                report.validate_against(query)?;
                Ok(report)
            })();
            self.pending = false;
            self.expected = None;
            match result {
                Ok(report) => {
                    // Show the first known current-pose result immediately.
                    self.selected = match &report {
                        AssemblyInspectionReport::Current(r) => {
                            r.pairs.iter().position(|p| p.result.is_ok())
                        }
                        AssemblyInspectionReport::Range(r) => first_pair(r, self.position),
                    };
                    self.report = Some(report);
                    self.error = None;
                }
                Err(error) => {
                    self.report = None;
                    self.position = None;
                    self.sample_view = None;
                    self.error = Some(error);
                }
            }
        }
    }
    pub fn has_pairs(&self) -> bool {
        !self.pairs.is_empty()
    }
    fn show_inputs(&mut self, ui: &mut egui::Ui, session: &Session) {
        self.fields.start();
        let mut changed = false;
        if self.catalog.is_empty() {
            ui.label(crate::localization::text("Wait for a current native model with physical Part occurrences, then reopen this tool."));
        }
        changed |= path_choice(
            ui,
            "inspection-a",
            "First occurrence",
            &mut self.a,
            &self.catalog,
        );
        changed |= path_choice(
            ui,
            "inspection-b",
            "Second occurrence",
            &mut self.b,
            &self.catalog,
        );
        if ui
            .add_enabled(
                self.a.is_some() && self.b.is_some(),
                egui::Button::new(crate::localization::text("Add pair")),
            )
            .clicked()
            && let (Some(a), Some(b)) = (&self.a, &self.b)
        {
            let pair = OccurrencePair {
                a: a.clone(),
                b: b.clone(),
            };
            if let Err(error) = pair.validate() {
                self.error = Some(error);
            } else if self
                .pairs
                .iter()
                .any(|p| (p.a == pair.a && p.b == pair.b) || (p.a == pair.b && p.b == pair.a))
            {
                self.error = Some("This pair is already listed".into());
            } else if self.pairs.len() >= MAX_INSPECTION_PAIRS {
                self.error = Some("At most 256 explicit pairs are supported".into());
            } else {
                self.pairs.push(pair);
                changed = true;
            }
        }
        let mut remove = None;
        for (index, pair) in self.pairs.iter().enumerate() {
            ui.horizontal_wrapped(|ui| {
                ui.label(format!(
                    "{} / {}",
                    path_name(session.document(), &pair.a),
                    path_name(session.document(), &pair.b)
                ));
                if icons::mini_button(ui, Icon::Trash, "Remove pair").clicked() {
                    remove = Some(index);
                }
            });
        }
        if let Some(index) = remove {
            self.pairs.remove(index);
            changed = true;
        }
        self.fields.dimension(
            ui,
            session.document(),
            "required-clearance",
            "Required minimum clearance",
            &mut self.required,
            "mm",
        );
        ui.small(crate::localization::text(
            "Inspection requirement only · does not move parts or add a relationship",
        ));
        controls::inspector_collapsing(ui, "inspection-tolerance", "Contact tolerance", |ui| {
            changed |= ui
                .add(
                    egui::DragValue::new(&mut self.tolerance)
                        .speed(1e-7)
                        .range(1e-7..=1e-3)
                        .suffix(" mm"),
                )
                .on_hover_text(crate::localization::text(
                    "Contact classification tolerance only. Boolean overlap uses zero added fuzz.",
                ))
                .changed();
        });
        if self.range {
            let joints = session
                .document()
                .entities()
                .filter_map(|e| {
                    model::read_joint(session.document(), e.id)
                        .ok()
                        .filter(|(s, _)| s.parameters.kind != model::JointKind::Fixed)
                        .map(|_| (e.id, e.name.clone()))
                })
                .collect::<Vec<_>>();
            if widgets::choose(
                ui,
                "range-joint",
                "Driven relationship",
                &mut self.joint,
                &joints,
                None,
            ) {
                changed = true;
            }
            if let Some(joint) = self.joint
                && let Ok((source, _)) = model::read_joint(session.document(), joint)
            {
                let allowed = [
                    JointCoordinate::X,
                    JointCoordinate::Y,
                    JointCoordinate::Z,
                    JointCoordinate::Rotation,
                ]
                .into_iter()
                .filter(|c| source.parameters.kind.allows(*c))
                .collect::<Vec<_>>();
                let previous = self.coordinate;
                if !allowed.contains(&self.coordinate)
                    && let Some(c) = allowed.first()
                {
                    self.coordinate = *c;
                }
                ui.label(crate::localization::text("Coordinate"));
                controls::inspector_combo(ui, "range-coordinate")
                    .selected_text(coordinate_name(self.coordinate))
                    .show_ui(ui, |ui| {
                        for coordinate in allowed {
                            if ui
                                .selectable_value(
                                    &mut self.coordinate,
                                    coordinate,
                                    coordinate_name(coordinate),
                                )
                                .clicked()
                            {
                                ui.close();
                            }
                        }
                    });
                if previous != self.coordinate {
                    let unit = if self.coordinate == JointCoordinate::Rotation {
                        "deg"
                    } else {
                        "mm"
                    };
                    self.start = widgets::literal(0., unit);
                    self.end = widgets::literal(90., unit);
                    self.step = widgets::literal(10., unit);
                    self.fields.reset();
                    changed = true;
                }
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
                ui.small(crate::localization::localized_format!(
                    "{} samples · {} pairs · final interval may be shorter",
                    "{} Proben · {} Paare · Das letzte Intervall kann kürzer sein",
                    values.len(),
                    query.pairs.len()
                ));
            }
        }
        changed |= self.fields.changed;
        if changed {
            self.invalidate();
            self.error = None;
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui, session: &Session, scene: Option<&Arc<Scene>>) {
        self.show_for(ui, session, session.document(), scene);
    }

    pub fn show_for(
        &mut self,
        ui: &mut egui::Ui,
        session: &Session,
        document: &Document,
        scene: Option<&Arc<Scene>>,
    ) {
        if let Some(name) = &mut self.edit_name {
            ui.strong(crate::localization::localized_format!(
                "Edit study",
                "Studie bearbeiten"
            ));
            let label = ui.label(crate::localization::localized_format!(
                "Study name",
                "Studienname"
            ));
            ui.add(
                controls::inspector_text_edit(name).desired_width(controls::inspector_width(ui)),
            )
            .labelled_by(label.id);
        }
        if !self.saved_study {
            if !self.range {
                ui.small("Exact native solid overlap and finite-BRep minimum clearance at the current assembled pose.");
            }
            self.show_inputs(ui, session);
        }
        if let Some(range) = self.range_query() {
            if let Some(value) = travel_control(ui, range, self.position) {
                self.position = Some(value);
                self.selected = match &self.report {
                    Some(AssemblyInspectionReport::Range(report)) => {
                        first_pair(report, self.position)
                    }
                    _ => None,
                };
            }
            if !self.saved_study
                && self.position.is_some()
                && ui
                    .button(crate::localization::text("Return to current pose"))
                    .clicked()
            {
                self.position = None;
                self.selected = None;
            }
        }
        if self.backend.is_none() {
            ui.colored_label(
                egui::Color32::LIGHT_RED,
                "Native assembly inspection provider unavailable",
            );
        }
        if let Some(error) = &self.error {
            ui.colored_label(
                egui::Color32::LIGHT_RED,
                crate::localization::feedback(error),
            );
        }
        if self.pending {
            ui.spinner();
            ui.label(crate::localization::text("Inspecting exact native solids…"));
        }
        let required = self.required_mm(session).unwrap_or(0.);
        if let Some(report) = &self.report {
            match report {
                AssemblyInspectionReport::Current(report) => {
                    show_pairs(
                        ui,
                        session.document(),
                        report,
                        Some(&mut self.selected),
                        required,
                    );
                    if self.selected.is_some() {
                        let hash = report.stamp.source_hash.to_string();
                        ui.small(crate::localization::localized_format!(
                            "Evaluated revision {} · source {}",
                            "Ausgewertete Revision {} · Quelle {}",
                            report.stamp.revision,
                            hash.get(..12).unwrap_or(&hash)
                        ));
                        let status = scene.map(|scene| {
                            report
                                .stamp
                                .check(document, session.revision())
                                .and_then(|_| {
                                    ClearanceMarker::build(
                                        report,
                                        self.selected.unwrap_or_default(),
                                        scene,
                                    )
                                })
                        });
                        match status {
                            Some(Ok(marker)) => {
                                ui.horizontal_wrapped(|ui| {
                                    if ui
                                        .button(crate::localization::text("Fit result"))
                                        .on_hover_text(
                                            crate::localization::text("Frame both occurrences and the native witnesses · camera only, the model is unchanged"),
                                        )
                                        .clicked()
                                    {
                                        self.fit_requested = true;
                                    }
                                    ui.checkbox(&mut self.reveal, crate::localization::text("Reveal targets"))
                                        .on_hover_text(
                                            crate::localization::text("Outline both occurrences over occluding or hidden geometry"),
                                        );
                                });
                                for (side, hidden) in marker.hidden().into_iter().enumerate() {
                                    if hidden {
                                        ui.small(crate::localization::localized_format!("{} occurrence is hidden in the viewport · outlined from its native placement", "Instanz {} ist in der Ansicht ausgeblendet · Umriss anhand ihrer nativen Platzierung",
                                            if side == 0 { "First" } else { "Second" }
                                        ));
                                    }
                                }
                            }
                            Some(Err(error)) => {
                                ui.colored_label(
                                    egui::Color32::LIGHT_YELLOW,
                                    crate::localization::localized_format!(
                                        "Viewport markers hidden: {error}",
                                        "Markierungen in der Ansicht ausgeblendet: {error}"
                                    ),
                                );
                            }
                            None => {
                                ui.small(crate::localization::text(
                                    "Viewport markers need the current native model view",
                                ));
                            }
                        }
                    }
                }
                AssemblyInspectionReport::Range(report) => {
                    let mut unknown = 0;
                    let mut conflicts = 0;
                    for sample in &report.samples {
                        match &sample.result {
                            Err(_) => unknown += 1,
                            Ok(r) => {
                                unknown +=
                                    usize::from(r.pairs.iter().any(|pair| pair.result.is_err()));
                                conflicts += usize::from(r.pairs.iter().any(|pair| {
                                    pair.result.as_ref().is_ok_and(|v| {
                                        v.relation == PairRelation::Overlapping
                                            || v.minimum_clearance_mm < required
                                    })
                                }));
                            }
                        }
                    }
                    ui.small(crate::localization::localized_format!(
                        "{} sampled positions · {conflicts} conflicts · {unknown} incomplete",
                        "{} Prüfpositionen · {conflicts} Konflikte · {unknown} unvollständig",
                        report.samples.len()
                    ));
                    ui.small(crate::localization::localized_format!(
                        "Clearance is checked at sampled positions only.",
                        "Der Abstand wird nur an den Prüfpositionen geprüft."
                    ));
                    if let Some(sample) = report
                        .samples
                        .iter()
                        .find(|s| Some(s.value) == self.position)
                    {
                        match &sample.result {
                            Ok(pair) => {
                                show_pairs(
                                    ui,
                                    session.document(),
                                    pair,
                                    Some(&mut self.selected),
                                    required,
                                );
                                if self.selected.is_some()
                                    && self.display_scene(session).is_some()
                                    && !self.sample_pending()
                                {
                                    ui.horizontal_wrapped(|ui| {
                                        if ui
                                            .button(crate::localization::text("Fit result"))
                                            .clicked()
                                        {
                                            self.fit_requested = true;
                                        }
                                        ui.checkbox(
                                            &mut self.reveal,
                                            crate::localization::text("Reveal targets"),
                                        );
                                    });
                                }
                            }
                            Err(error) => {
                                ui.colored_label(
                                    egui::Color32::LIGHT_RED,
                                    crate::localization::feedback(error.to_string()),
                                );
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Keep the same travel coordinate for drag, keyboard and text input.
/// Angular studies use degrees in the Inspector and radians in the solver.
fn travel_control(
    ui: &mut egui::Ui,
    query: &MotionRangeQuery,
    position: Option<f64>,
) -> Option<f64> {
    use crate::{localization::localized_format, numeric_field::NumericField};
    let unit = query.unit();
    let angle = unit == SampleUnit::Radians;
    let display = |v: f64| if angle { v.to_degrees() } else { v };
    let (start, end) = (display(query.start), display(query.end));
    let current = position.unwrap_or(query.start);
    let mut value = display(current);
    let label = ui
        .horizontal(|ui| {
            let label = ui.label(localized_format!("Travel", "Verfahrweg"));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.strong(sample_position(current, unit));
            });
            label
        })
        .inner;
    let slider = ui
        .scope(|ui| {
            ui.spacing_mut().slider_width = controls::inspector_width(ui).max(28.);
            ui.add_enabled(
                start != end,
                egui::Slider::new(&mut value, start..=end)
                    .smart_aim(false)
                    .show_value(false),
            )
        })
        .inner
        .labelled_by(label.id);
    ui.horizontal(|ui| {
        ui.small(sample_position(query.start, unit));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.small(sample_position(query.end, unit));
        });
    });
    let field = NumericField::new(
        &localized_format!("Exact travel", "Exakter Verfahrweg"),
        if angle { "deg" } else { "mm" },
    )
    .id(ui.make_persistent_id((
        "study-travel",
        query.joint,
        coordinate_name(query.coordinate),
    )))
    .value(ui, &mut value, start..=end);
    let updated = slider.changed()
        || slider.drag_started()
        || slider.clicked()
        || field.input.changed() && value != display(current);
    if !updated {
        return None;
    }
    // Preserve exact range endpoints, including descending angles.
    Some(if value == start {
        query.start
    } else if value == end {
        query.end
    } else if angle {
        value.to_radians()
    } else {
        value
    })
}

fn first_pair(report: &MotionRangeReport, position: Option<f64>) -> Option<usize> {
    report
        .samples
        .iter()
        .find(|s| Some(s.value) == position)?
        .result
        .as_ref()
        .ok()?
        .pairs
        .iter()
        .position(|p| p.result.is_ok())
}

fn sample_position(value: f64, unit: SampleUnit) -> String {
    if unit == SampleUnit::Radians {
        format!("{:.2}°", value.to_degrees())
    } else {
        crate::preferences::format_mm(value)
    }
}

fn coordinate_name(coordinate: JointCoordinate) -> &'static str {
    match coordinate {
        JointCoordinate::X => "Local X",
        JointCoordinate::Y => "Local Y",
        JointCoordinate::Z => "Local Z",
        JointCoordinate::Rotation => "About local Z",
    }
}
fn path_choice(
    ui: &mut egui::Ui,
    id: &str,
    label: &str,
    selected: &mut Option<OccurrencePath>,
    catalog: &[(OccurrencePath, String)],
) -> bool {
    ui.label(label);
    let mut changed = false;
    controls::inspector_combo(ui, id)
        .selected_text(
            selected
                .as_ref()
                .and_then(|s| {
                    catalog
                        .iter()
                        .find(|(p, _)| p == s)
                        .map(|(_, n)| n.as_str())
                })
                .unwrap_or("Choose physical occurrence…"),
        )
        .show_ui(ui, |ui| {
            for (path, name) in catalog {
                if ui
                    .selectable_label(selected.as_ref() == Some(path), name)
                    .clicked()
                {
                    changed |= selected.as_ref() != Some(path);
                    *selected = Some(path.clone());
                    ui.close();
                }
            }
        });
    changed
}
fn path_name(document: &Document, path: &OccurrencePath) -> String {
    std::iter::once(path.root)
        .chain(path.members.iter().copied())
        .map(|id| widgets::name(document, id))
        .collect::<Vec<_>>()
        .join(" / ")
}
fn show_pairs(
    ui: &mut egui::Ui,
    document: &Document,
    report: &PairReport,
    mut selected: Option<&mut Option<usize>>,
    required: f64,
) {
    for (index, pair) in report.pairs.iter().enumerate() {
        ui.push_id(index, |ui| {
            let name = format!(
                "{} / {}",
                path_name(document, &pair.pair.a),
                path_name(document, &pair.pair.b)
            );
            match selected.as_deref_mut() {
                Some(selected) if pair.result.is_ok() => {
                    let active = *selected == Some(index);
                    if ui
                        .selectable_label(active, name)
                        .on_hover_text(crate::localization::text(
                            "Show this pair's witnesses and distance in the viewport",
                        ))
                        .clicked()
                    {
                        *selected = (!active).then_some(index);
                    }
                }
                _ => {
                    ui.label(name);
                }
            }
            match &pair.result {
                Err(error) => {
                    ui.colored_label(
                        egui::Color32::LIGHT_RED,
                        crate::localization::localized_format!(
                            "Unknown: {error}",
                            "Unbekannt: {error}"
                        ),
                    );
                }
                Ok(values) => {
                    let (label, color) = clearance_view::clearance_status(
                        values.relation,
                        values.minimum_clearance_mm,
                        required,
                    );
                    ui.colored_label(color, label);
                    ui.label(crate::localization::localized_format!(
                        "Required minimum clearance: {}",
                        "Erforderlicher Mindestabstand: {}",
                        crate::preferences::format_mm(required)
                    ));
                    ui.small(clearance_view::relation_style(values.relation).0);
                    ui.label(crate::localization::localized_format!(
                        "Measured minimum clearance: {}",
                        "Gemessener Mindestabstand: {}",
                        crate::preferences::format_mm(values.minimum_clearance_mm)
                    ));
                    ui.label(crate::localization::localized_format!(
                        "Overlap volume: {:.6} mm³",
                        "Überlappungsvolumen: {:.6} mm³",
                        values.overlap_volume_mm3
                    ));
                    let witnesses = match values.total_solutions {
                        Some(total) => format!(
                            "{} / {total} closest-point witnesses",
                            values.witnesses.len()
                        ),
                        None => format!(
                            "{} certified witnesses · total not enumerated",
                            values.witnesses.len()
                        ),
                    };
                    ui.small(crate::localization::localized_format!(
                        "{witnesses} · contact tolerance {} mm",
                        "{witnesses} · Kontakttoleranz {} mm",
                        values.tolerance_mm
                    ));
                }
            }
            ui.separator();
        });
    }
}

#[cfg(test)]
#[path = "inspection_native_tests.rs"]
pub(super) mod native_tests;

#[cfg(test)]
#[path = "clearance_view_tests.rs"]
mod clearance_tests;
