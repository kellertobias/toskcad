//! Saved output sets and nonblocking, attributable export jobs.
mod archive;
mod backend;
mod destination;
mod drawing_pdf;
pub use drawing_pdf::DrawingPdfScope;
mod form;
mod preview_geometry;
mod schedule_csv;
use crate::{egui, icons::Icon};
pub use backend::*;
use form::{Catalog, Draft};
use multicad_core::{
    commands::{Actor, Channel, Session, SessionStamp},
    document::{Document, EntityId},
    exchange::*,
};
#[cfg(test)]
pub(crate) use schedule_csv::tests::Service as ScheduleTestService;
use std::{
    collections::{BTreeMap, VecDeque},
    path::Path,
};

fn output_row(
    ui: &mut egui::Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    label: &str,
    kind: &str,
    icon: Icon,
    selected: bool,
    enabled: bool,
) -> egui::Response {
    ui.push_id(id, |ui| {
        if !enabled {
            ui.disable();
        }
        let response = ui.add(
            egui::Button::selectable(selected, ()).min_size(egui::vec2(ui.available_width(), 28.)),
        );
        response.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::WidgetType::Button,
                response.enabled(),
                selected,
                label,
            )
        });
        ui.ctx()
            .accesskit_node_builder(response.id, |node| node.set_description(kind));

        // The text positions come from the row, independent of the button's
        // hover and selection frame margins.
        let content = response.rect.shrink2(egui::vec2(8., 0.));
        let name_left = content.left() + 22.;
        if ui.is_rect_visible(content) && content.right() > name_left {
            let ink = ui
                .style()
                .interact_selectable(&response, selected)
                .text_color();
            let muted = ui.visuals().weak_text_color();
            let name_and_kind = content.right() - name_left;
            let kind_width = name_and_kind * 0.55;
            let kind_galley = egui::WidgetText::from(kind).into_galley(
                ui,
                Some(egui::TextWrapMode::Truncate),
                kind_width,
                egui::TextStyle::Small,
            );
            let kind_left = content.right() - kind_galley.size().x.min(kind_width);
            let name_width = (kind_left - name_left - 8.).max(0.);
            let name_galley = egui::WidgetText::from(label).into_galley(
                ui,
                Some(egui::TextWrapMode::Truncate),
                name_width,
                egui::TextStyle::Button,
            );
            crate::icons::paint_sized(
                ui,
                icon,
                egui::pos2(content.left() + 8., content.center().y),
                ink,
                15.,
            );
            for (left, width, galley, color) in [
                (name_left, name_width, name_galley, ink),
                (kind_left, content.right() - kind_left, kind_galley, muted),
            ] {
                let clip = egui::Rect::from_min_size(
                    egui::pos2(left, content.top()),
                    egui::vec2(width, content.height()),
                );
                ui.painter().with_clip_rect(clip).galley(
                    egui::pos2(left, content.center().y - galley.size().y * 0.5),
                    galley,
                    color,
                );
            }
        }
        response
    })
    .inner
}

fn saved_set_kind(document: &Document, id: EntityId) -> &'static str {
    if read(document, id).is_ok_and(|set| {
        set.recipes.iter().all(|recipe| {
            recipe.output.uses_pages() || matches!(recipe.output, RecipeOutput::ScheduleCsv { .. })
        })
    }) {
        "Paperwork"
    } else {
        "Model export"
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportTool {
    NewSet,
    SheetStep,
    SaveSet,
    Discard,
    Preview,
    Run,
    Cancel,
    ScheduleCsv,
}
impl ExportTool {
    pub const ALL: [Self; 8] = [
        Self::NewSet,
        Self::SheetStep,
        Self::SaveSet,
        Self::Discard,
        Self::Preview,
        Self::Run,
        Self::Cancel,
        Self::ScheduleCsv,
    ];
    pub fn id(self) -> &'static str {
        match self {
            Self::NewSet => "export-set",
            Self::SheetStep => "export-sheet-step",
            Self::SaveSet => "export-set-save",
            Self::Discard => "export-set-discard",
            Self::Preview => "export-preview",
            Self::Run => "export-run",
            Self::Cancel => "export-cancel",
            Self::ScheduleCsv => "export-schedule-csv",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::NewSet => "Add export",
            Self::SheetStep => "Sheet metal STEP",
            Self::SaveSet => "Save set",
            Self::Discard => "Discard edits",
            Self::Preview => "Preview outputs",
            Self::Run => "Run export set",
            Self::Cancel => "Cancel jobs",
            Self::ScheduleCsv => "Schedule CSV",
        }
    }
    pub fn icon(self) -> Icon {
        match self {
            Self::NewSet => Icon::New,
            Self::SheetStep => Icon::SheetFold,
            Self::SaveSet => Icon::Save,
            Self::Discard | Self::Cancel => Icon::Undo,
            Self::Preview => Icon::Library,
            Self::Run => Icon::Export,
            Self::ScheduleCsv => Icon::Grid,
        }
    }
    pub fn aliases(self) -> &'static [&'static str] {
        match self {
            Self::NewSet => &["exportset", "new export set", "Model export"],
            Self::SheetStep => &["sheetstep", "folded step", "JLCPCB", "JLCCNC"],
            Self::SaveSet => &["saveset"],
            Self::Discard => &["discardset"],
            Self::Preview => &["previewexport"],
            Self::Run => &["runexport"],
            Self::Cancel => &["cancelexport"],
            Self::ScheduleCsv => &["schedulecsv", "bomcsv", "csv"],
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
struct SelectionKey {
    document: EntityId,
    session: SessionStamp,
    set: Option<EntityId>,
}
pub(crate) enum OutputPick {
    Model(EntityId),
    PrintPlate(EntityId),
    QuickPrint,
}

pub(crate) struct OutputListState<'a> {
    pub(crate) selected: Option<EntityId>,
    pub(crate) unsaved: Option<&'a str>,
    pub(crate) dirty: bool,
    pub(crate) quick_print: bool,
}

pub(crate) struct EmptyOutputState {
    pub(crate) has_saved: bool,
    pub(crate) can_create: bool,
}

struct Pending {
    session: SessionStamp,
    document: EntityId,
    revision: u64,
    set: EntityId,
    actor: Actor,
    run: bool,
    expected: Option<PreviewKey>,
    catalog_scope: Option<Scope>,
    /// Format of each previewed recipe, for the run receipt.
    formats: BTreeMap<EntityId, &'static str>,
}
struct JobSummary {
    id: EntityId,
    text: String,
    directory: Option<String>,
}
#[derive(Default)]
pub struct ExportWorkspace {
    archive: Option<archive::Job>,
    drawing_pdf: drawing_pdf::State,
    backend: Option<Box<dyn ExportBackend>>,
    selected: Option<EntityId>,
    draft: Option<Draft>,
    original: Option<Draft>,
    preview: Option<ExportPreview>,
    preview_key: Option<SelectionKey>,
    preview_job: Option<EntityId>,
    pending: BTreeMap<EntityId, Pending>,
    history: VecDeque<JobSummary>,
    directory: String,
    error: Option<String>,
    notice: Option<(String, bool)>,
    observed: Option<(SelectionKey, bool)>,
    scheduled: Option<f64>,
    captured: Vec<EntityId>,
    catalog: Catalog,
    catalog_key: Option<(EntityId, SessionStamp)>,
    planar_catalog: Option<PlanarCatalog>,
    schedule: schedule_csv::ScheduleCsv,
    /// The output folder text and why it cannot be used, refreshed when the
    /// text changes.
    directory_check: Option<(String, Option<String>)>,
    /// The panel asked for the native folder dialog.
    folder_requested: bool,
}
impl ExportWorkspace {
    /// The panel asked for the native folder dialog.
    pub fn take_folder_request(&mut self) -> bool {
        std::mem::take(&mut self.folder_requested)
    }
    #[cfg(test)]
    pub fn request_folder_for_test(&mut self) {
        self.folder_requested = true;
    }
    #[cfg(test)]
    pub(crate) fn deny_directory_for_test(&mut self, path: &str) {
        self.directory = path.into();
        self.directory_check = Some((
            path.into(),
            destination::diagnose_with(path, |_| Err(std::io::ErrorKind::PermissionDenied.into())),
        ));
    }
    pub fn directory(&self) -> &str {
        &self.directory
    }
    /// Use a folder chosen in the native dialog; returns why it cannot
    /// receive a bundle, if it cannot.
    pub fn set_directory(&mut self, directory: &str) -> Option<String> {
        self.directory = directory.into();
        self.refresh_directory()
    }
    /// Why the current output folder cannot receive a bundle.
    pub fn directory_problem(&mut self) -> Option<String> {
        match self.cached_directory_check() {
            Some(problem) => problem.clone(),
            None => self.refresh_directory(),
        }
    }

    fn cached_directory_check(&self) -> Option<&Option<String>> {
        self.directory_check
            .as_ref()
            .filter(|(path, _)| path == self.directory.trim())
            .map(|(_, problem)| problem)
    }

    fn refresh_directory(&mut self) -> Option<String> {
        if self
            .directory_check
            .as_ref()
            .and_then(|(_, problem)| problem.as_deref())
            == self.error.as_deref()
        {
            self.error = None;
        }
        let path = self.directory.trim();
        let problem = destination::diagnose(path);
        self.directory_check = Some((path.to_owned(), problem.clone()));
        problem
    }
    pub fn has_backend(&self) -> bool {
        self.backend.is_some()
    }
    pub fn set_backend(&mut self, backend: Box<dyn ExportBackend>) -> Result<(), String> {
        if self.pending() {
            return Err("Wait for accepted export jobs before replacing the output service".into());
        }
        self.backend = Some(backend);
        self.clear_preview();
        self.observed = None;
        Ok(())
    }
    pub fn dirty(&self) -> bool {
        self.draft != self.original
    }
    pub fn writing(&self) -> bool {
        self.archive.is_some()
            || self.pending.values().any(|p| p.run)
            || self.writing_schedule()
            // Direct PDF accepts publication before its automatic preview.
            // Keep lifecycle guards until the complete job acknowledges it.
            || self.drawing_pdf.pending()
    }
    pub fn pending(&self) -> bool {
        self.archive.is_some()
            || !self.pending.is_empty()
            || self.drawing_pdf.pending()
            || self.backend.as_ref().is_some_and(|b| b.pending())
    }
    pub fn take_notice(&mut self) -> Option<(String, bool)> {
        self.notice.take()
    }
    pub fn capture(&mut self, selected: Vec<EntityId>) {
        self.captured = selected;
    }
    fn selection_key(&self, s: &Session) -> SelectionKey {
        SelectionKey {
            document: s.document().id(),
            session: s.stamp(),
            set: self.selected,
        }
    }
    fn clear_preview(&mut self) {
        if let Some(id) = self.preview_job.take()
            && let Some(backend) = self.backend.as_mut()
        {
            backend.cancel(id);
        }
        self.preview = None;
        self.preview_key = None;
        self.error = None;
        self.scheduled = None;
    }
    pub(crate) fn load(&mut self, s: &Session, id: EntityId) -> Result<(), String> {
        let draft = Draft::load(s, id)?;
        self.clear_preview();
        self.selected = Some(id);
        self.draft = Some(draft.clone());
        self.original = Some(draft);
        self.planar_catalog = None;
        self.observed = None;
        Ok(())
    }
    pub fn new_set(&mut self, s: &Session) -> Result<(), String> {
        self.start_set(Draft::new(s))
    }

    fn start_set(&mut self, draft: Draft) -> Result<(), String> {
        if self.dirty() {
            return Err("Save or discard the current export-set edits first".into());
        }
        self.clear_preview();
        self.selected = None;
        self.draft = Some(draft);
        self.original = None;
        self.planar_catalog = None;
        self.observed = None;
        Ok(())
    }
    pub fn discard(&mut self, s: &Session) {
        self.clear_preview();
        self.observed = None;
        if let Some(id) = self.selected {
            if let Err(e) = self.load(s, id) {
                self.error = Some(e);
                self.selected = None;
                self.draft = None;
                self.original = None;
            }
        } else {
            self.draft = None;
            self.original = None;
        }
    }
    fn observe_selection(&mut self, s: &Session, time: f64) {
        let observed = (self.selection_key(s), self.dirty());
        if self.observed == Some(observed) {
            return;
        }
        let source_changed = self.observed.is_some_and(|(key, _)| {
            key.document != observed.0.document || key.session != observed.0.session
        });
        self.clear_preview();
        if source_changed {
            self.planar_catalog = None;
        }
        if !self.dirty()
            && let Some(id) = self.selected
            && (source_changed
                || self.draft.as_ref().is_none_or(|draft| {
                    draft.document != s.document().id() || draft.session != s.stamp()
                }))
            && let Err(error) = self.load(s, id)
        {
            self.error = Some(error);
            self.selected = None;
            self.draft = None;
            self.original = None;
        }
        self.observed = Some((self.selection_key(s), self.dirty()));
        if !self.dirty() && self.selected.is_some() && self.backend.is_some() {
            self.scheduled = Some(time + 0.15);
        }
    }
    pub fn save(&mut self, s: &mut Session, channel: Channel) -> Result<String, String> {
        let d = self
            .draft
            .as_mut()
            .ok_or("Create or select an export set")?;
        if d.document != s.document().id() {
            return Err("Export-set draft belongs to another document".into());
        }
        if d.session != s.stamp() {
            return Err(
                "The source changed. Discard and reopen the export definition to edit it.".into(),
            );
        }
        d.sync_query();
        let id = d.id;
        let before = s.revision();
        let prepared = prepare_set_with_geometry(
            s,
            d.revision,
            Actor::local(channel),
            id,
            &d.name,
            &d.source,
            &d.geometry,
        )
        .map_err(|e| e.to_string())?;
        s.commit(prepared).map_err(|e| e.to_string())?;
        self.load(s, id)?;
        Ok(if s.revision() == before {
            "No canonical changes; draft normalized"
        } else {
            "Export set saved · one Undo step"
        }
        .into())
    }
    fn request_preview(&mut self, s: &Session, channel: Channel) -> Result<String, String> {
        if self.dirty() {
            return Err("Save or discard export-set edits before resolving outputs".into());
        }
        let set = self.selected.ok_or("Select a saved export set")?;
        if self
            .draft
            .as_ref()
            .is_none_or(|draft| draft.document != s.document().id() || draft.session != s.stamp())
        {
            self.load(s, set)?;
        }
        self.clear_preview();
        self.observed = Some((self.selection_key(s), false));
        let actor = Actor::local(channel);
        let b = self
            .backend
            .as_mut()
            .ok_or("Native output service is not installed")?;
        let id = b
            .preview(s.document(), s.revision(), set, actor.clone())
            .map_err(|e| e.to_string())?;
        self.pending.insert(
            id,
            Pending {
                session: s.stamp(),
                document: s.document().id(),
                revision: s.revision(),
                set,
                actor,
                run: false,
                expected: None,
                catalog_scope: None,
                formats: BTreeMap::new(),
            },
        );
        self.preview_job = Some(id);
        Ok("Resolving current output scope…".into())
    }
    pub fn request_planar_catalog(
        &mut self,
        s: &Session,
        channel: Channel,
    ) -> Result<String, String> {
        if self.pending() {
            return Err("Wait for the accepted output query before loading faces".into());
        }
        let draft = self
            .draft
            .as_ref()
            .ok_or("Create or choose an export set")?;
        let scope = draft.source.scope.clone();
        let set = draft.id;
        let actor = Actor::local(channel);
        let id = self
            .backend
            .as_mut()
            .ok_or("Native output service is not installed")?
            .planar_catalog(s.document(), s.revision(), &scope, actor.clone())
            .map_err(|e| e.to_string())?;
        self.pending.insert(
            id,
            Pending {
                session: s.stamp(),
                document: s.document().id(),
                revision: s.revision(),
                set,
                actor,
                run: false,
                expected: None,
                catalog_scope: Some(scope),
                formats: BTreeMap::new(),
            },
        );
        Ok("Loading current native planar faces…".into())
    }
    fn current(&self, s: &Session) -> bool {
        !self.dirty()
            && self.preview_key == Some(self.selection_key(s))
            && self.preview.as_ref().is_some_and(|p| {
                p.key.source.document == s.document().id()
                    && p.key.source.revision == s.revision()
                    && self.selected == Some(p.key.set)
            })
    }
    pub fn enabled(&self, tool: ExportTool, s: &Session) -> bool {
        match tool {
            ExportTool::NewSet | ExportTool::SheetStep => !self.dirty() && !self.pending(),
            ExportTool::SaveSet => self.dirty(),
            ExportTool::Discard => self.dirty(),
            ExportTool::Preview => {
                self.selected.is_some()
                    && !self.dirty()
                    && self.backend.is_some()
                    && !self.pending()
            }
            ExportTool::Run => {
                self.current(s)
                    && self.preview.as_ref().is_some_and(ExportPreview::can_run)
                    && matches!(self.cached_directory_check(), Some(None))
                    && !self.pending()
            }
            ExportTool::Cancel => self.pending(),
            ExportTool::ScheduleCsv => self.backend.is_some(),
        }
    }
    pub fn execute(
        &mut self,
        s: &mut Session,
        tool: ExportTool,
        path: Option<&str>,
        channel: Channel,
    ) -> Result<String, String> {
        match tool {
            ExportTool::NewSet => {
                self.new_set(s)?;
                Ok("Define a reusable scope and output recipes".into())
            }
            ExportTool::SheetStep => {
                self.start_set(Draft::sheet_step(s, &self.captured)?)?;
                Ok(crate::localization::text(
                    "Choose sheet parts and save the set to preview one STEP file per part.",
                )
                .into())
            }
            ExportTool::SaveSet => self.save(s, channel),
            ExportTool::Discard => {
                self.discard(s);
                Ok("Export-set draft discarded".into())
            }
            ExportTool::Preview => self.request_preview(s, channel),
            ExportTool::Run => {
                // Checked afresh: the folder may have changed since it was typed.
                let problem = match path {
                    Some(path) => self.set_directory(path),
                    None => self.refresh_directory(),
                };
                if let Some(problem) = problem {
                    return Err(problem);
                }
                if !self.current(s) {
                    return Err("Preview the current saved set before running it".into());
                }
                let preview = self.preview.as_ref().expect("current preview");
                if !preview.can_run() {
                    return Err(
                        "Empty or unsupported recipes block Run; inspect the preview".into(),
                    );
                }
                preview
                    .key
                    .source
                    .check(s.document(), s.revision())
                    .map_err(|e| e.to_string())?;
                let actor = Actor::local(channel);
                let b = self
                    .backend
                    .as_mut()
                    .ok_or("Native output service is not installed")?;
                let id = b
                    .run(
                        s.document(),
                        s.revision(),
                        &preview.key,
                        Path::new(self.directory.trim()),
                        actor.clone(),
                    )
                    .map_err(|e| e.to_string())?;
                self.pending.insert(
                    id,
                    Pending {
                        session: s.stamp(),
                        document: s.document().id(),
                        revision: s.revision(),
                        set: preview.key.set,
                        actor,
                        run: true,
                        expected: Some(preview.key.clone()),
                        catalog_scope: None,
                        formats: preview
                            .selection
                            .recipes
                            .iter()
                            .map(|r| (r.id, r.output.format_label()))
                            .collect(),
                    },
                );
                Ok(format!(
                    "Export queued for revision {} · source remains unchanged",
                    s.revision()
                ))
            }
            ExportTool::ScheduleCsv => self.schedule_csv(s, path, channel),
            ExportTool::Cancel => {
                self.cancel_drawing_pdf();
                if let Some(b) = self.backend.as_mut() {
                    if let Some(archive) = &self.archive {
                        b.cancel(archive.id);
                    }
                    for id in self.pending.keys().chain(self.schedule.jobs.keys()) {
                        b.cancel(*id);
                    }
                }
                self.scheduled = None;
                Ok("Cancellation requested; completed publications remain recorded".into())
            }
        }
    }
    fn remember(&mut self, id: EntityId, text: String, directory: Option<String>) {
        self.history.push_front(JobSummary {
            id,
            text,
            directory,
        });
        while self.history.len() > 32 {
            self.history.pop_back();
        }
    }
    pub fn poll(&mut self, s: &Session) {
        let mut replies = vec![];
        if let Some(b) = self.backend.as_mut() {
            while let Some(reply) = b.poll() {
                replies.push(reply);
            }
        }
        for reply in replies {
            if self.archive.as_ref().is_some_and(|job| job.id == reply.id) {
                self.accept_archive(reply);
                continue;
            }
            if self.drawing_pdf.owns(reply.id) {
                self.receive_drawing_pdf(reply, s);
                continue;
            }
            if let Some(job) = self.schedule.jobs.remove(&reply.id) {
                self.accept_schedule(job, reply, s);
                continue;
            }
            let Some(p) = self.pending.remove(&reply.id) else {
                self.notice = Some((
                    "Output service returned an unknown job identity".into(),
                    true,
                ));
                continue;
            };
            let current_scope = p.document == s.document().id() && p.session == s.stamp();
            let current_selection = current_scope && self.selected == Some(p.set) && !self.dirty();
            let preview_request = !p.run && p.catalog_scope.is_none();
            if preview_request {
                if self.preview_job != Some(reply.id) {
                    continue;
                }
                self.preview_job = None;
                if !current_selection {
                    continue;
                }
            }
            let current_catalog = current_scope
                && self.draft.as_ref().is_some_and(|draft| {
                    draft.id == p.set && p.catalog_scope.as_ref() == Some(&draft.source.scope)
                });
            if p.catalog_scope.is_some() && !current_catalog {
                continue;
            }
            if reply.document != p.document
                || reply.revision != p.revision
                || reply.actor != p.actor
            {
                if current_selection || current_catalog {
                    self.error = Some("Output result scope differs from the accepted request; inspect the output service".into());
                }
                self.remember(
                    reply.id,
                    "Output result could not be attributed to its accepted request".into(),
                    None,
                );
                continue;
            }
            match reply.result {
                ExportResult::PlanarCatalog(result) if p.catalog_scope.is_some() => match result {
                    Ok(catalog)
                        if Some(&catalog.scope) == p.catalog_scope.as_ref()
                            && catalog.stamp.document == p.document
                            && catalog.stamp.revision == p.revision =>
                    {
                        if catalog.stamp.check(s.document(), s.revision()).is_ok()
                            && self
                                .draft
                                .as_ref()
                                .is_some_and(|d| d.id == p.set && d.source.scope == catalog.scope)
                        {
                            self.planar_catalog = Some(*catalog);
                            self.error = None;
                        }
                    }
                    Ok(_) => {
                        self.error = Some(
                            "Planar face catalog differs from its accepted source request".into(),
                        )
                    }
                    Err(e) => {
                        if e.kind != ErrorKind::Cancelled {
                            self.error = Some(e.to_string());
                        }
                    }
                },
                ExportResult::Preview(result) if !p.run && p.catalog_scope.is_none() => {
                    match result {
                        Ok(preview) => {
                            if preview.requested_by != p.actor
                                || preview.key.set != p.set
                                || preview.selection.set != p.set
                                || preview.selection.stamp != preview.key.source
                                || preview.key.source.document != p.document
                                || preview.key.source.revision != p.revision
                            {
                                self.error = Some(
                                    "Preview identity or source stamp differs from its request"
                                        .into(),
                                );
                                continue;
                            }
                            if s.document().id() == p.document
                                && s.revision() == p.revision
                                && self.selected == Some(p.set)
                                && !self.dirty()
                            {
                                match preview.key.source.check(s.document(), s.revision()) {
                                    Ok(()) => {
                                        let key = self.selection_key(s);
                                        self.observed = Some((key, false));
                                        self.scheduled = None;
                                        self.preview_key = Some(key);
                                        self.preview = Some(*preview);
                                        self.error = None;
                                    }
                                    Err(e) => self.error = Some(e.to_string()),
                                }
                            }
                        }
                        Err(e) => {
                            if e.kind == ErrorKind::Cancelled {
                                self.error = Some("Native preview was canceled.".into());
                            } else {
                                self.error = Some(e.to_string());
                                self.notice = Some((e.to_string(), true));
                            }
                        }
                    }
                }
                ExportResult::Run(result) if p.run => match result {
                    Ok(receipt) => {
                        if p.expected.as_ref() != Some(&receipt.key)
                            || receipt.key.set != p.set
                            || receipt.key.source.document != p.document
                            || receipt.key.source.revision != p.revision
                            || receipt.actor != p.actor
                        {
                            if current_selection {
                                self.error = Some("Published output receipt differs from the accepted job; inspect its manifest".into());
                            }
                            continue;
                        }
                        let text = format!(
                            "{} {} file(s){} from {} revision {} · {} ({:?})",
                            if receipt.reused { "Reused" } else { "Exported" },
                            receipt.files.len(),
                            receipt_formats(&p.formats, &receipt.files),
                            source_name(s, p.document),
                            p.revision,
                            p.actor.id,
                            p.actor.channel,
                        );
                        self.notice = Some((format!("{text} · {}", receipt.directory), false));
                        self.remember(reply.id, text, Some(receipt.directory));
                    }
                    Err(e) => {
                        let text = format!(
                            "Export failed for {} revision {} · {} ({:?}) · {e}",
                            source_name(s, p.document),
                            p.revision,
                            p.actor.id,
                            p.actor.channel,
                        );
                        self.notice = Some((text.clone(), true));
                        if current_selection {
                            self.error = Some(e.to_string());
                        }
                        self.remember(reply.id, text, None);
                    }
                },
                _ => {
                    if current_selection || current_catalog {
                        self.error = Some("Output reply has the wrong operation kind".into());
                    }
                }
            }
        }
    }
    pub fn show(&mut self, ui: &mut egui::Ui, s: &mut Session, allow_io: bool) {
        self.show_with_scene(ui, s, allow_io, None);
    }

    pub fn show_with_scene(
        &mut self,
        ui: &mut egui::Ui,
        s: &mut Session,
        allow_io: bool,
        scene: Option<&crate::viewport::Scene>,
    ) {
        if let Some(OutputPick::Model(id)) = self.show_output_list(ui, s, allow_io, None)
            && let Err(error) = self.load(s, id)
        {
            self.error = Some(error);
        }
        let empty = EmptyOutputState {
            has_saved: sets(s.document()).next().is_some(),
            can_create: self.enabled(ExportTool::NewSet, s),
        };
        if self.show_details(ui, s, allow_io, scene, empty)
            && let Err(error) = self.execute(s, ExportTool::NewSet, None, Channel::Ui)
        {
            self.error = Some(error);
        }
    }

    pub(crate) fn show_output_list(
        &mut self,
        ui: &mut egui::Ui,
        s: &Session,
        allow_io: bool,
        plates: Option<OutputListState<'_>>,
    ) -> Option<OutputPick> {
        self.tick_schedule(s, allow_io);
        let mut picked = None;
        let quick_print = plates.as_ref().is_some_and(|state| state.quick_print);
        let selected_plate = plates.as_ref().and_then(|plate| plate.selected);
        let can_switch = !self.dirty() && plates.as_ref().is_none_or(|plate| !plate.dirty);
        crate::controls::sidebar(ui, egui::Panel::left("saved-export-sets"))
            .frame(
                egui::Frame::new()
                    .fill(crate::theme::PANEL)
                    .inner_margin(12),
            )
            .show(ui, |ui| {
                crate::theme::sidebar_buttons(ui);
                crate::controls::inspector_layout(ui);
                ui.heading(crate::localization::text("Exports"));
                egui::ScrollArea::vertical()
                    .id_salt("export-sets-and-schedule")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if let Some(name) = plates.as_ref().and_then(|plate| plate.unsaved) {
                            ui.small(crate::localization::localized_format!("{name} · Unsaved print plate", "{name} · Ungespeicherte Druckplatte"));
                        }
                        if !quick_print
                            && selected_plate.is_none()
                            && self.selected.is_none()
                            && let Some(draft) = &self.draft
                        {
                            ui.small(crate::localization::localized_format!("{} · Unsaved", "{} · Ungespeichert", draft.name));
                        }
                        let model = sets(s.document()).map(|id| (id, false));
                        let plate = print_plates(s.document()).map(|id| (id, true));
                        let mut rows = model
                            .chain(plate.filter(|_| plates.is_some()))
                            .filter_map(|(id, plate)| {
                                s.document().get(id).map(|entity| (id, &entity.name, plate))
                            })
                            .collect::<Vec<_>>();
                        rows.sort_by(|a, b| a.1.cmp(b.1).then(a.0.cmp(&b.0)));
                        for (id, name, plate) in rows {
                            let active = if plate {
                                selected_plate == Some(id)
                            } else {
                                !quick_print && selected_plate.is_none() && self.selected == Some(id)
                            };
                            let (icon, kind) = if plate {
                                (Icon::PrintPlate, "Print plate")
                            } else {
                                (Icon::Export, saved_set_kind(s.document(), id))
                            };
                            if output_row(ui, id, name, crate::localization::text(kind), icon, active, can_switch)
                                .on_hover_text(name)
                                .clicked()
                                && !active
                            {
                                picked = Some(if plate {
                                    OutputPick::PrintPlate(id)
                                } else {
                                    OutputPick::Model(id)
                                });
                            }
                        }
                        if plates.is_some() {
                            ui.separator();
                            if output_row(ui, "quick-3mf", crate::localization::text("Quick 3MF package"), "3MF", Icon::PrintPlate, quick_print, can_switch)
                                .on_hover_text(crate::localization::text("Package the current Model selection or a saved tag at its Model positions"))
                                .clicked() && !quick_print
                            {
                                picked = Some(OutputPick::QuickPrint);
                            }
                        }
                        self.schedule_section(ui, s, allow_io);
                    });
            });
        picked
    }

    pub(crate) fn show_details(
        &mut self,
        ui: &mut egui::Ui,
        s: &mut Session,
        allow_io: bool,
        scene: Option<&crate::viewport::Scene>,
        empty: EmptyOutputState,
    ) -> bool {
        let time = ui.ctx().input(|i| i.time);
        self.observe_selection(s, time);
        self.poll(s);
        let catalog_key = (s.document().id(), s.stamp());
        if self.catalog_key != Some(catalog_key) {
            self.catalog = Catalog::new(s);
            self.catalog_key = Some(catalog_key);
        }
        if allow_io
            && !self.pending()
            && !self.dirty()
            && self.selected.is_some()
            && self.backend.is_some()
            && self.scheduled.is_some_and(|at| time >= at)
            && let Err(error) = self.request_preview(s, Channel::Ui)
        {
            self.error = Some(error);
            self.scheduled = None;
        }
        if self.pending() || self.scheduled.is_some() {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(16));
        }
        let mut action = None;
        let mut load_planar = false;
        let folder_in_preview = self.current(s) && self.backend.is_some();
        crate::controls::sidebar(ui, egui::Panel::right("export-set-inspector"))
            .frame(
                egui::Frame::new()
                    .fill(crate::theme::PANEL)
                    .inner_margin(12),
            )
            .show(ui, |ui| {
                use crate::inspector_actions::{self, Button, Owner};
                crate::theme::sidebar_buttons(ui);
                crate::controls::inspector_layout(ui);
                if self.draft.is_some() {
                    ui.heading(crate::localization::text("Output settings"));
                    ui.separator();
                }
                let dirty = self.dirty();
                let accent = ui.visuals().selection.bg_fill;
                inspector_actions::scope_with_preview(
                    ui,
                    dirty.then_some(Owner::Output),
                    accent,
                    true,
                    |ui| {
                        if self.draft.is_some() {
                            self.destination_settings(ui, allow_io, !folder_in_preview);
                            ui.separator();
                        }
                        if let Some(draft) = &mut self.draft {
                            crate::controls::inspector_form_layout(ui);
                            load_planar = draft.show(
                                ui,
                                s,
                                &self.captured,
                                &self.catalog,
                                self.planar_catalog.as_ref(),
                            );
                        }
                        if dirty {
                            let clicks = inspector_actions::row(
                                ui,
                                Owner::Output,
                                None,
                                Button::new(
                                    ExportTool::SaveSet.label(),
                                    true,
                                    "Save this export definition as one Undo step",
                                ),
                                Button::new(
                                    ExportTool::Discard.label(),
                                    true,
                                    "Restore the saved export definition",
                                ),
                            );
                            if clicks.apply {
                                action = Some(ExportTool::SaveSet);
                            } else if clicks.cancel {
                                action = Some(ExportTool::Discard);
                            }
                        }
                    },
                );
            });
        self.observe_selection(s, time);
        self.show_preview(ui, s, allow_io, scene, &mut action);
        let start_export = if self.draft.is_none() && !self.pending() {
            let region = ui.available_rect_before_wrap();
            let (title, description, action) = if empty.has_saved {
                (
                    "No output selected",
                    "Select a saved output from the Exports list to see its preview and settings.",
                    None,
                )
            } else {
                (
                    "No saved outputs yet",
                    "Set up a reusable export with the formats and objects you want to include.",
                    Some(("Create your first export", empty.can_create)),
                )
            };
            crate::controls::workspace_empty(ui, region, title, description, action)
        } else {
            false
        };
        if load_planar && allow_io {
            match self.request_planar_catalog(s, Channel::Ui) {
                Ok(message) => {
                    self.notice = Some((message, false));
                    self.error = None;
                }
                Err(error) => self.error = Some(error),
            }
        }
        if let Some(tool) = action {
            match self.execute(s, tool, None, Channel::Ui) {
                Ok(message) => {
                    self.notice = Some((message, false));
                    self.error = None;
                }
                Err(error) => {
                    self.notice = Some((error.clone(), true));
                    self.error = Some(error);
                }
            }
        }
        start_export
    }
    fn destination_settings(&mut self, ui: &mut egui::Ui, allow_io: bool, show_picker: bool) {
        let label = ui.strong(crate::localization::text("Output folder"));
        ui.horizontal_wrapped(|ui| {
            if show_picker && choose_folder(ui, allow_io) {
                self.folder_requested = true;
            }
            let response = ui
                .add(
                    egui::TextEdit::singleline(&mut self.directory)
                        .desired_width(crate::controls::inspector_width(ui))
                        .hint_text(crate::localization::text("Existing absolute folder path")),
                )
                .labelled_by(label.id);
            if response.changed() {
                ui.ctx().request_repaint();
            }
        });
        if let Some(problem) = self.directory_problem() {
            ui.colored_label(
                egui::Color32::LIGHT_YELLOW,
                crate::localization::feedback(problem),
            );
            if !self.directory.trim().is_empty()
                && ui
                    .add_enabled(
                        allow_io,
                        egui::Button::new(crate::localization::text("Check folder again")),
                    )
                    .clicked()
            {
                self.refresh_directory();
                ui.ctx().request_repaint();
            }
        }
    }

    fn show_preview(
        &mut self,
        ui: &mut egui::Ui,
        s: &Session,
        allow_io: bool,
        scene: Option<&crate::viewport::Scene>,
        action: &mut Option<ExportTool>,
    ) {
        if self.draft.is_none()
            && !self.pending()
            && self.history.is_empty()
            && self.error.is_none()
        {
            return;
        }
        egui::Frame::NONE
            .inner_margin(egui::Margin::symmetric(18, 16))
            .show(ui, |ui| {
                crate::controls::inspector_layout(ui);
                ui.heading(crate::localization::text("Output preview"));
                if let Some(draft) = &self.draft {
                    ui.strong(&draft.name);
                }
                let mut results = egui::ScrollArea::vertical().id_salt("export-results");
                if self.draft.is_none() {
                    // Keep the unselected work area reachable even with expanded output history.
                    results = results.max_height((ui.available_height() * 0.35).min(200.));
                }
                results.show(ui, |ui| {
                    if self.draft.is_none() {
                        if let Some(error) = &self.error {
                            ui.colored_label(
                                egui::Color32::LIGHT_RED,
                                crate::localization::feedback(error),
                            );
                        }
                    } else if self.dirty() {
                        ui.label(crate::localization::text(
                            "Edited · Save this definition to generate its preview.",
                        ));
                    } else if self.backend.is_none() {
                        ui.colored_label(
                            egui::Color32::LIGHT_YELLOW,
                            "Blocked · Native output service is unavailable.",
                        );
                    } else if self.current(s)
                        && let Some(preview) = &self.preview
                    {
                        let runnable = allow_io && self.enabled(ExportTool::Run, s);
                        let folder_problem = self.cached_directory_check().cloned().flatten();
                        ui.label(crate::localization::text(if !preview.can_run() {
                            "Blocked · Review the output checks below."
                        } else if runnable {
                            "Ready to export"
                        } else {
                            "Output checks passed."
                        }));
                        let can_pick_folder = allow_io && !self.pending();
                        let mut pick_folder = false;
                        ui.horizontal_wrapped(|ui| {
                            if ui
                                .add_enabled(
                                    runnable,
                                    egui::Button::new(crate::localization::text(
                                        ExportTool::Run.label(),
                                    )),
                                )
                                .on_hover_text(crate::localization::text(
                                    "Export the checked snapshot to the selected folder",
                                ))
                                .clicked()
                            {
                                *action = Some(ExportTool::Run);
                            }
                            pick_folder = choose_folder(ui, can_pick_folder);
                        });
                        self.folder_requested |= pick_folder;
                        if let Some(problem) = &folder_problem {
                            ui.colored_label(
                                egui::Color32::LIGHT_YELLOW,
                                crate::localization::feedback(problem),
                            );
                        } else if preview.can_run() && !runnable {
                            ui.label(crate::localization::text(if self.pending() {
                                "An output job is in progress."
                            } else {
                                "Finish other pending work before exporting."
                            }));
                        }
                        if let Some(scene) = scene
                            && scene.stamp().document == s.document().id()
                            && scene.stamp().revision == s.revision()
                            && scene.model_evaluation().is_some_and(|info| {
                                info.source_hash == preview.key.source.source_hash
                            })
                        {
                            preview_geometry::show(ui, scene, preview);
                        }
                        if let Some(error) = &self.error
                            && Some(error) != folder_problem.as_ref()
                        {
                            ui.colored_label(
                                egui::Color32::LIGHT_RED,
                                crate::localization::feedback(error),
                            );
                        }
                        show_preview_details(ui, s, preview);
                    } else if let Some(error) = &self.error {
                        ui.colored_label(
                            egui::Color32::LIGHT_RED,
                            crate::localization::localized_format!(
                                "Blocked · {error}",
                                "Blockiert · {error}"
                            ),
                        );
                        if ui
                            .add_enabled(
                                allow_io && self.enabled(ExportTool::Preview, s),
                                egui::Button::new(crate::localization::text("Retry preview")),
                            )
                            .clicked()
                        {
                            *action = Some(ExportTool::Preview);
                        }
                    } else if self.preview_job.is_some() || self.scheduled.is_some() {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(crate::localization::text("Resolving native output scope…"));
                        });
                    } else {
                        ui.label(crate::localization::text("Waiting to resolve this export."));
                    }
                    if let Some(error) = &self.error
                        && self.dirty()
                    {
                        ui.colored_label(
                            egui::Color32::LIGHT_RED,
                            crate::localization::feedback(error),
                        );
                    }
                    if self.pending()
                        && ui
                            .button(crate::localization::text("Cancel jobs"))
                            .clicked()
                    {
                        *action = Some(ExportTool::Cancel);
                    }
                    if !self.history.is_empty() {
                        ui.separator();
                        ui.collapsing("Output history", |ui| {
                            for job in &self.history {
                                ui.label(&job.text);
                                if let Some(directory) = &job.directory {
                                    ui.monospace(directory);
                                    if ui
                                        .small_button(crate::localization::text(
                                            "Copy output directory",
                                        ))
                                        .clicked()
                                    {
                                        ui.ctx().copy_text(directory.clone());
                                    }
                                }
                                ui.small(crate::localization::localized_format!(
                                    "Job {}",
                                    "Auftrag {}",
                                    job.id
                                ));
                            }
                        });
                    }
                });
            });
    }
}

fn choose_folder(ui: &mut egui::Ui, enabled: bool) -> bool {
    ui.add_enabled(
        enabled,
        egui::Button::new(crate::localization::text("Choose folder…")),
    )
    .clicked()
}

fn show_preview_details(ui: &mut egui::Ui, s: &Session, preview: &ExportPreview) {
    ui.label(crate::localization::localized_format!(
        "{} matched source occurrence(s) · {} selected page(s) · revision {}",
        "{} passende Quellinstanzen · {} ausgewählte Blätter · Revision {}",
        preview.selection.parts.len(),
        preview.selection.pages.len(),
        preview.key.source.revision,
    ));
    for report in &preview.recipes {
        let name = preview
            .selection
            .recipes
            .iter()
            .find(|recipe| recipe.id == report.recipe)
            .map_or_else(|| "Recipe".to_owned(), recipe_title);
        match &report.status {
            RecipeStatus::Ready => {
                ui.label(crate::localization::localized_format!(
                    "{name} · Ready · {} file(s)",
                    "{name} · Bereit · {} Dateien",
                    report.files
                ));
            }
            RecipeStatus::Empty => {
                ui.colored_label(
                    egui::Color32::LIGHT_YELLOW,
                    crate::localization::localized_format!(
                        "{name} · Empty · Choose a scope containing this output.",
                        "{name} · Leer · Wählen Sie einen Umfang, der diese Ausgabe enthält."
                    ),
                );
            }
            RecipeStatus::Unsupported(reason) => {
                ui.colored_label(
                    egui::Color32::LIGHT_YELLOW,
                    crate::localization::localized_format!(
                        "{name} · Unsupported · {reason}",
                        "{name} · Nicht unterstützt · {reason}"
                    ),
                );
            }
        }
    }
    ui.collapsing("Matched parts and occurrences", |ui| {
        for part in &preview.selection.parts {
            let path = if part.occurrence_names.is_empty() {
                part.name.clone()
            } else {
                format!("{} / {}", part.occurrence_names.join(" / "), part.name)
            };
            ui.label(path)
                .on_hover_text(crate::localization::localized_format!(
                    "Part {} · occurrence path {:?}",
                    "Bauteil {} · Instanzpfad {:?}",
                    part.reference.part,
                    part.reference.occurrence_path,
                ));
        }
    });
    if !preview.artifacts.is_empty() {
        ui.separator();
    }
    for artifact in &preview.artifacts {
        let label = match &artifact.output.subject {
            OutputSubject::Part(reference) => preview
                .selection
                .parts
                .iter()
                .find(|part| part.reference == *reference)
                .map(|part| {
                    if part.occurrence_names.is_empty() {
                        part.name.clone()
                    } else {
                        format!("{} · {}", part.name, part.occurrence_names.join(" / "))
                    }
                })
                .unwrap_or_else(|| "Part".into()),
            OutputSubject::Parts(parts) => format!("Assembly · {} part(s)", parts.len()),
            _ => "Drawing".into(),
        };
        ui.strong(label);
        if let Some(sheet) = &artifact.sheet_step {
            ui.label(crate::localization::localized_format!(
                "{} · {} mm · {} bend(s)",
                "{} · {} mm · {} Biegungen",
                sheet.stock,
                sheet.thickness_mm,
                sheet.bends
            ));
            for warning in &sheet.warnings {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    crate::localization::text(warning),
                );
            }
        }
        if let Some(drawing) = &artifact.drawing {
            ui.label(crate::localization::localized_format!(
                "{} page(s) · {} vector item(s) · {} text line(s)",
                "{} Blätter · {} Vektorelemente · {} Textzeilen",
                drawing.pages.len(),
                drawing.vectors,
                drawing.texts
            ));
        } else if let Some(mesh) = &artifact.mesh {
            ui.label(crate::localization::localized_format!(
                "{} object(s) · {} placement(s) · {} triangles · chord {} mm",
                "{} Objekte · {} Platzierungen · {} Dreiecke · Sehnenabweichung {} mm",
                mesh.objects,
                mesh.build_items,
                mesh.triangles,
                mesh.chord_deviation_mm
            ));
        } else if let Some(planar) = &artifact.planar {
            ui.label(crate::localization::localized_format!(
                "1:1 · {:.3} mm² · {} outer / {} inner loop(s)",
                "1:1 · {:.3} mm² · Außenkonturen: {} / Innenkonturen: {}",
                planar.area_mm2,
                planar.outer_loops,
                planar.inner_loops
            ));
        } else {
            ui.label(crate::localization::localized_format!(
                "{:.3} mm³ · {} solid(s)",
                "{:.3} mm³ · {} Volumenkörper",
                artifact.volume_mm3,
                artifact.solid_count
            ));
        }
        let format = preview
            .selection
            .recipes
            .iter()
            .find(|recipe| recipe.id == artifact.output.recipe)
            .map_or("Unknown format", |recipe| recipe.output.format_label());
        ui.add(egui::Label::new(format!("{format} · {}", artifact.output.filename)).truncate())
            .on_hover_text(&artifact.output.filename);
    }
    for excluded in &preview.excluded {
        let name = s
            .document()
            .get(excluded.reference.part)
            .map_or("Part", |entity| entity.name.as_str());
        let reason = match excluded.reason {
            ExclusionReason::ConsumedProducer => "consumed by a later operation",
            ExclusionReason::NoCurrentSolid => "no current unsuppressed solid",
        };
        ui.colored_label(
            egui::Color32::LIGHT_YELLOW,
            crate::localization::localized_format!(
                "Excluded · {name} · {reason}",
                "Ausgeschlossen · {name} · {reason}"
            ),
        );
    }
    for excluded in &preview.excluded_surfaces {
        ui.colored_label(
            egui::Color32::LIGHT_YELLOW,
            crate::localization::localized_format!(
                "Excluded surface · {}",
                "Ausgeschlossene Fläche · {}",
                excluded.name
            ),
        )
        .on_hover_text(&excluded.reason);
    }
    for page in &preview.selection.pages {
        ui.label(crate::localization::localized_format!(
            "Page {} · {} · {} × {} mm",
            "Blatt {} · {} · {} × {} mm",
            page.number,
            page.title,
            page.paper_mm[0],
            page.paper_mm[1]
        ));
    }
    ui.collapsing("Source identities", |ui| {
        ui.label(crate::localization::localized_format!(
            "Native provider {}",
            "Nativer Anbieter {}",
            preview.provider
        ));
        ui.monospace(crate::localization::localized_format!(
            "Source {}",
            "Quelle {}",
            preview.key.source.source_hash
        ));
        for part in &preview.selection.parts {
            ui.monospace(crate::localization::localized_format!(
                "Part {} · occurrences {:?}",
                "Bauteil {} · Instanzen {:?}",
                part.reference.part,
                part.reference.occurrence_path
            ));
        }
    });
}

#[cfg(test)]
mod tests;

/// The originating document's name for a job receipt, so a receipt never
/// reads as if it came from whichever project is active when it is shown.
fn source_name(s: &Session, document: EntityId) -> String {
    if s.document().id() == document {
        format!("\u{201c}{}\u{201d}", s.document().name())
    } else {
        "another document".into()
    }
}

/// A recipe's preview title: its actual format and extension, with the
/// authored name first when it says something else.
pub(super) fn recipe_title(recipe: &Recipe) -> String {
    let format = format!(
        "{} (.{})",
        crate::localization::text(recipe.output.format_label()),
        recipe.output.extension()
    );
    if recipe.output.is_generated_name(&recipe.name) {
        format
    } else {
        format!("{} · {format}", recipe.name.trim())
    }
}
/// The formats actually written, in recipe order, e.g. ` · PDF, STEP`.
fn receipt_formats(formats: &BTreeMap<EntityId, &'static str>, files: &[WrittenFile]) -> String {
    let mut written: Vec<&str> = vec![];
    for file in files {
        if let Some(label) = formats.get(&file.artifact.output.recipe)
            && !written.contains(label)
        {
            written.push(label);
        }
    }
    if written.is_empty() {
        String::new()
    } else {
        format!(" · {}", written.join(", "))
    }
}
