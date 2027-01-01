use super::*;
use multicad_core::{
    document::{Document, EntityData},
    drawings::{DrawingView, SectionRange, SectionWindow, ViewEvaluation, ViewKind, ViewSource},
    references::ReferenceFrame,
};
use multicad_precision::PortableMath as _;

const VIEW_SNAP_POINTS: f64 = 7.;
pub(super) const SNAP_GUIDE_COLOR: egui::Color32 = egui::Color32::from_rgb(35, 122, 176);

#[derive(Clone, Copy, PartialEq)]
pub(super) struct ViewDrag {
    pub id: EntityId,
    pub delta_mm: [f64; 2],
    guides_mm: [Option<f64>; 2],
}

impl ViewDrag {
    pub(super) fn resolve(
        page: &Page,
        evaluation: Option<&drawings::DrawingEvaluation>,
        id: EntityId,
        delta_mm: [f64; 2],
        scale: f32,
    ) -> Option<Self> {
        let mut candidate = page.clone();
        let rounded = delta_mm.map(|v| (v * 10.).round() / 10.);
        let applied = drawings::move_view(&mut candidate, id, rounded).ok()?;
        let mut drag = Self {
            id,
            delta_mm: applied,
            guides_mm: [None; 2],
        };
        let moving = candidate.views.iter().find(|view| view.id == id)?;
        let Some(bounds) = drawings::view_paper_bounds(moving, evaluation) else {
            return Some(drag);
        };
        let projection = page
            .projections
            .iter()
            .find(|link| link.view == id)
            .and_then(|link| page.views.iter().find(|view| view.id == link.base))
            .and_then(|base| drawings::projection_axis(base, moving));
        let axes = [
            projection != Some(drawings::ProjectionAxis::Column),
            projection != Some(drawings::ProjectionAxis::Row),
        ];
        let references = page
            .views
            .iter()
            .filter(|view| {
                view.id != id
                    && !page
                        .projections
                        .iter()
                        .any(|link| link.base == id && link.view == view.id)
            })
            .filter_map(|view| drawings::view_paper_bounds(view, evaluation))
            .collect::<Vec<_>>();
        let layout = drawings::layout_page(page, 1, 1).ok()?;
        let snap = super::snapping::snap_view(
            bounds,
            axes,
            &references,
            layout.printable_mm,
            layout.paper_mm.map(|value| value * 0.5),
            VIEW_SNAP_POINTS / f64::from(scale),
        );
        if snap.guides_mm.iter().any(Option::is_some) {
            let correction = drawings::move_view(&mut candidate, id, snap.adjustment_mm).ok()?;
            for (axis, correction) in correction.into_iter().enumerate() {
                if (correction - snap.adjustment_mm[axis]).abs() <= 1e-8 {
                    drag.delta_mm[axis] += correction;
                    drag.guides_mm[axis] = snap.guides_mm[axis];
                }
            }
        }
        Some(drag)
    }

    pub(super) fn paint_guides(
        self,
        ui: &egui::Ui,
        paper: egui::Rect,
        scale: f32,
        accent: egui::Color32,
    ) {
        let stroke = egui::Stroke::new(1., accent);
        let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(paper));
        if let Some(mm) = self.guides_mm[0] {
            let x = paper.left() + mm as f32 * scale;
            painter.vline(x, paper.y_range(), stroke);
        }
        if let Some(mm) = self.guides_mm[1] {
            let y = paper.top() + mm as f32 * scale;
            painter.hline(paper.x_range(), y, stroke);
        }
    }
}

impl DrawingEditor {
    pub fn set_backend_factory(&mut self, factory: DrawingBackendFactory) {
        self.feed.set_factory(factory);
        self.preview_input = None;
    }
    pub fn has_backend_factory(&self) -> bool {
        self.feed.has_factory()
    }
    /// The selected page's native preview: `None` while it is pending or not
    /// yet scheduled, the number of ready views once shown, or its error.
    pub fn preview_outcome(&self, session: &Session) -> Option<Result<usize, String>> {
        if !self.preview_matches(session) || self.feed.pending() {
            return None;
        }
        if let Some(error) = &self.feed.error {
            return Some(Err(error.clone()));
        }
        self.feed.result.as_ref().map(|result| {
            Ok(result
                .views
                .values()
                .filter(|view| matches!(view, ViewEvaluation::Ready { .. }))
                .count())
        })
    }
    /// Preliminary extents are not a displayed, selectable or applicable
    /// drawing. Only the guided placement step may consume them.
    pub(super) fn preview_matches(&self, session: &Session) -> bool {
        self.feed.fit.is_none() && self.preview_request_matches(session)
    }
    pub(super) fn preview_request_matches(&self, session: &Session) -> bool {
        self.feed.fit == self.pending_fit()
            && self
                .preview_input
                .as_ref()
                .is_some_and(|(doc, rev, book, draft)| {
                    *doc == session.document().id()
                        && *rev == session.revision()
                        && *book == self.book
                        && draft == &self.draft
                })
    }
    pub(super) fn candidate_document(&self, session: &Session) -> Result<Document, String> {
        let (Some(id), Some(draft)) = (self.book, self.draft.as_ref()) else {
            return Ok(session.document().clone());
        };
        // A saved page already belongs to this validated document revision.
        // Keep its shared dependency order and content hash for the worker.
        if self.revision == Some(session.revision()) && !self.dirty() {
            return Ok(session.document().clone());
        }
        let mut book = drawings::read(session.document(), id).map_err(|e| e.to_string())?;
        let page = book
            .pages
            .iter_mut()
            .find(|p| p.id == draft.id)
            .ok_or("Drawing page is missing")?;
        *page = draft.clone();
        let edits =
            drawings::replace_edits(session.document(), id, &book).map_err(|e| e.to_string())?;
        session.document().edited(&edits).map_err(|e| e.to_string())
    }
    pub(super) fn tick_views(&mut self, ctx: &egui::Context, session: &Session) {
        let has_views = self.draft.as_ref().is_some_and(|p| !p.views.is_empty());
        if !has_views {
            self.feed.clear();
            self.preview_input = None;
            return;
        }
        if !self.preview_request_matches(session) {
            // Building the fitted snapshot of a large assembly between
            // press and release can outlast the click timeout. Let the
            // overlay consume the click first, then project its final anchor.
            if self.view_placement_active()
                && ctx.input(|i| i.pointer.primary_down() || i.pointer.primary_released())
            {
                ctx.request_repaint();
                return;
            }
            if self.validate_draft().is_err() {
                self.feed.clear();
                self.preview_input = None;
                return;
            }
            self.preview_input = Some((
                session.document().id(),
                session.revision(),
                self.book,
                self.draft.clone(),
            ));
            let fit = self.pending_fit();
            match self.candidate_document(session).and_then(|document| {
                self.feed.schedule_page(
                    document,
                    session.revision(),
                    ctx.input(|i| i.time),
                    self.draft.as_ref().expect("page with views").id,
                    fit,
                )
            }) {
                Ok(()) => {}
                Err(error) => {
                    self.feed.clear();
                    self.feed.fit = fit;
                    self.feed.error = Some(error);
                }
            }
        }
        if self.feed.tick(ctx.input(|i| i.time)) {
            ctx.request_repaint();
        }
        self.remember_shown(session);
        if self.feed.pending() {
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
        }
    }
    pub(super) fn changed_views_ready(&self, session: &Session) -> bool {
        let Some(draft) = &self.draft else {
            return true;
        };
        // Moving views changes no generated geometry. Turning weld symbols
        // on needs a fresh result for that view, but hiding them does not.
        let same_views = self
            .original
            .as_ref()
            .is_some_and(|page| unplaced(&page.views) == unplaced(&draft.views));
        let needs_preview = |view: &&DrawingView| {
            !same_views
                || self
                    .original
                    .as_ref()
                    .and_then(|p| p.view_poses.get(&view.id))
                    != draft.view_poses.get(&view.id)
                || (draft.weld_symbol_views.contains(&view.id)
                    && self
                        .original
                        .as_ref()
                        .is_none_or(|page| !page.weld_symbol_views.contains(&view.id)))
        };
        let mut changed = draft.views.iter().filter(needs_preview).peekable();
        changed.peek().is_none()
            || (self.preview_matches(session)
                && self.feed.result.as_ref().is_some_and(|result| {
                    changed.all(|view| {
                        matches!(
                            result.views.get(&view.id),
                            Some(ViewEvaluation::Ready { .. })
                        )
                    })
                }))
    }
    /// Draw the current result, or keep the same view geometry while a
    /// sheet position or weld visibility change is being evaluated.
    pub(super) fn shown_evaluation(
        &self,
        session: &Session,
    ) -> Option<std::sync::Arc<drawings::DrawingEvaluation>> {
        if self.preview_matches(session)
            && let Some(result) = &self.feed.result
        {
            return Some(result.clone());
        }
        let (page, revision, result) = self.last_shown.as_ref()?;
        let draft = self.draft.as_ref()?;
        (*revision == session.revision()
            && result.stamp.document == session.document().id()
            && page.id == draft.id
            && page.settings.panel_grain == draft.settings.panel_grain
            && page.part_filters == draft.part_filters
            && page.view_poses == draft.view_poses
            && unplaced(&page.views) == unplaced(&draft.views))
        .then(|| result.clone())
    }
    fn remember_shown(&mut self, session: &Session) {
        if !self.preview_matches(session) {
            return;
        }
        let (Some(result), Some(draft)) = (&self.feed.result, &self.draft) else {
            return;
        };
        if self
            .last_shown
            .as_ref()
            .is_some_and(|(page, revision, shown)| {
                std::sync::Arc::ptr_eq(shown, result)
                    && *revision == session.revision()
                    && page == draft
            })
        {
            return;
        }
        self.last_shown = Some((draft.clone(), session.revision(), result.clone()));
    }
    /// Finish dragging a placed view by `delta_mm`. A move of a saved page is
    /// applied at once as one undoable edit; inside a pending draft it joins
    /// the draft for Apply.
    pub(super) fn finish_view_drag(
        &mut self,
        session: &mut Session,
        id: EntityId,
        delta_mm: [f64; 2],
    ) -> Result<(), String> {
        let saved = !self.dirty() && self.revision == Some(session.revision());
        let page = self.draft.as_mut().ok_or("Select a page")?;
        let applied = drawings::move_view(page, id, delta_mm).map_err(|e| e.to_string())?;
        self.selected_view = Some(id);
        if applied == [0.; 2] || !saved {
            return Ok(());
        }
        // The preview still shows these views; keep it across our own edit.
        let shown = self.shown_evaluation(session).is_some();
        self.invoke(session, DrawingTool::Apply, Channel::Ui)?;
        if shown && let Some((_, revision, _)) = &mut self.last_shown {
            *revision = session.revision();
        }
        self.notice = Some(format!(
            "View moved · revision {} · Undo restores its position",
            session.revision()
        ));
        Ok(())
    }
    /// Edit the page now: a saved page is applied at once as one undoable
    /// edit; inside a pending draft the change joins the draft for Apply.
    pub(super) fn edit_page_now(
        &mut self,
        session: &mut Session,
        notice: String,
        edit: impl FnOnce(&Document, &mut Page) -> Result<(), String>,
    ) -> Result<(), String> {
        let saved = !self.dirty() && self.revision == Some(session.revision());
        let page = self.draft.as_mut().ok_or("Select a page")?;
        edit(session.document(), page)?;
        if saved && self.dirty() {
            self.invoke(session, DrawingTool::Apply, Channel::Ui)?;
            self.notice = Some(notice);
        }
        Ok(())
    }
    /// Show or hide one part in a view (CAD-438).
    pub fn set_part_shown(
        &mut self,
        session: &mut Session,
        view: EntityId,
        part: EntityId,
        shown: bool,
    ) -> Result<(), String> {
        let name = session
            .document()
            .get(part)
            .map_or_else(|| "Part".to_owned(), |e| e.name.clone());
        self.selected_view = Some(view);
        self.edit_page_now(
            session,
            format!(
                "{name} {} in this view · Undo restores it",
                if shown { "shown" } else { "hidden" }
            ),
            |document, page| {
                page.set_part_shown(document, view, part, shown)
                    .map_err(|e| e.to_string())
            },
        )
    }
    /// Replace a view's include and exclude tags (CAD-438).
    pub fn set_view_tag_filter(
        &mut self,
        session: &mut Session,
        view: EntityId,
        include: std::collections::BTreeSet<String>,
        exclude: std::collections::BTreeSet<String>,
    ) -> Result<(), String> {
        self.selected_view = Some(view);
        self.edit_page_now(
            session,
            "View tag filter applied · Undo restores it".into(),
            |_, page| {
                page.set_tag_filter(view, include, exclude)
                    .map_err(|e| e.to_string())
            },
        )
    }
    /// Which parts the selected view shows, and its tag filter.
    pub(super) fn view_parts_inspector(
        &mut self,
        ui: &mut egui::Ui,
        session: &mut Session,
        id: EntityId,
    ) {
        let Some(page) = self.draft.as_ref() else {
            return;
        };
        let Some(view) = page.views.iter().find(|v| v.id == id) else {
            return;
        };
        let document = session.document();
        let ViewSource::Model { entities } = &view.source else {
            return;
        };
        let parts = drawings::view_parts(document, view);
        let filter = page.part_filter(id).cloned().unwrap_or_default();
        let shown = parts.iter().filter(|p| filter.shows(document, **p)).count();
        let mut tags = std::collections::BTreeSet::new();
        for part in &parts {
            if let Some(EntityData::Part { tags: t, .. }) = document.get(*part).map(|e| &e.data) {
                tags.extend(t.iter().cloned());
            }
        }
        ui.label(if filter.is_empty() {
            crate::localization::localized_format!("All {} parts", "Alle {} Teile", parts.len())
        } else {
            crate::localization::localized_format!(
                "{} of {} parts",
                "{} von {} Teilen",
                shown,
                parts.len()
            )
        });
        let editable = !self.dirty();
        let mut part_change = None;
        for node in super::view_parts::tree(document, entities) {
            if let Some(change) = node.show(ui, document, &filter, editable) {
                part_change = Some(change);
            }
        }
        let mut change = None;
        if !tags.is_empty() {
            for (title, include) in [("Only parts tagged", true), ("Hide parts tagged", false)] {
                ui.label(title);
                ui.horizontal_wrapped(|ui| {
                    for tag in &tags {
                        let set = if include {
                            &filter.include_tags
                        } else {
                            &filter.exclude_tags
                        };
                        let on = set.contains(tag);
                        if ui
                            .add_enabled(editable, egui::Button::selectable(on, tag))
                            .on_hover_text(if include {
                                "Show only parts with one of the chosen tags"
                            } else {
                                "Hide parts with this tag"
                            })
                            .clicked()
                        {
                            let (mut inc, mut exc) =
                                (filter.include_tags.clone(), filter.exclude_tags.clone());
                            let target = if include { &mut inc } else { &mut exc };
                            if on {
                                target.remove(tag);
                            } else {
                                target.insert(tag.clone());
                                // A tag is either required or excluded.
                                if include {
                                    exc.remove(tag);
                                } else {
                                    inc.remove(tag);
                                }
                            }
                            change = Some((inc, exc));
                        }
                    }
                });
            }
        }
        if !filter.is_empty()
            && super::inspector::action(ui, "Show everything", editable)
                .on_hover_text(crate::localization::text(
                    "Clear the tag filter and part toggles of this view",
                ))
                .clicked()
            && let Err(error) = self.edit_page_now(
                session,
                "View shows everything · Undo restores the filter".into(),
                |_, page| {
                    page.part_filters.retain(|f| f.view != id);
                    Ok(())
                },
            )
        {
            self.error = Some(error);
        }
        if let Some((include, exclude)) = change
            && let Err(error) = self.set_view_tag_filter(session, id, include, exclude)
        {
            self.error = Some(error);
        }
        if let Some((part, visible)) = part_change
            && let Err(error) = self.set_part_shown(session, id, part, visible)
        {
            self.error = Some(error);
        }
    }
    pub(super) fn add_view(&mut self, kind: ViewKind) -> Result<(), String> {
        let page = self.draft.as_mut().ok_or("Add a page first")?;
        let id = EntityId::new();
        page.views.push(DrawingView {
            id,
            name: format!("View {}", page.views.len() + 1),
            source: ViewSource::Model { entities: vec![] },
            frame: ReferenceFrame {
                origin_mm: [0.; 3],
                u: [1., 0., 0.],
                v: [0., 1., 0.],
            },
            kind,
            position_mm: [
                page.settings.dimensions()[0] * 0.5,
                page.settings.dimensions()[1] * 0.4,
            ],
            scale: page.settings.scale,
            hidden_lines: false,
            tangent_edges: false,
            paper_chord_tolerance_mm: 0.01,
            guide: None,
            equipment_categories: None,
        });
        self.selected_view = Some(id);
        Ok(())
    }
    pub(crate) fn detail_source(&self) -> Result<&DrawingView, &'static str> {
        let page = self.draft.as_ref().ok_or("Add a page first")?;
        if !self.has_backend_factory() {
            return Err("Native drawing provider is unavailable");
        }
        if self.view_placement.is_some() || self.view_pick.is_some() || self.placing() {
            return Err("Finish or cancel the current sheet placement first");
        }
        page.views
            .iter()
            .find(|view| {
                Some(view.id) == self.selected_view
                    && view.kind == ViewKind::Projection
                    && matches!(&view.source, ViewSource::Model { entities } if !entities.is_empty())
            })
            .ok_or("Select a model view on the sheet first")
    }
    pub(super) fn add_detail_view(&mut self, session: &Session) -> Result<(), String> {
        let source = self.detail_source()?.clone();
        // Start on a nearby visible edge so the circle shows geometry even when
        // the middle of the model projection is empty.
        let center_mm = self
            .shown_evaluation(session)
            .and_then(|evaluation| {
                let ViewEvaluation::Ready { vectors, .. } = evaluation.views.get(&source.id)?
                else {
                    return None;
                };
                vectors
                    .iter()
                    .filter(|vector| vector.role == drawings::VectorRole::Visible)
                    .flat_map(|vector| vector.preview_mm.windows(2))
                    .map(|pair| [0, 1].map(|i| f64::midpoint(pair[0][i], pair[1][i])))
                    .filter(|point| point.iter().all(|coordinate| coordinate.abs() <= 1e7))
                    .min_by(|a, b| {
                        a[0].portable_hypot(a[1])
                            .total_cmp(&b[0].portable_hypot(b[1]))
                    })
            })
            .unwrap_or([0.; 2]);
        let page = self.draft.as_mut().ok_or("Add a page first")?;
        let id = EntityId::new();
        let [width, height] = page.settings.dimensions();
        let side = if source.position_mm[0] < width * 0.5 {
            0.75
        } else {
            0.25
        };
        let radius_mm = (20. / drawings::scale_factor(source.scale)).clamp(0.001, 1e7);
        let mut scale = source.scale;
        if scale.denominator.is_multiple_of(2) {
            scale.denominator /= 2;
        } else if let Some(n) = scale.numerator.checked_mul(2) {
            scale.numerator = n;
        }
        if let Some(mut filter) = page.part_filter(source.id).cloned() {
            filter.view = id;
            page.part_filters.push(filter);
        }
        if let Some(&pose) = page.view_poses.get(&source.id) {
            page.view_poses.insert(id, pose);
        }
        page.views.push(DrawingView {
            id,
            name: format!(
                "{} {}",
                crate::localization::text("Detail view"),
                page.views.len() + 1
            ),
            kind: ViewKind::Detail {
                center_mm,
                radius_mm,
                window: Some(drawings::DetailWindow::from_view(&source)),
            },
            scale,
            position_mm: [width * side, height * 0.4],
            guide: None,
            ..source
        });
        self.selected_view = Some(id);
        self.error = None;
        Ok(())
    }
    /// Pick a section line on a projection or a crop on a linked detail.
    pub(super) fn begin_view_pick(&mut self, parent: EntityId) -> Result<(), String> {
        let page = self.draft.as_ref().ok_or("Add a page first")?;
        match page.views.iter().find(|v| v.id == parent).map(|v| v.kind) {
            Some(
                ViewKind::Projection
                | ViewKind::Detail {
                    window:
                        Some(drawings::DetailWindow {
                            parent: Some(_), ..
                        }),
                    ..
                },
            ) => {
                self.view_pick = Some((parent, None));
                Ok(())
            }
            Some(_) => Err("Pick section lines in a projection view".into()),
            None => Err("The parent view is missing".into()),
        }
    }
    pub(super) fn cancel_view_pick(&mut self) {
        self.view_pick = None;
    }
    /// The second paper point completes a detail window or a section line.
    pub(super) fn pick_view_point(&mut self, paper_mm: [f64; 2]) -> Result<(), String> {
        let Some((parent_id, first)) = self.view_pick else {
            return Ok(());
        };
        let Some(first) = first else {
            self.view_pick = Some((parent_id, Some(paper_mm)));
            return Ok(());
        };
        self.view_pick = None;
        let page = self.draft.as_mut().ok_or("Add a page first")?;
        let parent = page
            .views
            .iter()
            .find(|v| v.id == parent_id)
            .ok_or("The parent view is missing")?
            .clone();
        if let ViewKind::Detail {
            window: Some(w), ..
        } = parent.kind
        {
            let base = page
                .views
                .iter()
                .find(|v| Some(v.id) == w.parent)
                .ok_or("The source view is missing")?;
            let a = base.model_point(first);
            let b = base.model_point(paper_mm);
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let (center_mm, radius_mm, half_height_mm) = if w.half_height_mm.is_some() {
                (
                    [a[0].midpoint(b[0]), a[1].midpoint(b[1])],
                    dx.abs() / 2.,
                    Some(dy.abs() / 2.),
                )
            } else {
                (a, dx.portable_hypot(dy), None)
            };
            let kind = ViewKind::Detail {
                center_mm,
                radius_mm,
                window: Some(drawings::DetailWindow {
                    half_height_mm,
                    frame: base.frame,
                    ..w
                }),
            };
            let mut changed = parent;
            changed.kind = kind;
            changed.validate().map_err(|e| e.to_string())?;
            page.views
                .iter_mut()
                .find(|v| v.id == parent_id)
                .expect("selected detail")
                .kind = kind;
            return Ok(());
        }
        let (frame, window) = drawings::section_from_line(
            &parent,
            parent.model_point(first),
            parent.model_point(paper_mm),
        )
        .ok_or("Pick two distinct points for the section line")?;
        let id = EntityId::new();
        let letter = page
            .views
            .iter()
            .filter(|v| matches!(v.kind, ViewKind::Section { .. }))
            .count();
        let letter = char::from(b'A' + (letter % 26) as u8);
        let [w, _] = page.settings.dimensions();
        page.views.push(DrawingView {
            id,
            name: format!("Section {letter}-{letter}"),
            frame,
            kind: ViewKind::Section {
                offset_mm: 0.,
                range: SectionRange::Unlimited,
                window,
            },
            position_mm: [
                (parent.position_mm[0] + w * 0.35).min(w * 0.85),
                parent.position_mm[1],
            ],
            ..parent
        });
        if let Some(&pose) = page.view_poses.get(&parent_id) {
            page.view_poses.insert(id, pose);
        }
        self.selected_view = Some(id);
        Ok(())
    }
    pub(super) fn fit_view(&mut self, id: EntityId, session: &Session) -> Result<(), String> {
        if !self.preview_matches(session) {
            return Err("Wait for the current native drawing preview".into());
        }
        let result = self
            .feed
            .result
            .as_ref()
            .ok_or("Wait for the current native drawing preview")?;
        let Some(ViewEvaluation::Ready { vectors, .. }) = result.views.get(&id) else {
            return Err("Resolve this view before fitting it".into());
        };
        let mut min = [f64::INFINITY; 2];
        let mut max = [f64::NEG_INFINITY; 2];
        for p in vectors.iter().flat_map(|v| &v.preview_mm) {
            for i in 0..2 {
                min[i] = min[i].min(p[i]);
                max[i] = max[i].max(p[i]);
            }
        }
        let page = self.draft.as_mut().ok_or("Select a page")?;
        let layout = drawings::layout_page(page, 1, 1).map_err(|e| e.to_string())?;
        let view = page
            .views
            .iter_mut()
            .find(|v| v.id == id)
            .ok_or("View is missing")?;
        let fit = drawings::fit_view(view, &layout, min, max, self.fit_mode)?;
        if matches!(
            view.kind,
            ViewKind::Detail {
                window: Some(_),
                ..
            }
        ) {
            view.scale = fit.scale;
            view.position_mm = fit.position_mm;
            return Ok(());
        }
        let center = fit.center_mm;
        for i in 0..3 {
            view.frame.origin_mm[i] += view.frame.u[i] * center[0] + view.frame.v[i] * center[1];
        }
        if let ViewKind::Detail { center_mm, .. } = &mut view.kind {
            center_mm[0] -= center[0];
            center_mm[1] -= center[1];
        }
        view.scale = fit.scale;
        view.position_mm = fit.position_mm;
        Ok(())
    }
    pub(super) fn views_inspector(&mut self, ui: &mut egui::Ui, session: &mut Session) {
        use crate::{controls, localization::text};

        let Some(id) = self.selected_view else {
            return;
        };
        let Some(page) = self.draft.as_mut() else {
            return;
        };
        let page_id = page.id;
        let Some(view) = page.views.iter_mut().find(|view| view.id == id) else {
            self.selected_view = None;
            return;
        };
        let picking = self.view_pick.is_some_and(|(parent, _)| parent == id);
        let mut show_welds = page.weld_symbol_views.contains(&id);
        let (fit, pick, remove, welds_changed) = ui
            .push_id((page_id, id), |ui| {
                super::inspector::page_text(ui, "View name", &mut view.name, false);
                view_orientation(ui, view);
                let mut pick = None;
                if matches!(view.kind, ViewKind::Detail { .. }) {
                    pick = view_kind_controls(ui, view, picking);
                }
                if matches!(view.source, ViewSource::Model { .. }) {
                    view_pose(ui, session.document(), id, &mut page.view_poses);
                }
                controls::form_section(ui, "Scale and position", None);
                let fit = view_layout(ui, view, &mut self.fit_mode);

                controls::form_section(ui, "Visible edges", None);
                let welds_changed = matches!(view.source, ViewSource::Model { .. })
                    && ui
                        .checkbox(&mut show_welds, text("Weld symbols"))
                        .on_hover_text(text(
                            "Show symbols and sequence numbers from model welds in this view",
                        ))
                        .changed();
                let mut references = page.reference_image_views.contains(&id);
                if ui
                    .checkbox(&mut references, text("Show reference images"))
                    .changed()
                {
                    if references {
                        page.reference_image_views.insert(id);
                    } else {
                        page.reference_image_views.remove(&id);
                    }
                }
                view_display(ui, view);

                if !matches!(view.kind, ViewKind::Detail { .. }) {
                    pick = view_kind_controls(ui, view, picking);
                }
                controls::inspector_collapsing_open(
                    ui,
                    "view-sources",
                    text("Model sources"),
                    false,
                    |ui| {
                        view_sources(ui, view, session.document());
                    },
                );
                controls::inspector_collapsing_open(
                    ui,
                    "view-advanced",
                    text("Custom frame and scale"),
                    false,
                    |ui| {
                        custom_view_frame(ui, view);
                    },
                );
                ui.small(crate::localization::localized_format!(
                    "Printed as \"{}\"",
                    "Wird als „{}“ gedruckt",
                    drawings::caption_text(view)
                ));
                let remove = super::inspector::action(ui, "Remove view", true).clicked();
                (fit, pick, remove, welds_changed)
            })
            .inner;
        if welds_changed && let Err(error) = page.set_weld_symbols(id, show_welds) {
            self.error = Some(error.to_string());
        }
        if remove {
            self.view_pick = None;
            drawings::remove_view(page, id);
            self.selected_view = page.views.first().map(|v| v.id);
        }
        // Projected views follow their base's scale and shared axis.
        drawings::align_projections(page);
        if fit && let Err(error) = self.fit_view(id, session) {
            self.error = Some(error);
        }
        match pick {
            Some(true) => {
                if let Err(error) = self.begin_view_pick(id) {
                    self.error = Some(error);
                }
            }
            Some(false) => self.cancel_view_pick(),
            None => {}
        }

        self.page_actions(ui, session);
    }

    pub(super) fn page_actions(&mut self, ui: &mut egui::Ui, session: &mut Session) {
        // Nothing pending: no Apply or Discard to offer.
        if !self.dirty() {
            return;
        }
        use crate::inspector_actions::{self, Button, Owner};
        inspector_actions::footer_instruction(
            ui,
            Owner::DrawingPage,
            "Unapplied page edits. Apply is one undoable edit.",
        );
        let clicks = inspector_actions::row(
            ui,
            Owner::DrawingPage,
            None,
            Button::new(
                "Apply page",
                self.enabled(DrawingTool::Apply, session),
                "Commit the whole page draft as one undoable source edit",
            ),
            Button::new(
                "Discard edits",
                true,
                "Restore the saved page source and cancel pending edits",
            ),
        );
        let action = if clicks.cancel {
            Some(DrawingTool::Discard)
        } else if clicks.apply {
            Some(DrawingTool::Apply)
        } else {
            None
        };
        if let Some(tool) = action
            && let Err(error) = self.invoke(session, tool, Channel::Ui)
        {
            self.error = Some(error);
        }
    }
}

fn view_pose(
    ui: &mut egui::Ui,
    document: &Document,
    view: EntityId,
    poses: &mut std::collections::BTreeMap<EntityId, EntityId>,
) {
    use crate::{controls, localization::text};
    let mut choices: Vec<_> = document
        .entities()
        .filter(|entity| {
            matches!(&entity.data, EntityData::Extension { definition, .. }
            if definition.type_id == multicad_core::model::NAMED_POSE_TYPE)
        })
        .collect();
    let current = poses.get(&view).copied();
    if choices.is_empty() && current.is_none() {
        return;
    }
    choices.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
    let default = text("Current model position");
    let selected = match current {
        None => default,
        Some(id) => document
            .get(id)
            .map_or_else(|| text("Missing saved pose"), |e| e.name.as_str()),
    };
    let caption = ui.label(text("Saved pose"));
    let mut next = current;
    controls::inspector_combo(ui, "view-pose")
        .selected_text(selected)
        .show_ui(ui, |ui| {
            ui.selectable_value(&mut next, None, default);
            for entry in choices {
                ui.selectable_value(&mut next, Some(entry.id), &entry.name);
            }
        })
        .response
        .labelled_by(caption.id)
        .on_hover_text(text(
            "Show this view in a saved pose without moving the model",
        ));
    if next != current {
        if let Some(pose) = next {
            poses.insert(view, pose);
        } else {
            poses.remove(&view);
        }
    }
}

fn view_orientation(ui: &mut egui::Ui, view: &mut DrawingView) {
    use crate::{controls, localization::text};
    let directions = [
        ("Top (+Z)", [1., 0., 0.], [0., 1., 0.]),
        ("Bottom (−Z)", [-1., 0., 0.], [0., 1., 0.]),
        ("Front (−Y)", [1., 0., 0.], [0., 0., 1.]),
        ("Back (+Y)", [-1., 0., 0.], [0., 0., 1.]),
        ("Right (+X)", [0., 1., 0.], [0., 0., 1.]),
        ("Left (−X)", [0., -1., 0.], [0., 0., 1.]),
        (
            "Isometric",
            [2f64.sqrt().recip(), -2f64.sqrt().recip(), 0.],
            [6f64.sqrt().recip(), 6f64.sqrt().recip(), 2. / 6f64.sqrt()],
        ),
    ];
    let current = directions
        .iter()
        .find(|(_, u, v)| {
            u.iter()
                .chain(v)
                .zip(view.frame.u.into_iter().chain(view.frame.v))
                .all(|(expected, coordinate)| (*expected - coordinate).abs() < 1e-8)
        })
        .map_or("Custom direction", |(name, _, _)| *name);
    let caption = ui.label(text("Orientation"));
    controls::inspector_combo(ui, "view-direction")
        .selected_text(text(current))
        .show_ui(ui, |ui| {
            for (label, u, v) in directions {
                if ui.selectable_label(label == current, text(label)).clicked() {
                    view.frame.u = u;
                    view.frame.v = v;
                }
            }
        })
        .response
        .labelled_by(caption.id);
}

fn view_layout(
    ui: &mut egui::Ui,
    view: &mut DrawingView,
    fit_mode: &mut drawings::FitMode,
) -> bool {
    use crate::{localization::text, numeric_field::NumericField};
    let caption = ui.label(text("View scale (paper : model)"));
    crate::controls::inspector_combo(ui, "view-standard-scale")
        .selected_text(crate::localization::localized_format!(
            "Scale {}",
            "{} skalieren",
            drawings::scale_text(view.scale)
        ))
        .show_ui(ui, |ui| {
            for scale in drawings::standard_scales() {
                if ui
                    .selectable_label(view.scale == scale, drawings::scale_text(scale))
                    .on_hover_text(crate::localization::text(
                        "Use this standard drawing scale; geometry stays exact",
                    ))
                    .clicked()
                {
                    view.scale = scale;
                    ui.close();
                }
            }
        })
        .response
        .labelled_by(caption.id);

    ui.columns(2, |columns| {
        for (ui, (label, coordinate)) in columns.iter_mut().zip(
            ["Paper X", "Paper Y"]
                .into_iter()
                .zip(&mut view.position_mm),
        ) {
            NumericField::new(text(label), "mm")
                .id(ui.make_persistent_id(label))
                .help("View anchor measured from the page's top left")
                .error_in_tooltip()
                .value(ui, coordinate, f64::MIN..=f64::MAX);
        }
    });
    crate::controls::inspector_combo(ui, "view-fit-mode")
        .selected_text(fit_mode.label())
        .show_ui(ui, |ui| {
            for mode in drawings::FitMode::ALL {
                ui.selectable_value(fit_mode, mode, mode.label())
                    .on_hover_text(match mode {
                        drawings::FitMode::Standard => "Largest standard scale that fits; small parts are enlarged (2:1 … 100:1)",
                        drawings::FitMode::Exact => "Tightest whole-number ratio that fits",
                        drawings::FitMode::KeepScale => "Retain the current scale, e.g. 1:1, and only center the view",
                    });
            }
        });
    super::inspector::action(ui, "Fit view to page", true)
        .on_hover_text(text(
            "Center this view in the free paper beside the title block and choose its scale",
        ))
        .clicked()
}

fn view_display(ui: &mut egui::Ui, view: &mut DrawingView) {
    ui.checkbox(
        &mut view.hidden_lines,
        crate::localization::text("Show hidden edges"),
    )
    .on_hover_text(crate::localization::text(
        "Generate native occluded edges and display them dashed",
    ));
    ui.checkbox(
        &mut view.tangent_edges,
        crate::localization::text("Show tangent edges"),
    )
    .on_hover_text(crate::localization::text(
        "Include smooth edges between adjacent surfaces",
    ));
    if view.kind == ViewKind::Projection && view.frame.normal()[2] > 1. - 1e-8 {
        ui.collapsing("Equipment plan categories", |ui| {
            use multicad_core::equipment::Category;
            for category in Category::ALL {
                let mut visible = view
                    .equipment_categories
                    .as_ref()
                    .is_none_or(|set| set.contains(&category));
                if ui.checkbox(&mut visible, category.label()).changed() {
                    let set = view
                        .equipment_categories
                        .get_or_insert_with(|| Category::ALL.into_iter().collect());
                    if visible {
                        set.insert(category);
                    } else {
                        set.remove(&category);
                    }
                }
            }
            ui.small(crate::localization::text(
                "ToskCAD generic v1 symbols; equipment footprints retain model scale.",
            ));
        });
    }
}

fn view_kind_controls(ui: &mut egui::Ui, view: &mut DrawingView, picking: bool) -> Option<bool> {
    let mut pick = None;
    match &mut view.kind {
        ViewKind::Projection => {
            pick = if picking {
                ui.small(crate::localization::text(
                    "Click the start, then the end of the section line on the page.",
                ));
                super::inspector::action(ui, "Cancel section line", true)
                    .on_hover_text(crate::localization::text(
                        "Stop picking without adding a section",
                    ))
                    .clicked()
                    .then_some(false)
            } else {
                super::inspector::action(ui, "Pick section line", true)
                        .on_hover_text(crate::localization::text("Click two points in this view to add a finite section through them; it looks toward the left of the picked direction"))
                        .clicked()
                        .then_some(true)
            };
        }
        ViewKind::Section {
            offset_mm,
            range,
            window,
        } => section_controls(ui, offset_mm, range, window),
        ViewKind::Detail {
            center_mm,
            radius_mm,
            window,
        } => {
            use crate::{localization::text, numeric_field::NumericField};
            crate::controls::form_section(ui, "Source window", None);
            let mut rect = window.is_some_and(|w| w.half_height_mm.is_some());
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(&mut rect, false, text("Circle"));
                ui.selectable_value(&mut rect, true, text("Rectangle"));
            });
            if rect && window.is_none() {
                *window = Some(drawings::DetailWindow {
                    parent: None,
                    frame: view.frame,
                    half_height_mm: None,
                    depth_mm: 0.,
                    connectors: false,
                });
            }
            if let Some(w) = window {
                w.half_height_mm = rect.then(|| w.half_height_mm.unwrap_or(*radius_mm));
                if w.parent.is_some() {
                    let label = if picking {
                        "Cancel window pick"
                    } else {
                        "Pick source window"
                    };
                    if super::inspector::action(ui, label, true).clicked() {
                        pick = Some(!picking);
                    }
                    if picking {
                        ui.small(text(if rect {
                            "Click opposite corners in the source view."
                        } else {
                            "Click the center and then the rim in the source view."
                        }));
                    }
                    ui.checkbox(&mut w.connectors, text("Dotted connectors"));
                }
            }
            ui.columns(2, |cols| {
                for (i, label) in ["Center X", "Center Y"].into_iter().enumerate() {
                    NumericField::new(text(label), "mm")
                        .id(cols[i].make_persistent_id(label))
                        .value(&mut cols[i], &mut center_mm[i], -1e7..=1e7);
                }
            });
            if let Some(h) = window.as_mut().and_then(|w| w.half_height_mm.as_mut()) {
                ui.columns(2, |cols| {
                    for (i, (label, half)) in [("Width", radius_mm), ("Height", h)]
                        .into_iter()
                        .enumerate()
                    {
                        let mut full = *half * 2.;
                        NumericField::new(text(label), "mm")
                            .id(cols[i].make_persistent_id(label))
                            .value(&mut cols[i], &mut full, 0.002..=2e7);
                        *half = full / 2.;
                    }
                });
            } else {
                NumericField::new(text("Radius"), "mm").value(ui, radius_mm, 0.001..=1e7);
            }
            if let Some(w) = window
                && (view.frame.u != w.frame.u || view.frame.v != w.frame.v)
            {
                NumericField::new(text("Focus depth"), "mm")
                    .help("Center the detail camera along the source viewing axis")
                    .value(ui, &mut w.depth_mm, -1e7..=1e7);
            }
        }
    };
    pick
}

fn view_sources(ui: &mut egui::Ui, view: &mut DrawingView, document: &Document) {
    use crate::localization::text;
    let ViewSource::Model { entities } = &mut view.source else {
        ui.label(text("This view uses a registered source producer."));
        return;
    };
    let consumed = multicad_core::model::consumed_boolean_tools(document);
    egui::ScrollArea::vertical()
        .id_salt("source-list")
        .max_height(150.)
        .show(ui, |ui| {
            for entity in document.entities().filter(|entity| {
                matches!(
                    entity.data,
                    EntityData::Part { .. }
                        | EntityData::Instance { .. }
                        | EntityData::Assembly { .. }
                        | EntityData::Group { .. }
                )
            }) {
                let mut selected = entities.contains(&entity.id);
                if !selected && consumed.contains(&entity.id) {
                    continue;
                }
                if ui
                    .checkbox(&mut selected, &entity.name)
                    .on_hover_text(text(
                        "Include this current model source independently of viewport visibility",
                    ))
                    .changed()
                {
                    if selected {
                        entities.push(entity.id);
                    } else {
                        entities.retain(|id| *id != entity.id);
                    }
                }
            }
        });
}

fn custom_view_frame(ui: &mut egui::Ui, view: &mut DrawingView) {
    custom_direction(ui, view);
    ui.label(crate::localization::text(
        "View origin X / Y / Z (model mm)",
    ));
    ui.push_id("drawing-view-origin", |ui| {
        ui.horizontal_wrapped(|ui| {
            for (axis, x) in view.frame.origin_mm.iter_mut().enumerate() {
                ui.push_id(axis, |ui| {
                    ui.add(egui::DragValue::new(x).speed(1.)).on_hover_text(
                        crate::localization::text("World-space origin of the projection frame"),
                    );
                });
            }
        });
    });

    ui.label(crate::localization::text("Custom view scale"));
    ui.horizontal_wrapped(|ui| {
        ui.add(egui::DragValue::new(&mut view.scale.numerator).range(1..=100000))
            .on_hover_text(crate::localization::text(
                "Independent view scale numerator",
            ));
        ui.label(":");
        ui.add(egui::DragValue::new(&mut view.scale.denominator).range(1..=100000))
            .on_hover_text(crate::localization::text(
                "Independent view scale denominator",
            ));
    });
}

/// An exterior elevation or projection along any direction: the camera looks
/// along `direction`, with world Z (or Y when looking vertically) kept up.
pub(super) fn frame_for_direction(direction: [f64; 3]) -> Option<([f64; 3], [f64; 3])> {
    let length = direction.iter().map(|v| v * v).sum::<f64>().sqrt();
    if !length.is_finite() || length < 1e-9 {
        return None;
    }
    let n = direction.map(|v| -v / length);
    let up = if n[2].abs() > 0.999 {
        [0., 1., 0.]
    } else {
        [0., 0., 1.]
    };
    let along = up[0] * n[0] + up[1] * n[1] + up[2] * n[2];
    let v = [
        up[0] - along * n[0],
        up[1] - along * n[1],
        up[2] - along * n[2],
    ];
    let norm = v.iter().map(|x| x * x).sum::<f64>().sqrt();
    let v = v.map(|x| x / norm);
    let u = [
        v[1] * n[2] - v[2] * n[1],
        v[2] * n[0] - v[0] * n[2],
        v[0] * n[1] - v[1] * n[0],
    ];
    Some((u, v))
}
fn custom_direction(ui: &mut egui::Ui, view: &mut DrawingView) {
    let id = ui.id().with(("view-look", view.id));
    let mut look = ui
        .data(|d| d.get_temp::<[f64; 3]>(id))
        .unwrap_or([0., 1., 0.]);
    ui.label(crate::localization::text("Custom look direction X / Y / Z"));
    ui.horizontal_wrapped(|ui| {
        for v in &mut look {
            ui.add(egui::DragValue::new(v).speed(0.05).range(-1.0..=1.0))
                .on_hover_text(crate::localization::text(
                    "Direction the camera looks along, in world coordinates",
                ));
        }
    });
    if super::inspector::action(ui, "Apply", true)
        .on_hover_text(crate::localization::text(
            "Orient this exterior view along the custom direction, world Z up",
        ))
        .clicked()
        && let Some((u, v)) = frame_for_direction(look)
    {
        view.frame.u = u;
        view.frame.v = v;
    }
    ui.data_mut(|d| d.insert_temp(id, look));
}
fn section_controls(
    ui: &mut egui::Ui,
    offset_mm: &mut f64,
    range: &mut SectionRange,
    window: &mut SectionWindow,
) {
    ui.label(crate::localization::text("Section offset (model mm)"));
    ui.add(egui::DragValue::new(offset_mm).speed(1.))
        .on_hover_text(crate::localization::text(
            "Cut plane position along the view normal from the view origin",
        ));
    ui.label(crate::localization::text("Shown behind the cut"));
    let label = match range {
        SectionRange::Unlimited => "Everything behind",
        SectionRange::Depth { .. } => "Finite depth",
        SectionRange::SectionOnly => "Section only",
    };
    crate::controls::inspector_combo(ui, "section-range")
        .selected_text(label)
        .show_ui(ui, |ui| {
            if ui
                .selectable_label(
                    matches!(range, SectionRange::Unlimited),
                    "Everything behind",
                )
                .on_hover_text(crate::localization::text(
                    "Show all retained material behind the cut plane",
                ))
                .clicked()
            {
                *range = SectionRange::Unlimited;
            }
            if ui
                .selectable_label(matches!(range, SectionRange::Depth { .. }), "Finite depth")
                .on_hover_text(crate::localization::text(
                    "Show uncut geometry only within a depth behind the cut; clip at the far limit",
                ))
                .clicked()
                && !matches!(range, SectionRange::Depth { .. })
            {
                *range = SectionRange::Depth { depth_mm: 100. };
            }
            if ui
                .selectable_label(matches!(range, SectionRange::SectionOnly), "Section only")
                .on_hover_text(crate::localization::text(
                    "Show only the exact plane intersection and its hatching",
                ))
                .clicked()
            {
                *range = SectionRange::SectionOnly;
            }
        });
    if let SectionRange::Depth { depth_mm } = range {
        ui.label(crate::localization::text(
            "View depth behind the cut (model mm)",
        ));
        ui.add(egui::DragValue::new(depth_mm).speed(1.).range(0.001..=1e7))
            .on_hover_text(crate::localization::text(
                "Far limit of the viewing interval, measured from the cut plane",
            ));
    }
    for (axis, limits, hint) in [
        (
            "U (across)",
            &mut window.u_mm,
            "Limit the section line along the view's right axis",
        ),
        (
            "V (height)",
            &mut window.v_mm,
            "Limit the section along the view's up axis",
        ),
    ] {
        let mut limited = limits.is_some();
        if ui
            .checkbox(&mut limited, format!("Limit section {axis}"))
            .on_hover_text(hint)
            .changed()
        {
            *limits = limited.then_some([-50., 50.]);
        }
        if let Some([lo, hi]) = limits {
            ui.horizontal_wrapped(|ui| {
                ui.add(egui::DragValue::new(lo).speed(1.)).on_hover_text(
                    crate::localization::text("Window start from the view origin (model mm)"),
                );
                ui.label("…");
                ui.add(egui::DragValue::new(hi).speed(1.)).on_hover_text(
                    crate::localization::text("Window end from the view origin (model mm)"),
                );
            });
        }
    }
    ui.small(match range {
        SectionRange::Unlimited => "Cut faces are hatched; all material behind is drawn.".to_string(),
        SectionRange::Depth { depth_mm } => format!(
            "Cut faces are hatched; geometry within {depth_mm} mm behind is drawn and clipped at the far limit."
        ),
        SectionRange::SectionOnly => "Only the cut faces and their hatching are drawn.".into(),
    });
}

/// Views with their sheet anchors cleared: what generates their geometry.
fn unplaced(views: &[DrawingView]) -> Vec<DrawingView> {
    views
        .iter()
        .cloned()
        .map(|mut view| {
            view.position_mm = [0.; 2];
            view
        })
        .collect()
}

#[cfg(test)]
mod direction_tests {
    use super::frame_for_direction;
    #[test]
    fn custom_directions_give_right_handed_frames_with_world_up() {
        let near = |a: [f64; 3], b: [f64; 3]| {
            assert!(
                a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-12),
                "{a:?} != {b:?}"
            )
        };
        // Looking along +Y matches the Front (−Y) preset.
        let (u, v) = frame_for_direction([0., 1., 0.]).unwrap();
        near(u, [1., 0., 0.]);
        near(v, [0., 0., 1.]);
        // Looking straight down keeps +Y up, like the Top preset.
        let (u, v) = frame_for_direction([0., 0., -2.]).unwrap();
        near(u, [1., 0., 0.]);
        near(v, [0., 1., 0.]);
        // An oblique elevation stays orthonormal and looks along the input.
        let (u, v) = frame_for_direction([1., 1., -0.5]).unwrap();
        let n = [
            u[1] * v[2] - u[2] * v[1],
            u[2] * v[0] - u[0] * v[2],
            u[0] * v[1] - u[1] * v[0],
        ];
        let d = 1.5;
        near(n, [-1. / d, -1. / d, 0.5 / d]);
        assert!((u[0] * v[0] + u[1] * v[1] + u[2] * v[2]).abs() < 1e-12);
        assert!(frame_for_direction([0.; 3]).is_none());
    }
}
