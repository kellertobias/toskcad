//! Technical drawing books. Edits are additive unless an existing identity
//! is supplied. Native evaluation and fitting run off the document owner.
use super::{
    Request, SessionRequest, ToolResult, commit, compile_without_display, id, revision_guard,
    snapshot,
};
use crate::{
    error::ToolError,
    host::{Host, with},
};
use multicad_core::{
    document::{Document, EntityId, Mutation},
    drawings::{
        self, DrawingBook, DrawingView, Orientation, Page, PaperSize, Projection, Scale,
        ViewEvaluation, ViewKind, ViewSource,
    },
    references::ReferenceFrame,
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListDrawingsArgs {
    /// Book ID or unique exact name. Omit to inspect all drawing books.
    book: Option<String>,
}

/// Stable IDs win over human-readable labels. Do not silently choose the
/// first match when two sheets have the same title or a title is a number.
pub(super) fn selector(
    value: &str,
    kind: &str,
    mut matches: impl Iterator<Item = EntityId>,
) -> Result<EntityId, ToolError> {
    if let Ok(id) = EntityId::parse(value) {
        return Ok(id);
    }
    if value.trim().is_empty() {
        return Err(ToolError::invalid(format!("Empty {kind} selector")));
    }
    let selected = matches.next().ok_or_else(|| {
        ToolError::new(
            "not_found",
            format!("No {kind} matches '{value}'. Use list_drawings to see the available IDs."),
        )
    })?;
    if matches.next().is_some() {
        return Err(ToolError::invalid(format!(
            "Ambiguous {kind} '{value}'. Use its ID from list_drawings."
        )));
    }
    Ok(selected)
}

pub(super) fn book_id(document: &Document, value: &str) -> Result<EntityId, ToolError> {
    selector(
        value,
        "drawing",
        drawings::books(document).filter(|&id| document.get(id).is_some_and(|e| e.name == value)),
    )
}

pub(super) fn list_drawings(host: &dyn Host, _: &Request, args: ListDrawingsArgs) -> ToolResult {
    let (document, revision, _) = snapshot(host)?;
    let books = match args.book {
        Some(book) => vec![book_id(&document, &book)?],
        None => drawings::books(&document).collect(),
    };
    let mut result = vec![];
    for book in books {
        let entity = document
            .get(book)
            .ok_or_else(|| ToolError::not_found(book, "Drawing"))?;
        let source = drawings::read(&document, book)?;
        result.push(json!({"book":book, "name": entity.name, "pages":source.pages}));
    }
    Ok(json!({"revision":revision, "drawings":result}))
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DrawingArgs {
    expected_revision: u64,
    /// Existing book ID. Omit to create a named drawing.
    book: Option<String>,
    /// Required for creation. On an existing drawing, changes its name.
    name: Option<String>,
    /// Append pages or patch them by ID. All changes form one undo step.
    #[serde(default)]
    pages: Vec<PageArgs>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Paper {
    A0,
    A1,
    A2,
    A3,
    A4,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum PageOrientation {
    Landscape,
    Portrait,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Angle {
    FirstAngle,
    ThirdAngle,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct PageArgs {
    /// Page ID from list_drawings. Omit to append a sheet.
    id: Option<String>,
    number: Option<String>,
    /// New pages default to A4 landscape, first angle.
    paper: Option<Paper>,
    orientation: Option<PageOrientation>,
    projection: Option<Angle>,
    margin_mm: Option<f64>,
    /// Default scale for new views as [paper, model], e.g. [1, 50].
    scale: Option<[u32; 2]>,
    title_block: Option<bool>,
    app_logo: Option<bool>,
    panel_grain: Option<bool>,
    title: Option<String>,
    project: Option<String>,
    author: Option<String>,
    checker: Option<String>,
    /// Revision printed in the title block.
    revision: Option<String>,
    /// Part, instance or assembly IDs, or `"whole_model"`. Place linked front, top, right
    /// and isometric views at a common fitted scale on a sheet without views.
    /// Use instead of views and scale.
    standard_views: Option<Sources>,
    /// Add individual views or edit existing ones by ID.
    #[serde(default)]
    views: Vec<ViewArgs>,
}

#[derive(Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Direction {
    Front,
    Back,
    Top,
    Bottom,
    Left,
    Right,
    Isometric,
}

impl Direction {
    fn frame(self) -> (&'static str, ReferenceFrame) {
        let (name, u, v) = match self {
            Self::Front => ("Front", [1., 0., 0.], [0., 0., 1.]),
            Self::Back => ("Back", [-1., 0., 0.], [0., 0., 1.]),
            Self::Top => ("Top", [1., 0., 0.], [0., 1., 0.]),
            Self::Bottom => ("Bottom", [1., 0., 0.], [0., -1., 0.]),
            Self::Right => ("Right", [0., 1., 0.], [0., 0., 1.]),
            Self::Left => ("Left", [0., -1., 0.], [0., 0., 1.]),
            Self::Isometric => {
                let (a, b) = (2f64.sqrt().recip(), 6f64.sqrt().recip());
                ("Isometric", [a, -a, 0.], [b, b, 2. * b])
            }
        };
        (
            name,
            ReferenceFrame {
                origin_mm: [0.; 3],
                u,
                v,
            },
        )
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ViewArgs {
    /// Existing model view on this page. Omit to create a projection.
    id: Option<String>,
    name: Option<String>,
    /// Part, instance or assembly IDs, or `"whole_model"`. Required for new views.
    sources: Option<Sources>,
    /// Defaults to front on creation.
    direction: Option<Direction>,
    /// Cut at this signed distance along the viewing normal from the world
    /// origin. Retains the material behind the plane.
    section_offset_mm: Option<f64>,
    /// Center of a new view on paper, right and down from the top left.
    /// Required for multiple views. On edit moves the existing anchor.
    position_mm: Option<[f64; 2]>,
    /// [paper, model]. A single new view fits the printable area when
    /// neither view nor page scale is supplied in this request.
    scale: Option<[u32; 2]>,
    hidden_lines: Option<bool>,
    tangent_edges: Option<bool>,
    /// Saved pose ID, or "current" to follow the live model.
    pose: Option<String>,
}

fn scale([numerator, denominator]: [u32; 2]) -> Scale {
    Scale {
        numerator,
        denominator,
    }
}
#[derive(Deserialize, JsonSchema)]
#[serde(untagged)]
enum Sources {
    Selected(Vec<String>),
    Scope(SourceScope),
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum SourceScope {
    WholeModel,
}

impl Sources {
    fn resolve(self, document: &Document) -> Result<ViewSource, ToolError> {
        let entities = match self {
            Self::Selected(ids) => ids.iter().map(|s| id(s)).collect::<Result<_, _>>()?,
            Self::Scope(SourceScope::WholeModel) => drawings::whole_model(document),
        };
        if entities.is_empty() {
            return Err(ToolError::invalid(
                "Select a part, instance or assembly for the view",
            ));
        }
        Ok(ViewSource::Model { entities })
    }
}
fn new_view(page: &Page, source: ViewSource, direction: Direction) -> DrawingView {
    let (name, frame) = direction.frame();
    DrawingView {
        id: EntityId::new(),
        name: name.into(),
        source,
        frame,
        kind: ViewKind::Projection,
        position_mm: page.settings.dimensions().map(|x| x * 0.5),
        scale: page.settings.scale,
        hidden_lines: false,
        tangent_edges: false,
        paper_chord_tolerance_mm: 0.01,
        guide: None,
        equipment_categories: None,
    }
}

fn update<T>(field: &mut T, value: Option<T>) {
    if let Some(value) = value {
        *field = value;
    }
}

fn set_view(document: &Document, page: &mut Page, args: ViewArgs) -> Result<EntityId, ToolError> {
    let source = args.sources.map(|s| s.resolve(document)).transpose()?;
    let view = if let Some(key) = args.id {
        let key = id(&key)?;
        let view = page
            .views
            .iter_mut()
            .find(|v| v.id == key)
            .ok_or_else(|| ToolError::not_found(key, "View on this page"))?;
        if !matches!(view.source, ViewSource::Model { .. })
            || view.guide.is_some()
            || matches!(view.kind, ViewKind::Detail { .. })
        {
            return Err(ToolError::invalid(
                "Only independent model projections and sections can be edited here",
            ));
        }
        update(&mut view.source, source);
        if let Some(direction) = args.direction {
            view.frame = direction.frame().1;
        }
        view
    } else {
        let source = source.ok_or_else(|| ToolError::invalid("New views require sources"))?;
        page.views.push(new_view(
            page,
            source,
            args.direction.unwrap_or(Direction::Front),
        ));
        page.views.last_mut().expect("view just added")
    };
    if let Some(offset_mm) = args.section_offset_mm {
        // A pre-existing sheet may use an origin away from the world plane.
        view.frame.origin_mm = [0.; 3];
        if let ViewKind::Section {
            offset_mm: offset, ..
        } = &mut view.kind
        {
            *offset = offset_mm;
        } else {
            view.kind = ViewKind::Section {
                offset_mm,
                range: Default::default(),
                window: Default::default(),
            };
        }
    }
    update(&mut view.name, args.name);
    update(&mut view.position_mm, args.position_mm);
    update(&mut view.scale, args.scale.map(scale));
    update(&mut view.hidden_lines, args.hidden_lines);
    update(&mut view.tangent_edges, args.tangent_edges);
    if let Some(pose) = args.pose {
        if pose == "current" {
            page.view_poses.remove(&view.id);
        } else {
            page.view_poses.insert(view.id, id(&pose)?);
        }
    }
    Ok(view.id)
}

#[derive(Default)]
struct Placement {
    standard: bool,
    changed: BTreeSet<EntityId>,
    // New or reoriented views center their origin on the measured geometry.
    // The pair specifies whether to fit position and scale respectively.
    center: BTreeMap<EntityId, (bool, bool)>,
}

fn set_page(document: &Document, page: &mut Page, args: PageArgs) -> Result<Placement, ToolError> {
    update(&mut page.number, args.number);
    update(&mut page.info.title, args.title);
    update(&mut page.info.project, args.project);
    update(&mut page.info.author, args.author);
    update(&mut page.info.checker, args.checker);
    update(&mut page.info.revision, args.revision);
    let s = &mut page.settings;
    update(
        &mut s.paper,
        args.paper.map(|p| match p {
            Paper::A4 => PaperSize::A4,
            Paper::A3 => PaperSize::A3,
            Paper::A2 => PaperSize::A2,
            Paper::A1 => PaperSize::A1,
            Paper::A0 => PaperSize::A0,
        }),
    );
    update(
        &mut s.orientation,
        args.orientation.map(|o| match o {
            PageOrientation::Portrait => Orientation::Portrait,
            PageOrientation::Landscape => Orientation::Landscape,
        }),
    );
    update(
        &mut s.projection,
        args.projection.map(|p| match p {
            Angle::FirstAngle => Projection::FirstAngle,
            Angle::ThirdAngle => Projection::ThirdAngle,
        }),
    );
    update(&mut s.scale, args.scale.map(scale));
    update(&mut s.margin_mm, args.margin_mm);
    update(&mut s.title_block, args.title_block);
    update(&mut s.app_logo, args.app_logo);
    update(&mut s.panel_grain, args.panel_grain);
    let mut placement = Placement::default();
    if let Some(sources) = args.standard_views {
        if !args.views.is_empty() || !page.views.is_empty() || args.scale.is_some() {
            return Err(ToolError::invalid(
                "Use standard_views on an empty page and omit scale",
            ));
        }
        let source = sources.resolve(document)?;
        for direction in [
            Direction::Front,
            Direction::Top,
            Direction::Right,
            Direction::Isometric,
        ] {
            let view = new_view(page, source.clone(), direction);
            if matches!(direction, Direction::Top | Direction::Right) {
                page.projections.push(drawings::ProjectedView {
                    view: view.id,
                    base: page.views[0].id,
                });
            }
            placement.changed.insert(view.id);
            page.views.push(view);
        }
        placement.standard = true;
    }
    let single = page.views.is_empty() && args.views.len() == 1;
    for view in args.views {
        let new = view.id.is_none();
        let recenter = new
            || view.direction.is_some()
            || view.sources.is_some()
            || view.pose.is_some()
            || view.section_offset_mm.is_some();
        let auto_position = view.position_mm.is_none();
        if new && !single && auto_position {
            return Err(ToolError::invalid(
                "Supply position_mm for each new view when placing multiple views",
            ));
        }
        let auto_scale = single && view.scale.is_none() && args.scale.is_none();
        let key = set_view(document, page, view)?;
        if !placement.changed.insert(key) {
            return Err(ToolError::invalid("Edit each view only once per request"));
        }
        if recenter {
            placement
                .center
                .insert(key, (new && auto_position, auto_scale));
        }
    }
    drawings::align_projections(page);
    Ok(placement)
}

fn extent(
    evaluation: &drawings::DrawingEvaluation,
    key: EntityId,
) -> Result<[[f64; 2]; 2], ToolError> {
    let vectors = match evaluation.views.get(&key) {
        Some(ViewEvaluation::Ready { vectors, .. }) => vectors,
        Some(ViewEvaluation::Unresolved { message }) => {
            return Err(ToolError::new("unresolved_view", message).involving(key));
        }
        None => return Err(ToolError::not_found(key, "Evaluated drawing view")),
    };
    let mut min = [f64::INFINITY; 2];
    let mut max = [f64::NEG_INFINITY; 2];
    for point in vectors.iter().flat_map(|v| &v.preview_mm) {
        for i in 0..2 {
            min[i] = min[i].min(point[i]);
            max[i] = max[i].max(point[i]);
        }
    }
    if !min[0].is_finite() {
        return Err(
            ToolError::new("unresolved_view", "The drawing view contains no geometry")
                .involving(key),
        );
    }
    Ok([min, max])
}

impl Placement {
    fn apply(
        &self,
        page: &mut Page,
        layout: &drawings::PageLayout,
        evaluation: &drawings::DrawingEvaluation,
    ) -> Result<(), ToolError> {
        let mut extents = [[0.; 2]; 4];
        for (i, view) in page.views.iter_mut().enumerate() {
            if !self.changed.contains(&view.id) {
                continue;
            }
            let [min, max] = extent(evaluation, view.id)?;
            if self.standard {
                extents[i] = [max[0] - min[0], max[1] - min[1]];
            } else if let Some(&(position, scale)) = self.center.get(&view.id) {
                let mode = if scale {
                    drawings::FitMode::Standard
                } else {
                    drawings::FitMode::KeepScale
                };
                let fit =
                    drawings::fit_view(view, layout, min, max, mode).map_err(ToolError::invalid)?;
                if position {
                    view.position_mm = fit.position_mm;
                }
                view.scale = fit.scale;
            } else {
                continue;
            }
            let [x, y] = [0, 1].map(|j| (min[j] + max[j]) * 0.5);
            for j in 0..3 {
                view.frame.origin_mm[j] += x * view.frame.u[j] + y * view.frame.v[j];
            }
        }
        if self.standard {
            let fit = drawings::standard_layout(layout, page.settings.projection, extents)
                .map_err(ToolError::invalid)?;
            for (view, position) in page.views.iter_mut().zip(fit.positions) {
                view.position_mm = position;
                view.scale = fit.scale;
            }
            drawings::align_projections(page);
        }
        Ok(())
    }
}

pub(super) fn set_drawing(host: &dyn Host, call: &Request, args: DrawingArgs) -> ToolResult {
    let revision = args.expected_revision;
    let owner = with(host, move |target| {
        revision_guard(target, revision)?;
        Ok::<_, ToolError>(target.session().preparation_snapshot())
    })??;
    let session = owner.session();
    let document = session.document();
    let existing = args.book.as_deref().map(id).transpose()?;
    let (book, mut source, name) = match existing {
        Some(key) => {
            let entity = document
                .get(key)
                .ok_or_else(|| ToolError::not_found(key, "Drawing"))?;
            (
                key,
                drawings::read(document, key)?,
                args.name.unwrap_or_else(|| entity.name.clone()),
            )
        }
        None => {
            let name = args
                .name
                .ok_or_else(|| ToolError::invalid("New drawings require a name"))?;
            (EntityId::new(), DrawingBook::default(), name)
        }
    };
    let mut placements = BTreeMap::new();
    for patch in args.pages {
        let page = if let Some(key) = patch.id.as_deref().map(id).transpose()? {
            source
                .pages
                .iter_mut()
                .find(|p| p.id == key)
                .ok_or_else(|| ToolError::not_found(key, "Page in this drawing"))?
        } else {
            if source.pages.len() >= drawings::MAX_PAGES {
                return Err(ToolError::invalid("Too many drawing pages"));
            }
            source.pages.push(Page::new(drawings::next_number(&source)));
            source.pages.last_mut().expect("page just added")
        };
        if placements
            .insert(page.id, set_page(document, page, patch)?)
            .is_some()
        {
            return Err(ToolError::invalid("Edit each page only once per request"));
        }
    }
    let prepare = |source: &DrawingBook| {
        let edits = if existing.is_some() {
            let mut edits = drawings::replace_edits(document, book, source)?;
            for edit in &mut edits {
                if let Mutation::Replace(entity) = edit {
                    entity.name.clone_from(&name);
                }
            }
            edits
        } else {
            let mut entity = source.entity(name.clone())?;
            entity.id = book;
            vec![Mutation::Insert(entity)]
        };
        Ok::<_, ToolError>(session.prepare(SessionRequest {
            actor: call.actor.clone(),
            expected_revision: revision,
            label: "Define drawing".into(),
            edits,
        })?)
    };
    let mut prepared = prepare(&source)?;
    if placements.values().any(|p| !p.changed.is_empty()) {
        // Evaluate just the affected sheets with their actual poses and filters.
        // Only the final, fitted candidate is submitted for review or commit.
        let candidate = prepared.document();
        let model = compile_without_display(candidate, revision, call)?;
        let measuring = placements.values().flat_map(|p| {
            p.changed.iter().copied().filter(move |id| {
                p.standard || p.center.get(id).is_some_and(|&(_, auto_scale)| auto_scale)
            })
        });
        let providers = multicad_model::DrawingProviders::default().measuring_views(measuring);
        let total = source.pages.len();
        for (i, page) in source.pages.iter_mut().enumerate() {
            let Some(placement) = placements.get(&page.id).filter(|p| !p.changed.is_empty()) else {
                continue;
            };
            call.check()?;
            let evaluation =
                call.finish(model.drawing_page(candidate, revision, &providers, page.id))?;
            let layout = drawings::layout_page(page, i + 1, total)?;
            placement.apply(page, &layout, &evaluation)?;
        }
        prepared = prepare(&source)?;
    }
    let call = call.clone();
    let revision = with(host, move |target| commit(target, &call, prepared))??;
    Ok(json!({"book":book,"revision":revision,"name":name,"pages":source.pages}))
}
