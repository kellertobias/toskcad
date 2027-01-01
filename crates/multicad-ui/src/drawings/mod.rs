//! Page editing owns authored drawing source; it never invents model views.
mod annotations;
mod canvas;
mod evaluation;
mod fixtures;
mod guided;
mod inspector;
mod loading;
mod measure;
mod placement;
mod renders;
mod schedules;
mod sidebar;
mod snapping;
mod title_edit;
mod view_parts;
mod views;
pub use evaluation::{DrawingBackend, DrawingBackendFactory, DrawingReply, PendingFit};
pub use fixtures::{FixtureOutcome, FixturePlanSpec, FixtureReply, FixtureRequest};
pub use guided::{StandardView, whole_model};
pub use placement::Placement;
pub use schedules::ScheduleStatus;
#[cfg(test)]
pub(crate) mod guided_tests;
#[cfg(test)]
mod loading_tests;
#[cfg(test)]
mod move_tests;
#[cfg(test)]
mod placement_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tree_tests;
use crate::{egui, icons::Icon};
use multicad_core::{
    commands::{Actor, Channel, Session},
    document::EntityId,
    drawings::{self, DrawingBook, Page, PageAction, TextNote},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrawingTool {
    NewDocument,
    AddPage,
    Duplicate,
    Remove,
    MoveEarlier,
    MoveLater,
    Settings,
    Apply,
    Discard,
    Text,
    AddView,
    StandardViews,
    Projection,
    Section,
    Detail,
    Dimension,
    Leader,
    Table,
    ScheduleTable,
    DraftLine,
    DraftCircle,
    DraftArc,
    Hatch,
    DraftDimension,
}
impl DrawingTool {
    pub const ANNOTATIONS: [Self; 8] = [
        Self::Dimension,
        Self::Leader,
        Self::Table,
        Self::DraftLine,
        Self::DraftCircle,
        Self::DraftArc,
        Self::Hatch,
        Self::DraftDimension,
    ];
    pub const ALL: [Self; 24] = [
        Self::NewDocument,
        Self::AddPage,
        Self::Duplicate,
        Self::Remove,
        Self::MoveEarlier,
        Self::MoveLater,
        Self::Settings,
        Self::Apply,
        Self::Discard,
        Self::Text,
        Self::AddView,
        Self::StandardViews,
        Self::Projection,
        Self::Section,
        Self::Detail,
        Self::Dimension,
        Self::Leader,
        Self::Table,
        Self::ScheduleTable,
        Self::DraftLine,
        Self::DraftCircle,
        Self::DraftArc,
        Self::Hatch,
        Self::DraftDimension,
    ];
    pub fn id(self) -> &'static str {
        match self {
            Self::NewDocument => "drawing-new",
            Self::AddPage => "sheet-page",
            Self::Duplicate => "page-duplicate",
            Self::Remove => "page-remove",
            Self::MoveEarlier => "page-earlier",
            Self::MoveLater => "page-later",
            Self::Settings => "page-setup",
            Self::Apply => "page-apply",
            Self::Discard => "page-discard",
            Self::Text => "drawing-note",
            Self::AddView => "drawing-add-view",
            Self::StandardViews => "drawing-standard-views",
            Self::Projection => "drawing-projection",
            Self::Section => "drawing-section",
            Self::Detail => "drawing-detail",
            Self::Dimension => "drawing-dimension",
            Self::Leader => "drawing-leader",
            Self::Table => "drawing-table",
            Self::ScheduleTable => "drawing-schedule",
            Self::DraftLine => "draft-line",
            Self::DraftCircle => "draft-circle",
            Self::DraftArc => "draft-arc",
            Self::Hatch => "draft-hatch",
            Self::DraftDimension => "draft-dimension",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::NewDocument => "New drawing",
            Self::AddPage => "Add page",
            Self::Duplicate => "Duplicate page",
            Self::Remove => "Remove page",
            Self::MoveEarlier => "Move earlier",
            Self::MoveLater => "Move later",
            Self::Settings => "Page setup",
            Self::Apply => "Apply page",
            Self::Discard => "Discard edits",
            Self::Text => "Text note",
            Self::AddView => "Add model view",
            Self::StandardViews => "Standard views",
            Self::Projection => "Model view",
            Self::Section => "Section view",
            Self::Detail => "Detail view",
            Self::Dimension => "Model dimension",
            Self::Leader => "Leader",
            Self::Table => "Table",
            Self::ScheduleTable => "Schedule table",
            Self::DraftLine => "Sheet line",
            Self::DraftCircle => "Sheet circle",
            Self::DraftArc => "Sheet arc",
            Self::Hatch => "Sheet hatch",
            Self::DraftDimension => "Sheet dimension",
        }
    }
    pub fn icon(self) -> Icon {
        match self {
            Self::NewDocument | Self::AddPage => Icon::New,
            Self::Remove => Icon::Trash,
            Self::MoveEarlier => Icon::ArrowUp,
            Self::MoveLater => Icon::ArrowDown,
            Self::Settings => Icon::Settings,
            Self::Apply => Icon::Save,
            Self::Discard => Icon::Undo,
            Self::Text => Icon::Sketch,
            Self::Duplicate => Icon::Page,
            Self::Projection | Self::AddView => Icon::Orthographic,
            Self::StandardViews => Icon::Grid,
            Self::Section => Icon::Section,
            Self::Detail => Icon::Fit,
            Self::Dimension => Icon::Measure,
            Self::DraftDimension => Icon::SketchDimension,
            Self::Leader => Icon::Line,
            Self::Table | Self::ScheduleTable => Icon::Grid,
            Self::DraftLine => Icon::Line,
            Self::DraftCircle => Icon::Circle,
            Self::DraftArc => Icon::Arc,
            Self::Hatch => Icon::Section,
        }
    }
    pub fn aliases(self) -> &'static [&'static str] {
        match self {
            Self::NewDocument => &["newdrawing"],
            Self::AddPage => &["newpage"],
            Self::Duplicate => &["duplicatepage"],
            Self::Remove => &["removepage"],
            Self::MoveEarlier => &["pageup"],
            Self::MoveLater => &["pagedown"],
            Self::Settings => &["pagesetup"],
            Self::Apply => &["applypage"],
            Self::Discard => &["discardpage"],
            Self::Text => &["pagenote"],
            Self::AddView => &["addview"],
            Self::StandardViews => &["standardviews", "threeviews"],
            Self::Projection => &["drawingview", "projection"],
            Self::Section => &["drawingsection"],
            Self::Detail => &["drawingdetail"],
            Self::Dimension => &["drawingdim", "modeldim"],
            Self::Leader => &["leader"],
            Self::Table => &["table"],
            Self::ScheduleTable => &["schedule", "bom", "cutlist"],
            Self::DraftLine => &["sheetline"],
            Self::DraftCircle => &["sheetcircle"],
            Self::DraftArc => &["sheetarc"],
            Self::Hatch => &["sheethatch"],
            Self::DraftDimension => &["sheetdim"],
        }
    }
}
#[derive(Default)]
pub struct DrawingEditor {
    sidebar: sidebar::State,
    book: Option<EntityId>,
    selected: Option<EntityId>,
    draft: Option<Page>,
    original: Option<Page>,
    revision: Option<u64>,
    pub error: Option<String>,
    feed: evaluation::DrawingFeed,
    preview_input: Option<(EntityId, u64, Option<EntityId>, Option<Page>)>,
    selected_view: Option<EntityId>,
    view_inspector_tab: inspector::ViewInspectorTab,
    /// Two-click section or detail selection, keyed by the edited view.
    view_pick: Option<(EntityId, Option<[f64; 2]>)>,
    selected_annotation: Option<EntityId>,
    title_edit: Option<title_edit::TitleEdit>,
    sheet_measure: Option<measure::SheetMeasure>,
    schedules: schedules::ScheduleState,
    /// The optional fixture-table setup editor (CAD-102).
    fixtures: fixtures::FixtureState,
    /// How Fit view to page chooses the view scale.
    fit_mode: drawings::FitMode,
    /// A note or sheet drafting being placed on the paper; not yet in the draft.
    placement: Option<Placement>,
    /// Focus the pending note's text field on the next frame.
    focus_note: bool,
    /// The paper's screen rectangle and scale from the last frame.
    last_paper: Option<(egui::Rect, f32)>,
    sheet_view: canvas::SheetView,
    /// A placed view being dragged and the paper mm moved so far.
    view_drag: Option<views::ViewDrag>,
    /// Confirmation of the last completed page edit, until the next edit.
    notice: Option<String>,
    /// The last current preview with its page and revision. A page that only
    /// moved views keeps showing it while the moved page regenerates.
    last_shown: Option<(Page, u64, std::sync::Arc<drawings::DrawingEvaluation>)>,
    /// The model selection Add model view shows instead of the whole model.
    model_selection: Vec<EntityId>,
    /// Add model view or Standard views in progress.
    view_placement: Option<guided::ViewPlacement>,
}
impl DrawingEditor {
    pub(crate) fn blueprint(&mut self) -> &mut bool {
        &mut self.sheet_view.blueprint
    }
    pub fn dirty(&self) -> bool {
        self.draft != self.original
    }
    pub fn sync(&mut self, session: &Session) -> Result<DrawingBook, String> {
        if self.dirty()
            && self
                .book
                .is_some_and(|id| session.document().get(id).is_none())
        {
            return Err(
                "The drawing source was removed. Discard the retained page draft to continue"
                    .into(),
            );
        }
        if self
            .book
            .is_none_or(|id| session.document().get(id).is_none())
        {
            self.book = drawings::books(session.document()).next();
            self.selected = None;
            self.draft = None;
            self.original = None;
            self.revision = None;
        }
        let book = match self.book {
            Some(id) => drawings::read(session.document(), id).map_err(|e| e.to_string())?,
            None => DrawingBook::default(),
        };
        if !self.dirty() && (self.revision != Some(session.revision()) || self.draft.is_none()) {
            if self
                .selected
                .is_none_or(|id| book.pages.iter().all(|page| page.id != id))
            {
                self.selected = book.pages.first().map(|page| page.id);
            }
            self.draft = book
                .pages
                .iter()
                .find(|page| Some(page.id) == self.selected)
                .cloned();
            self.original = self.draft.clone();
            self.sheet_view.renders.sync_selection(self.draft.as_ref());
            self.revision = Some(session.revision());
        }
        Ok(book)
    }
    fn validate_draft(&self) -> Result<(), String> {
        DrawingBook {
            pages: vec![self.draft.clone().ok_or("Select a page first")?],
        }
        .validate()
        .map_err(|e| e.to_string())
    }
    pub fn enabled(&self, tool: DrawingTool, session: &Session) -> bool {
        if self.sheet_measure.is_some()
            && !matches!(
                tool,
                DrawingTool::Dimension | DrawingTool::DraftDimension | DrawingTool::Discard
            )
        {
            return false;
        }
        match tool {
            DrawingTool::Apply => {
                self.dirty()
                    && self.revision == Some(session.revision())
                    && self
                        .book
                        .is_some_and(|id| session.document().get(id).is_some())
                    && self.validate_draft().is_ok()
                    && self.changed_views_ready(session)
            }
            DrawingTool::Discard => self.dirty(),
            DrawingTool::Settings => self.selected.is_some(),
            DrawingTool::Text => self.selected.is_some(),
            DrawingTool::ScheduleTable => {
                self.selected.is_some() && self.navigation_ready() && self.has_backend_factory()
            }
            DrawingTool::Dimension => self.draft.as_ref().is_some_and(|p| !p.views.is_empty()),
            tool if DrawingTool::ANNOTATIONS.contains(&tool) => self.selected.is_some(),
            DrawingTool::Projection | DrawingTool::Section => {
                self.selected.is_some() && self.has_backend_factory()
            }
            DrawingTool::Detail => self.detail_source().is_ok(),
            DrawingTool::AddView | DrawingTool::StandardViews => {
                self.selected.is_some()
                    && self.has_backend_factory()
                    && self.view_placement.is_none()
                    && !self.placing()
                    && self.view_pick.is_none()
            }
            // Without a drawing, New drawing is the one way to start.
            DrawingTool::AddPage => self.book.is_some() && self.navigation_ready(),
            DrawingTool::NewDocument => self.navigation_ready(),
            _ => self.selected.is_some() && self.navigation_ready(),
        }
    }
    pub fn invoke(
        &mut self,
        session: &mut Session,
        tool: DrawingTool,
        channel: Channel,
    ) -> Result<(), String> {
        if self.sheet_measure.is_some()
            && !matches!(
                tool,
                DrawingTool::Dimension | DrawingTool::DraftDimension | DrawingTool::Discard
            )
        {
            return Err("Finish or cancel Measure first".into());
        }
        if !self.navigation_ready()
            && !self.dirty()
            && matches!(
                tool,
                DrawingTool::NewDocument
                    | DrawingTool::AddPage
                    | DrawingTool::Duplicate
                    | DrawingTool::Remove
                    | DrawingTool::MoveEarlier
                    | DrawingTool::MoveLater
            )
        {
            return Err("Finish or cancel the current sheet placement first".into());
        }
        if tool == DrawingTool::Discard {
            self.cancel_placement();
            self.sheet_measure = None;
            self.title_edit = None;
            self.draft = self.original.clone();
            if self
                .book
                .is_some_and(|id| session.document().get(id).is_none())
            {
                self.draft = None;
                self.original = None;
            }
            self.revision = None;
            self.error = None;
            self.sync(session)?;
            return Ok(());
        }
        let book = self.sync(session)?;
        let previous_selection = (self.book, self.selected);
        let actor = Actor::local(channel);
        if tool == DrawingTool::Settings {
            self.clear_view_selection();
            return Ok(());
        }
        if tool == DrawingTool::Detail {
            return self.add_detail_view(session);
        }
        let view_kind = match tool {
            DrawingTool::Projection => Some(drawings::ViewKind::Projection),
            DrawingTool::Section => Some(drawings::ViewKind::Section {
                offset_mm: 10.,
                range: Default::default(),
                window: Default::default(),
            }),
            _ => None,
        };
        if matches!(tool, DrawingTool::AddView | DrawingTool::StandardViews) {
            if !self.has_backend_factory() {
                return Err("Native drawing provider is unavailable".into());
            }
            return self.begin_view_placement(session, tool == DrawingTool::StandardViews);
        }
        if let Some(kind) = view_kind {
            if !self.has_backend_factory() {
                return Err("Native drawing provider is unavailable".into());
            }
            return self.add_view(kind);
        }
        if matches!(channel, Channel::Ui | Channel::CommandLine) {
            match tool {
                DrawingTool::Dimension => {
                    return self.begin_sheet_measure(session, measure::DimensionSpace::Model);
                }
                DrawingTool::DraftDimension => {
                    return self.begin_sheet_measure(session, measure::DimensionSpace::Paper);
                }
                _ => {}
            }
        }
        if matches!(channel, Channel::Ui | Channel::CommandLine) && placement::is_drafting(tool) {
            return self.begin_draft(tool);
        }
        if DrawingTool::ANNOTATIONS.contains(&tool) {
            return self.add_annotation(session, tool);
        }
        if tool == DrawingTool::ScheduleTable {
            if !self.has_backend_factory() {
                return Err("Native schedules are unavailable".into());
            }
            self.selected.ok_or("Add a page first")?;
            if !self.navigation_ready() {
                return Err("Finish or cancel the current sheet placement first".into());
            }
            self.schedules.chooser = true;
            return Ok(());
        }
        if tool == DrawingTool::Text && matches!(channel, Channel::Ui | Channel::CommandLine) {
            return self.begin_note();
        }
        if tool == DrawingTool::Text {
            let page = self.draft.as_mut().ok_or("Add a page first")?;
            let margin = page.settings.margin_mm;
            page.notes.push(TextNote {
                id: EntityId::new(),
                position_mm: [margin + 5., margin + 5.],
                text: String::new(),
            });
            return Ok(());
        }
        if tool == DrawingTool::Apply {
            if !self.changed_views_ready(session) {
                return Err("Generate a successful current native preview for the changed drawing views before Apply".into());
            }
            if !self.dirty() {
                return Err("There are no unapplied page edits".into());
            }
            let page = self.draft.clone().ok_or("Select a page first")?;
            let id = self.book.ok_or("Create a drawing first")?;
            let prepared = drawings::prepare(
                session,
                self.revision.ok_or("Reload this page")?,
                actor,
                id,
                PageAction::Replace(page),
            )
            .map_err(|e| e.to_string())?;
            session.commit(prepared).map_err(|e| e.to_string())?;
            self.original = self.draft.clone();
            self.revision = None;
            self.sync(session)?;
            self.error = None;
            self.notice = Some(format!(
                "Page applied · revision {} · Undo restores the previous page",
                session.revision()
            ));
            return Ok(());
        }
        if self.dirty() {
            return Err("Apply or discard page edits first".into());
        }
        if tool == DrawingTool::NewDocument || (tool == DrawingTool::AddPage && self.book.is_none())
        {
            let mut page = Page::new("1");
            page.settings.app_logo = crate::preferences::title_logo_default();
            self.selected = Some(page.id);
            let (id, prepared) = drawings::prepare_create(
                session,
                session.revision(),
                actor,
                &sidebar::new_book_name(session),
                Some(page),
            )
            .map_err(|e| e.to_string())?;
            session.commit(prepared).map_err(|e| e.to_string())?;
            self.book = Some(id);
        } else {
            let selected = self.selected;
            let action = match tool {
                DrawingTool::AddPage => {
                    let mut page = Page::new(drawings::next_number(&book));
                    page.settings.app_logo = crate::preferences::title_logo_default();
                    self.selected = Some(page.id);
                    PageAction::Add(page)
                }
                DrawingTool::Duplicate => {
                    let id = EntityId::new();
                    self.selected = Some(id);
                    PageAction::Duplicate {
                        page: selected.ok_or("Select a page")?,
                        new_page: id,
                    }
                }
                DrawingTool::Remove => PageAction::Remove(selected.ok_or("Select a page")?),
                DrawingTool::MoveEarlier | DrawingTool::MoveLater => {
                    let selected = selected.ok_or("Select a page")?;
                    let index = book
                        .pages
                        .iter()
                        .position(|page| page.id == selected)
                        .ok_or("Page is missing")?;
                    let before = if tool == DrawingTool::MoveEarlier {
                        if index == 0 {
                            return Ok(());
                        }
                        Some(book.pages[index - 1].id)
                    } else {
                        if index + 1 == book.pages.len() {
                            return Ok(());
                        }
                        book.pages.get(index + 2).map(|page| page.id)
                    };
                    PageAction::Move {
                        page: selected,
                        before,
                    }
                }
                _ => return Ok(()),
            };
            let prepared = drawings::prepare(
                session,
                session.revision(),
                actor,
                self.book.ok_or("Create a drawing first")?,
                action,
            )
            .map_err(|e| e.to_string())?;
            session.commit(prepared).map_err(|e| e.to_string())?;
        }
        self.revision = None;
        self.sync(session)?;
        if previous_selection != (self.book, self.selected) {
            self.feed.clear();
            self.preview_input = None;
            self.selected_view = None;
            self.selected_annotation = None;
            self.view_pick = None;
            self.last_paper = None;
            self.schedules = Default::default();
        }
        self.error = None;
        Ok(())
    }
    #[cfg(test)]
    fn select(&mut self, session: &Session, id: EntityId) -> Result<(), String> {
        self.select_sheet(
            session,
            self.book.ok_or("Create a drawing first")?,
            Some(id),
        )
    }
    fn select_view(&mut self, view: EntityId) {
        if self.view_pick.is_some_and(|(target, _)| target != view) {
            self.cancel_view_pick();
        }
        if self.selected_view.is_none() {
            self.view_inspector_tab = Default::default();
        }
        self.sheet_view.renders.selected = None;
        self.selected_view = Some(view);
        self.selected_annotation = None;
    }

    fn can_clear_view_selection(&self) -> bool {
        (self.selected_view.is_some() || self.sheet_view.renders.selected.is_some())
            && self.sheet_measure.is_none()
            && self.view_drag.is_none()
            && !self.placing()
            && !self.view_placement_active()
            && !self.schedules.placing()
            && self.view_pick.is_none()
    }

    pub(crate) fn clear_view_selection(&mut self) -> bool {
        if !self.can_clear_view_selection() {
            return false;
        }
        self.selected_view = None;
        self.sheet_view.renders.selected = None;
        true
    }

    pub fn show(&mut self, ui: &mut egui::Ui, session: &mut Session) {
        self.sync_for_display(session).ok();
        if self.selected_view.is_some() || self.selected_annotation.is_some() {
            self.sheet_view.renders.selected = None;
        }
        if self.dirty() {
            self.notice = None;
        }
        if let Some(action) = self.sidebar(ui, session) {
            let result = match action {
                sidebar::Action::Select { book, page } => {
                    self.select_sheet(session, book, page).map(|()| {
                        self.clear_view_selection();
                    })
                }
                sidebar::Action::Render { book, page, render } => self
                    .select_sheet(session, book, Some(page))
                    .map(|()| self.select_render(render)),
                sidebar::Action::View { book, page, view } => self
                    .select_sheet(session, book, Some(page))
                    .map(|()| self.select_view(view)),
            };
            if let Err(error) = result {
                self.error = Some(error);
            }
        }
        let (index, total) = match self.sync_for_display(session) {
            Ok(book) => book,
            Err(error) => {
                self.title_edit = None;
                ui.colored_label(
                    egui::Color32::LIGHT_RED,
                    crate::localization::feedback(error),
                );
                return;
            }
        };
        let new_drawing = crate::controls::inspector_panel(ui, "drawing-inspector")
            .default_size(270.)
            .show(ui, |ui| {
                use crate::inspector_actions::{self, Owner};
                crate::theme::sidebar_buttons(ui);
                let heading = self.inspector_heading();
                let new_drawing = crate::controls::sidebar_heading(
                    ui,
                    crate::localization::text(heading),
                    |ui| {
                        self.book.is_some() && ui
                        .add_enabled_ui(self.navigation_ready(), |ui| {
                            crate::icons::compact_button(
                                ui,
                                Icon::New,
                                crate::localization::text("New drawing"),
                            )
                        })
                        .inner
                        .on_disabled_hover_text(crate::localization::text(
                            "Apply/discard page edits or finish/cancel the current placement first",
                        ))
                        .clicked()
                    },
                );
                if self.view_inspector_tabs_available() {
                    self.view_inspector_tabs(ui);
                }
                let status = self.inspector_status(ui, session);
                let bottom_status = if heading == "Sheet settings" {
                    Some(status)
                } else {
                    status.show_above(ui);
                    None
                };
                let owner =
                    (self.dirty() && !self.view_placement_active()).then_some(Owner::DrawingPage);
                ui.push_id((heading, self.selected_view), |ui| {
                    inspector_actions::scope_with_body_bottom(
                        ui,
                        owner,
                        ui.visuals().selection.bg_fill,
                        true,
                        |ui| {
                            if let Some(status) = bottom_status {
                                status.show_bottom(ui);
                            }
                        },
                        |ui| self.inspector(ui, session),
                    );
                });
                new_drawing
            })
            .inner;
        self.tick_views(ui.ctx(), session);
        self.tick_view_placement(session);
        self.tick_schedules(session);
        self.tick_fixtures(session);
        let measuring = self.sheet_measure.is_some();
        let allow_clear = self.can_clear_view_selection();
        let edit_title_fields = self.title_edit.is_none()
            && !measuring
            && self.view_drag.is_none()
            && self.view_pick.is_none()
            && !self.placing()
            && !self.view_placement_active()
            && !self.schedules.chooser
            && !self.schedules.placing();
        let evaluation = self.shown_evaluation(session);
        let mut event = canvas::CanvasEvent::default();
        let mut title_footer = None;
        egui::CentralPanel::default().show(ui, |ui| {
            if let Some(page) = &self.draft {
                ui.set_clip_rect(ui.clip_rect().intersect(ui.available_rect_before_wrap()));
                let moved = self.view_drag.and_then(|drag| {
                    let mut page = page.clone();
                    drawings::move_view(&mut page, drag.id, drag.delta_mm).ok()?;
                    Some(page)
                });
                let hint = self.next_step_hint().map(|hint| layout_hint(ui, hint));
                self.sheet_view.sync_images(ui.ctx(), session, page);
                event = canvas::show(
                    ui,
                    &mut self.sheet_view,
                    moved.as_ref().unwrap_or(page),
                    index,
                    total,
                    evaluation.as_deref(),
                    self.selected_view,
                    self.view_pick.map(|(_, first)| first),
                    self.selected_annotation,
                    edit_title_fields,
                    hint.as_ref().map(|(rect, _)| *rect),
                    self.view_placement.as_ref().filter(|_| moved.is_none()),
                    if let Some(error) = self.feed.error.as_deref() {
                        loading::PreviewState::Failed(error)
                    } else if self.feed.pending() {
                        loading::PreviewState::Generating
                    } else {
                        loading::PreviewState::Idle
                    },
                );
                self.last_paper = event.paper;
                if let Some((paper, scale)) = event.paper {
                    if let Some(drag) = self.view_drag
                        && event
                            .drag
                            .is_some_and(|(id, _, stopped)| id == drag.id && !stopped)
                    {
                        drag.paint_guides(
                            ui,
                            paper,
                            scale,
                            if self.sheet_view.blueprint {
                                self.sheet_view.palette().accent
                            } else {
                                views::SNAP_GUIDE_COLOR
                            },
                        );
                    }
                    self.placement_overlay(ui, paper, scale);
                    self.view_placement_overlay(ui, paper, scale);
                    self.sheet_measure_overlay(ui, paper, scale, session);
                }
                if let Some((rect, galley)) = hint {
                    if self.title_edit.is_some() || event.title_field.is_some() {
                        title_footer = Some(rect);
                    } else {
                        paint_hint(ui, rect, galley);
                    }
                }
            } else if let Some(tool) = self.empty_state(ui)
                && let Err(error) = self.invoke(session, tool, Channel::Ui)
            {
                self.error = Some(error);
            }
        });
        if measuring
            || self.placing()
            || self.view_pick.is_some()
            || self.view_placement.is_some()
            || self.title_edit.is_some()
            || event.title_field.is_some()
        {
            event.render = None;
            event.view = None;
            event.annotation = None;
            event.drag = None;
            self.view_drag = None;
        }
        let resolved_drag = |id, delta: egui::Vec2| {
            let (_, scale) = event.paper?;
            views::ViewDrag::resolve(
                self.draft.as_ref()?,
                evaluation.as_deref(),
                id,
                [f64::from(delta.x), f64::from(delta.y)],
                scale,
            )
        };
        match event.drag {
            Some((id, delta, false)) => {
                let next = resolved_drag(id, delta);
                if next != self.view_drag {
                    self.view_drag = next;
                    ui.ctx().request_repaint();
                }
            }
            Some((id, delta, true)) => {
                let ending = if delta.is_finite() {
                    resolved_drag(id, delta)
                } else {
                    self.view_drag.filter(|drag| drag.id == id)
                };
                self.view_drag = None;
                let delta = ending.map_or([0.; 2], |drag| drag.delta_mm);
                if let Err(error) = self.finish_view_drag(session, id, delta) {
                    self.error = Some(error);
                }
            }
            None => self.view_drag = None,
        }
        if let Some(render) = event.render
            && let Err(error) = self.handle_render_event(session, render)
        {
            self.error = Some(error);
        }
        if let Some(id) = event.view {
            self.select_view(id);
        }
        if let Some(id) = event.annotation {
            self.sheet_view.renders.selected = None;
            self.selected_annotation = Some(id);
            self.selected_view = None;
        }
        if allow_clear && event.clear_view && self.title_edit.is_none() {
            self.clear_view_selection();
        }
        if let Some(point) = event.pick_mm
            && let Err(error) = self.pick_view_point(point)
        {
            self.error = Some(error);
            self.view_pick = None;
        }
        if let Some(field) = event.title_field {
            self.open_title_edit(session, field);
        }
        self.show_title_edit(ui, session, event.title_cells, title_footer);
        if new_drawing
            && let Err(error) = self.invoke(session, DrawingTool::NewDocument, Channel::Ui)
        {
            self.error = Some(error);
        }
    }
}

impl DrawingEditor {
    /// The centred empty sheet area: one large primary action.
    fn empty_state(&self, ui: &mut egui::Ui) -> Option<DrawingTool> {
        let (heading, text, tool) = if self.book.is_some() {
            (
                "This drawing has no pages",
                "Add a page, then add a model view.",
                DrawingTool::AddPage,
            )
        } else {
            (
                "No drawing pages",
                "Start a drawing, then add a front view of your model with Add model view.",
                DrawingTool::NewDocument,
            )
        };
        let mut chosen = None;
        let rect = ui.available_rect_before_wrap();
        let block =
            egui::Rect::from_center_size(rect.center(), egui::vec2(rect.width().min(420.), 150.));
        ui.scope_builder(egui::UiBuilder::new().max_rect(block), |ui| {
            ui.vertical_centered(|ui| {
                ui.heading(crate::localization::text(heading));
                ui.add_space(4.);
                ui.label(crate::localization::text(text));
                ui.add_space(14.);
                let button = egui::Button::new(
                    egui::RichText::new(crate::localization::text(tool.label()))
                        .size(17.)
                        .strong(),
                )
                .fill(egui::Color32::from_rgb(30, 110, 180))
                .min_size(egui::vec2(220., 46.));
                if ui
                    .add_enabled(self.navigation_ready(), button)
                    .on_hover_text(crate::localization::text(match tool {
                        DrawingTool::NewDocument => "Create a drawing with its first sheet",
                        _ => "Add a sheet to this drawing",
                    }))
                    .clicked()
                {
                    chosen = Some(tool);
                }
            });
        });
        chosen
    }
    /// Pointer placement of a pending Add model view on the paper.
    fn view_placement_overlay(&mut self, ui: &mut egui::Ui, paper: egui::Rect, scale: f32) {
        if self.view_placement.is_none() {
            return;
        }
        if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            self.cancel_view_placement();
            return;
        }
        let response = ui
            .interact(
                paper,
                ui.id().with("drawing-view-placement"),
                egui::Sense::click(),
            )
            .on_hover_cursor(egui::CursorIcon::Crosshair);
        if response.clicked()
            && let Some(at) = response.interact_pointer_pos()
            && let Err(error) = self.place_view(canvas::paper_point(paper, scale, at))
        {
            self.error = Some(error);
        }
    }
}
fn layout_hint(ui: &egui::Ui, hint: String) -> (egui::Rect, std::sync::Arc<egui::Galley>) {
    let area = ui.clip_rect();
    let galley = ui.painter().layout(
        hint,
        egui::FontId::proportional(13.),
        egui::Color32::WHITE,
        (area.width() - 32.).max(80.),
    );
    let size = galley.size() + egui::vec2(20., 10.);
    let rect = egui::Rect::from_center_size(
        egui::pos2(area.center().x, area.bottom() - size.y * 0.5 - 10.),
        size,
    );
    (rect, galley)
}

/// A short next-step hint along the bottom of the sheet area.
fn paint_hint(ui: &egui::Ui, rect: egui::Rect, galley: std::sync::Arc<egui::Galley>) {
    let painter = ui.painter();
    painter.rect_filled(
        rect,
        6,
        egui::Color32::from_rgba_unmultiplied(20, 30, 45, 230),
    );
    painter.galley(rect.min + egui::vec2(10., 5.), galley, egui::Color32::WHITE);
}
