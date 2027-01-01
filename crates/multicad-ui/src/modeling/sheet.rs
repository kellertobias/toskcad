//! Sheet-metal inspector: place a rectangular base sheet from sheet stock,
//! or edit an applied sheet part. Thickness comes from the stock; the inside
//! radius and K-factor come from the stock unless overridden here.
mod edges;
mod flange;
mod forming;
mod linked;
mod marks;
mod placement;
mod viewport_dimensions;
mod visual;
#[cfg(test)]
mod visual_tests;

use super::{
    FormStamp, PreviewState,
    diagram::DiagramLink,
    dimension::DimensionField,
    form::{self, FormAction, ModelEvent, ModelRequest},
};
use crate::{controls, egui, materials::ToolStock};
use flange::{PositionedBendFields, ReferenceMode, SketchBend};
use multicad_core::{
    commands::{Actor, Session},
    constraint_sketch::Dimension,
    document::{Document, EntityData, EntityId},
    materials::{self, LibraryDefinition, StockKind},
    model::{
        self, BendDirection, BodyOutput, Cutout, Flange, FlangeKind, FlangeReference, FlangeReview,
        ModelPrepared, MountingPattern, PanelPlane, RigidPose, SheetBase, SheetDefinition,
        SheetFrame, SheetRequest,
    },
};

/// The typed intent sent to native preview and Apply.
#[derive(Clone, Debug)]
pub struct SheetCommand {
    pub editing: bool,
    pub feature: EntityId,
    pub name: String,
    pub sheet: SheetDefinition,
}
impl SheetCommand {
    pub(super) fn prepare(&self, session: &Session, actor: Actor) -> Result<ModelPrepared, String> {
        let revision = session.revision();
        if self.editing {
            model::prepare_sheet_edit(session, revision, actor, self.feature, &self.sheet)
        } else {
            model::prepare_sheet(
                session,
                revision,
                actor,
                &SheetRequest {
                    feature: self.feature,
                    body: self.sheet.output.body,
                    name: self.name.clone(),
                    sheet: self.sheet.clone(),
                },
            )
        }
        .map_err(|e| e.to_string())
    }
    pub fn edit_id(&self) -> Option<EntityId> {
        self.editing.then_some(self.feature)
    }
}

fn field(value: f64, unit: &'static str) -> DimensionField {
    let d = Dimension::Literal {
        value,
        unit: unit.into(),
    };
    DimensionField::from_dimension(&d, unit).expect("literal field")
}
fn of(d: &Dimension, unit: &'static str) -> Result<DimensionField, String> {
    DimensionField::from_dimension(d, unit)
}
/// Sheet stock entries: (stock, name, thickness, radius, K-factor).
fn sheet_stocks(document: &Document) -> Vec<(EntityId, String, f64, f64, f64)> {
    document
        .entities()
        .filter_map(|e| match materials::read(e).ok().flatten() {
            Some(LibraryDefinition::Stock(s)) => match s.specification {
                StockKind::Sheet {
                    thickness_mm,
                    inside_bend_radius_mm,
                    k_factor,
                    ..
                } => Some((
                    e.id,
                    e.name.clone(),
                    thickness_mm,
                    inside_bend_radius_mm,
                    k_factor,
                )),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RowKind {
    Bend,
    Hem,
    Jog,
    SBend,
}
/// One flange, referenced to a rectangle edge or a sketch line.
struct FlangeRow {
    on: bool,
    kind: RowKind,
    angle: DimensionField,
    positioned: Option<PositionedBendFields>,
    length: DimensionField,
    gap: DimensionField,
    offset: DimensionField,
    s_angle: DimensionField,
    straight: DimensionField,
    down: bool,
    inset: DimensionField,
    end_inset: Option<DimensionField>,
    radius: Option<DimensionField>,
    relief: Option<forming::ReliefFields>,
}
impl FlangeRow {
    fn new() -> Self {
        Self {
            on: false,
            kind: RowKind::Bend,
            angle: field(90., "deg"),
            positioned: None,
            length: field(20., "mm"),
            gap: field(1., "mm"),
            offset: field(10., "mm"),
            s_angle: field(45., "deg"),
            straight: field(1., "mm"),
            down: false,
            inset: field(0., "mm"),
            end_inset: None,
            radius: None,
            relief: None,
        }
    }
    fn positioned() -> Self {
        Self {
            positioned: Some(PositionedBendFields::default()),
            ..Self::new()
        }
    }

    fn from_flange(f: &Flange) -> Result<Self, String> {
        let mut row = Self::new();
        row.on = true;
        row.length = of(&f.length, "mm")?;
        row.down = f.direction == BendDirection::Down;
        if let Some(inset) = &f.start_inset {
            row.inset = of(inset, "mm")?;
        }
        if f.start_inset != f.end_inset {
            row.end_inset = Some(match &f.end_inset {
                Some(inset) => of(inset, "mm")?,
                None => field(0., "mm"),
            });
        }
        row.radius = f.inside_radius.as_ref().map(|r| of(r, "mm")).transpose()?;
        row.relief = f
            .relief
            .as_ref()
            .map(forming::ReliefFields::saved)
            .transpose()?;
        match &f.kind {
            FlangeKind::Bend { angle } => row.angle = of(angle, "deg")?,
            FlangeKind::PositionedBend {
                angle, position, ..
            } => {
                row.positioned = Some(PositionedBendFields::saved(angle, *position, f.direction)?);
            }
            FlangeKind::Hem { gap } => {
                row.kind = RowKind::Hem;
                row.gap = of(gap, "mm")?;
            }
            FlangeKind::Jog { angle, offset } => {
                row.kind = RowKind::Jog;
                row.angle = of(angle, "deg")?;
                row.offset = of(offset, "mm")?;
            }
            FlangeKind::SBend {
                angle,
                straight,
                reference,
            } => {
                row.kind = RowKind::SBend;
                row.s_angle = of(angle, "deg")?;
                row.straight = of(straight, "mm")?;
                if *reference != FlangeReference::Edge {
                    row.positioned = Some(PositionedBendFields::default());
                }
            }
        }
        Ok(row)
    }
    fn flange(&self, edge: u32, document: &Document) -> Result<Flange, String> {
        self.flange_for(edge, FlangeReference::Edge, document)
    }

    fn flange_for(
        &self,
        edge: u32,
        reference: FlangeReference,
        document: &Document,
    ) -> Result<Flange, String> {
        let inset = |field: &DimensionField| -> Result<Option<Dimension>, String> {
            let d = field.resolve(document)?;
            Ok((!matches!(d, Dimension::Literal { value: 0., .. })).then_some(d))
        };
        let start_inset = inset(&self.inset)?;
        let end_inset = match &self.end_inset {
            Some(end) => inset(end)?,
            None => start_inset.clone(),
        };
        let mut direction = if self.down {
            BendDirection::Down
        } else {
            BendDirection::Up
        };
        let kind = match self.kind {
            RowKind::Bend => match &self.positioned {
                Some(bend) => {
                    let (angle, bend_direction) = bend.authored_angle(document)?;
                    direction = bend_direction;
                    FlangeKind::PositionedBend {
                        angle,
                        reference,
                        position: bend.position,
                    }
                }
                None => FlangeKind::Bend {
                    angle: self.angle.resolve(document)?,
                },
            },
            RowKind::Hem => FlangeKind::Hem {
                gap: self.gap.resolve(document)?,
            },
            RowKind::Jog => FlangeKind::Jog {
                angle: self.angle.resolve(document)?,
                offset: self.offset.resolve(document)?,
            },
            RowKind::SBend => FlangeKind::SBend {
                angle: self.s_angle.resolve(document)?,
                straight: self.straight.resolve(document)?,
                reference,
            },
        };
        Ok(Flange {
            edge,
            kind,
            direction,
            length: self.length.resolve(document)?,
            inside_radius: self
                .radius
                .as_ref()
                .map(|r| r.resolve(document))
                .transpose()?,
            start_inset,
            end_inset,
            relief: self
                .relief
                .as_ref()
                .map(|r| r.resolve(document))
                .transpose()?,
        })
    }

    /// One line describing the flange, for rows that are not expanded.
    fn summary(&self) -> String {
        let text = |f: &DimensionField| f.text.trim().to_owned();
        let side = crate::localization::text(if self.down { "down" } else { "up" });
        let shape = match self.kind {
            RowKind::Bend => match &self.positioned {
                Some(bend) => crate::localization::localized_format!(
                    "Bend {}°",
                    "Biegung {}°",
                    text(&bend.angle)
                ),
                None => crate::localization::localized_format!(
                    "Bend {}° {side}",
                    "Biegung {}° {side}",
                    text(&self.angle)
                ),
            },
            RowKind::Hem => crate::localization::localized_format!(
                "Hem {side} · gap {} mm",
                "Saum {side} · Spalt {} mm",
                text(&self.gap)
            ),
            RowKind::Jog => crate::localization::localized_format!(
                "Jog {}° {side} · offset {} mm",
                "Kröpfung {}° {side} · Versatz {} mm",
                text(&self.angle),
                text(&self.offset)
            ),
            RowKind::SBend => crate::localization::localized_format!(
                "S bend {}° {side} · straight {} mm",
                "S-Biegung {}° {side} · Gerade {} mm",
                text(&self.s_angle),
                text(&self.straight)
            ),
        };
        crate::localization::localized_format!(
            "{shape} · leg {} mm",
            "{shape} · Schenkel {} mm",
            text(&self.length)
        )
    }
    fn show_fields(&mut self, ui: &mut egui::Ui, sketch: bool) -> bool {
        let mut changed = false;
        ui.horizontal_wrapped(|ui| {
            for (kind, text) in [
                (RowKind::Bend, "Bend"),
                (RowKind::Hem, "Hem"),
                (RowKind::Jog, "Jog"),
            ] {
                if sketch && kind != RowKind::Bend {
                    continue;
                }
                changed |= ui
                    .radio_value(&mut self.kind, kind, crate::localization::text(text))
                    .changed();
            }
            changed |= ui
                .radio_value(
                    &mut self.kind,
                    RowKind::SBend,
                    crate::localization::localized_format!("S bend", "S-Biegung"),
                )
                .changed();
            if self.kind != RowKind::Bend || self.positioned.is_none() {
                changed |= ui
                    .checkbox(&mut self.down, crate::localization::text("Down"))
                    .changed();
            }
        });
        match self.kind {
            RowKind::Bend => match &mut self.positioned {
                Some(bend) => changed |= bend.show(ui),
                None => {
                    changed |= self.angle.show(
                        ui,
                        crate::localization::text("Angle"),
                        crate::localization::text("Bend angle, above 0° and at most 180°"),
                    );
                }
            },
            RowKind::Hem => {
                changed |= self.gap.show(
                    ui,
                    crate::localization::text("Hem gap"),
                    crate::localization::text("Gap between the folded leg and the base face"),
                );
            }
            RowKind::Jog => {
                changed |= self.angle.show(
                    ui,
                    crate::localization::text("Jog angle"),
                    crate::localization::text("Angle of both jog bends, at most 90°"),
                );
                changed |= self.offset.show(
                    ui,
                    crate::localization::text("Jog offset"),
                    crate::localization::text(
                        "Distance between the base face and the leg's matching face",
                    ),
                );
            }
            RowKind::SBend => {
                changed |= self.s_angle.show_named(
                    ui,
                    "sheet-s-angle",
                    crate::localization::text("Bend angle"),
                    &crate::localization::localized_format!(
                        "The second bend reverses this angle. Use 0° < angle ≤ 90°.",
                        "Die zweite Biegung kehrt den Winkel um. Zulässig sind 0° < Winkel ≤ 90°."
                    ),
                );
                changed |= self.straight.show_named(
                    ui,
                    "sheet-s-straight",
                    &crate::localization::localized_format!(
                        "Straight between bends",
                        "Gerade zwischen Biegungen"
                    ),
                    &crate::localization::localized_format!(
                        "Length from the end of the first curve to the start of the second.",
                        "Länge vom Ende des ersten Bogens bis zum Anfang des zweiten."
                    ),
                );
            }
        }
        changed |= self.length.show_named(
            ui,
            "sheet-flange-leg",
            crate::localization::text("Leg length"),
            crate::localization::text("Straight leg beyond the last bend"),
        );
        changed
    }
}

struct FlangeEdit {
    target: EntityId,
    sheet: SheetDefinition,
}

pub(super) struct SheetPanel {
    stamp: FormStamp,
    existing: Option<EntityId>,
    flange_edit: Option<FlangeEdit>,
    feature: EntityId,
    body: EntityId,
    name: String,
    stock: Option<EntityId>,
    /// A sketch-region or converted base kept unchanged by this form.
    kept_base: Option<SheetBase>,
    /// Display geometry captured at the draft's checked session revision.
    profile_preview: Option<super::flat_panel::FlatPanelGuide>,
    placement: Option<RigidPose>,
    pose_gizmo: super::primitive::pose::PoseGizmo,
    viewport_dimensions: viewport_dimensions::ViewportDimensions,
    /// Flanges and cutouts kept unchanged by this form.
    kept_forming: (Vec<Flange>, Vec<Cutout>),
    /// Mounting patterns kept unchanged by this form.
    kept_fasteners: Vec<MountingPattern>,
    marks_source: Option<SheetDefinition>,
    /// Flanges on the four rectangle edges, when the form can edit them.
    rows: Option<[FlangeRow; 4]>,
    reference_mode: ReferenceMode,
    sketch_bend: SketchBend,
    /// Saved flanges precede new rows, preserving existing face indices.
    flange_order: [usize; 4],
    /// The edge whose flange is expanded in the Inspector and dimensioned
    /// in the viewer.
    selected: Option<usize>,
    /// The viewer target under the pointer.
    hover: Option<edges::Target>,
    plane: PanelPlane,
    origin: [DimensionField; 3],
    length: DimensionField,
    width: DimensionField,
    reverse: bool,
    radius_override: bool,
    radius: DimensionField,
    k_override: bool,
    k_factor: DimensionField,
    error: Option<String>,
    /// Callout ↔ field linking of the base-sheet schematic.
    link: DiagramLink,
}
impl SheetPanel {
    pub fn new(document: &Document, name: String) -> Self {
        let stocks = sheet_stocks(document);
        let first = stocks.first();
        Self {
            stamp: FormStamp::new(),
            existing: None,
            flange_edit: None,
            feature: EntityId::new(),
            body: EntityId::new(),
            name,
            stock: first.map(|s| s.0),
            kept_base: None,
            profile_preview: None,
            placement: None,
            pose_gizmo: Default::default(),
            viewport_dimensions: Default::default(),
            kept_forming: (vec![], vec![]),
            kept_fasteners: vec![],
            marks_source: None,
            rows: None,
            reference_mode: ReferenceMode::Edge,
            sketch_bend: SketchBend::default(),
            flange_order: [0, 1, 2, 3],
            selected: None,
            hover: None,
            plane: PanelPlane::Xy,
            origin: [field(0., "mm"), field(0., "mm"), field(0., "mm")],
            length: field(200., "mm"),
            width: field(100., "mm"),
            reverse: false,
            radius_override: false,
            radius: field(first.map_or(1., |s| s.3), "mm"),
            k_override: false,
            k_factor: field(first.map_or(0.4, |s| s.4), "ratio"),
            error: None,
            link: DiagramLink::default(),
        }
    }
    pub(super) fn set_profile(&mut self, draft: super::FlatPanelProfile) {
        let (profile, guide) = draft.into_parts();
        self.kept_base = Some(SheetBase::Profile { profile });
        self.profile_preview = Some(guide);
        self.edited();
    }

    /// Open an applied sheet part for editing in place.
    pub fn existing(document: &Document, feature: EntityId) -> Result<Self, String> {
        let sheet = model::read_sheet(document, feature).map_err(|e| e.to_string())?;
        let mut form = Self::new(document, String::new());
        form.existing = Some(feature);
        form.feature = feature;
        form.body = sheet.output.body;
        form.name = document
            .get(sheet.output.body)
            .map(|e| e.name.clone())
            .unwrap_or_default();
        form.stock = Some(sheet.stock);
        form.placement = sheet.placement;
        match &sheet.base {
            SheetBase::Rectangle {
                plane,
                origin,
                length,
                width,
            } => {
                form.plane = *plane;
                form.origin = [
                    of(&origin[0], "mm")?,
                    of(&origin[1], "mm")?,
                    of(&origin[2], "mm")?,
                ];
                form.length = of(length, "mm")?;
                form.width = of(width, "mm")?;
            }
            other => form.kept_base = Some(other.clone()),
        }
        form.reverse = sheet.reverse;
        form.kept_forming = (sheet.flanges.clone(), sheet.cutouts.clone());
        form.kept_fasteners = sheet.fasteners.clone();
        let mut sketch_rows = sheet
            .flanges
            .iter()
            .enumerate()
            .filter(|(_, f)| flange::is_sketch_bend(f));
        let editable_sketch = match (sketch_rows.next(), sketch_rows.next()) {
            (Some((index, flange)), None) => Some(SketchBend::saved(
                flange.reference(),
                FlangeRow::from_flange(flange)?,
                index,
            )),
            _ => None,
        };
        let sketch_index = editable_sketch.as_ref().and_then(|bend| bend.saved_index);
        if form.kept_base.is_none() {
            let mut rows: [FlangeRow; 4] = std::array::from_fn(|_| FlangeRow::new());
            let mut shown = true;
            for (index, f) in sheet.flanges.iter().enumerate() {
                if Some(index) == sketch_index {
                    continue;
                }
                if !flange::is_sketch_bend(f) && f.edge < 4 {
                    rows[f.edge as usize] = FlangeRow::from_flange(f)?;
                } else {
                    shown = false;
                }
            }
            if shown {
                form.flange_order.sort_by_key(|edge| {
                    sheet
                        .flanges
                        .iter()
                        .position(|f| f.edge as usize == *edge && !flange::is_sketch_bend(f))
                        .unwrap_or(usize::MAX)
                });
                form.selected = rows.iter().position(|r| r.on);
                form.rows = Some(rows);
                form.kept_forming.0.clear();
            }
        }
        if let Some(bend) = editable_sketch {
            if form.rows.is_none()
                && let Some(index) = bend.saved_index
            {
                form.kept_forming.0.remove(index);
            }
            form.reference_mode = ReferenceMode::Sketch;
            form.sketch_bend = bend;
        }
        if let Some(r) = &sheet.inside_radius {
            form.radius_override = true;
            form.radius = of(r, "mm")?;
        }
        if let Some(k) = &sheet.k_factor {
            form.k_override = true;
            form.k_factor = of(k, "ratio")?;
        }
        Ok(form)
    }
    pub(super) fn flange_source(
        document: &Document,
        target: EntityId,
    ) -> Result<(EntityId, SheetDefinition), String> {
        let part = match document.get(target).map(|entity| &entity.data) {
            Some(EntityData::Instance { component, .. }) => *component,
            _ => target,
        };
        let feature = model::sheet_feature(document, part).unwrap_or(part);
        let sheet = model::read_sheet(document, feature)
            .map_err(|_| "Select a sheet-metal part to add a flange".to_owned())?;
        if matches!(
            document.get(feature).map(|entity| &entity.data),
            Some(EntityData::Feature {
                suppressed: true,
                ..
            })
        ) {
            return Err("Unsuppress the sheet-metal part before adding a flange".into());
        }
        Ok((feature, sheet))
    }

    pub(super) fn for_flange(
        document: &Document,
        target: EntityId,
    ) -> Result<(EntityId, Self), String> {
        let (feature, sheet) = Self::flange_source(document, target)?;
        let name = document
            .get(sheet.output.body)
            .map(|e| e.name.clone())
            .unwrap_or_default();
        let mut form = Self::new(document, name);
        form.existing = Some(feature);
        form.feature = feature;
        form.body = sheet.output.body;
        let rectangle = matches!(sheet.base, SheetBase::Rectangle { .. });
        form.flange_edit = Some(FlangeEdit { target, sheet });
        if rectangle {
            form.rows = Some(std::array::from_fn(|_| FlangeRow::positioned()));
        }
        form.reference_mode = ReferenceMode::Sketch;
        form.sketch_bend.begin_picking();
        Ok((feature, form))
    }

    fn kept_flange_at(&self, edge: usize) -> bool {
        self.flange_edit.as_ref().is_some_and(|edit| {
            edit.sheet
                .flanges
                .iter()
                .any(|flange| flange.edge as usize == edge && !flange::is_sketch_bend(flange))
        })
    }

    pub(super) fn waiting_for_edge(&self) -> bool {
        self.sketch_reference_picking()
            || self.flange_edit.is_some()
                && match self.reference_mode {
                    ReferenceMode::Edge => !self.rows.iter().flatten().any(|row| row.on),
                    ReferenceMode::Sketch => self.sketch_bend.reference.is_none(),
                }
    }

    pub fn stamp(&self) -> FormStamp {
        self.stamp
    }
    pub fn label(&self) -> &'static str {
        if self.marks_source.is_some() {
            "Welds & etching"
        } else if self.flange_edit.is_some() {
            "Add flange"
        } else if self.existing.is_some() {
            "Edit sheet part"
        } else {
            "Create sheet part"
        }
    }
    pub fn request(&self, document: &Document, enabled: bool) -> Result<SheetCommand, String> {
        if !enabled {
            return Err("The native modeling preview provider is unavailable".into());
        }
        if self.name.trim().is_empty() || self.name.len() > 1000 {
            return Err("Enter a name with 1–1000 bytes".into());
        }
        if self.waiting_for_edge() {
            return Err(match self.reference_mode {
                ReferenceMode::Edge => "Choose a base edge without an existing flange",
                ReferenceMode::Sketch => "Select an existing straight sketch line",
            }
            .into());
        }
        Ok(SheetCommand {
            editing: self.existing.is_some(),
            feature: self.feature,
            name: self.name.clone(),
            sheet: self.definition(document)?,
        })
    }
    /// The sheet definition the form describes, shared by the Inspector
    /// and the viewer.
    fn definition(&self, document: &Document) -> Result<SheetDefinition, String> {
        if let Some(sheet) = &self.marks_source {
            return Ok(sheet.clone());
        }
        if let Some(edit) = &self.flange_edit {
            let mut sheet = edit.sheet.clone();
            self.append_flange_rows(document, &mut sheet.flanges)?;
            return Ok(sheet);
        }
        let stock = self
            .stock
            .ok_or("Choose or create metal sheet stock from the stock dropdown")?;
        let base = match &self.kept_base {
            Some(base) => base.clone(),
            None => super::flat_panel::FlatPanelRectangle::resolve(
                document,
                self.plane,
                &self.origin,
                &self.length,
                &self.width,
            )?
            .sheet(),
        };
        // Flange indices are used by sheet cutouts and mounted hardware.
        // Adding a flange must leave the earlier authored indices intact.
        let mut flanges = self.kept_forming.0.clone();
        self.append_flange_rows(document, &mut flanges)?;
        let (welds, etchings) = self
            .existing
            .map(|feature| model::read_sheet(document, feature))
            .transpose()
            .map_err(|error| error.to_string())?
            .map(|s| (s.welds, s.etchings))
            .unwrap_or_default();
        Ok(SheetDefinition {
            welds,
            etchings,
            output: BodyOutput { body: self.body },
            stock,
            base,
            placement: self.placement,
            reverse: self.reverse,
            inside_radius: self
                .radius_override
                .then(|| self.radius.resolve(document))
                .transpose()?,
            k_factor: self
                .k_override
                .then(|| self.k_factor.resolve(document))
                .transpose()?,
            flanges,
            cutouts: self.kept_forming.1.clone(),
            fasteners: self.kept_fasteners.clone(),
        })
    }
    fn append_flange_rows(
        &self,
        document: &Document,
        flanges: &mut Vec<Flange>,
    ) -> Result<(), String> {
        let add_flange = self.flange_edit.is_some();
        if (!add_flange || self.reference_mode == ReferenceMode::Edge)
            && let Some(rows) = &self.rows
        {
            for edge in self.flange_order {
                if rows[edge].on {
                    flanges.push(rows[edge].flange(edge as u32, document)?);
                }
            }
        }
        if (!add_flange || self.reference_mode == ReferenceMode::Sketch)
            && let Some(reference) = &self.sketch_bend.reference
        {
            let at = self
                .sketch_bend
                .saved_index
                .unwrap_or(flanges.len())
                .min(flanges.len());
            flanges.insert(
                at,
                self.sketch_bend.row.flange_for(0, *reference, document)?,
            );
        }
        Ok(())
    }
    /// Outline, flange guides and pre-check findings of the current inputs;
    /// `None` while the stock or base does not resolve.
    pub fn review(&self, document: &Document) -> Option<FlangeReview> {
        let sheet = self.definition(document).ok()?;
        let parameters = multicad_core::parameters::evaluate(document).ok()?;
        let mut review = model::review_flanges(document, &parameters, &sheet).ok()?;
        if let Some(segment) = self.sketch_bend.segment
            && let Some(index) = self.sketch_flange_index()
            && let Some(outline) = &review.outline
            && let Ok(resolved) = model::resolve_sheet(document, &parameters, &sheet)
            && let Some(flange) = resolved.flanges.iter().find(|f| f.index == index)
        {
            match model::sketch_flange_guide(outline, flange, segment) {
                Ok(guide) => review.guides.push(guide),
                Err(error) => review.issues.push(model::FlangeIssue {
                    flanges: vec![index],
                    edges: vec![],
                    message: error.to_string(),
                }),
            }
        }
        Some(review)
    }
    pub(super) fn check_seeded_bend(&self, document: &Document) -> Result<(), String> {
        if let Some(index) = self.sketch_flange_index()
            && let Some(review) = self.review(document)
            && let Some(issue) = review
                .issues
                .into_iter()
                .find(|issue| issue.flanges.contains(&index))
        {
            return Err(issue.message);
        }
        Ok(())
    }
    /// Whether the viewer offers edge picking: the form edits the flanges
    /// of a rectangle base.
    pub fn edge_picking(&self) -> bool {
        self.rows.is_some() && self.reference_mode == ReferenceMode::Edge
    }
    fn edited(&mut self) {
        self.stamp.changed();
        self.error = None;
    }
    pub(super) fn select_stock(&mut self, id: EntityId) {
        self.stock = Some(id);
        self.edited();
    }
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        document: &Document,
        enabled: bool,
        preview: PreviewState<'_>,
    ) -> Option<ModelEvent> {
        controls::inspector_form(ui, self.label());
        if let Some(sheet) = &mut self.marks_source {
            ui.label(&self.name);
            let changed = marks::show(ui, document, sheet);
            return self.show_actions(ui, document, enabled, preview, changed);
        }
        let mut changed = false;
        if self.flange_edit.is_some() {
            ui.label(&self.name);
            changed |= self.show_reference_mode(ui);
            if self.reference_mode == ReferenceMode::Edge {
                controls::form_instruction(
                    ui,
                    "Choose an open base edge in the viewport or in the diagram below.",
                );
            }
        } else {
            controls::form_intro(ui, "Stock and size", None);
            if self.existing.is_none() {
                controls::form_instruction(ui, "Apply the flat base before adding flanges.");
            }
            controls::form_instruction(
                ui,
                "Sheet stock sets thickness, inside radius and K-factor.",
            );
            let stocks = sheet_stocks(document);
            ui.label(crate::localization::text("Metal sheet stock"));
            let describe = |s: &(EntityId, String, f64, f64, f64)| {
                format!("{} · {} mm · r {} · K {}", s.1, s.2, s.3, s.4)
            };
            let selected = self
                .stock
                .and_then(|v| stocks.iter().find(|s| s.0 == v))
                .map_or_else(
                    || crate::localization::text("Choose metal sheet stock").into(),
                    describe,
                );
            let create = if stocks.is_empty() {
                ToolStock::Sheet.show_empty_state(ui)
            } else {
                controls::inspector_combo(ui, "sheet-stock")
                    .selected_text(selected)
                    .show_ui(ui, |ui| {
                        for s in &stocks {
                            changed |= ui
                                .selectable_value(&mut self.stock, Some(s.0), describe(s))
                                .changed();
                        }
                        ui.button(ToolStock::Sheet.label()).clicked()
                    })
                    .inner
                    .unwrap_or(false)
            };
            if create {
                return Some(ModelEvent::CreateStock(ToolStock::Sheet));
            }
            changed |= self.show_base(ui, document);
            controls::form_section(ui, "Naming", None);
            let label = ui.label(crate::localization::text("Name"));
            changed |= ui
                .add_enabled(
                    self.existing.is_none(),
                    crate::controls::inspector_text_edit(&mut self.name)
                        .id(ui.make_persistent_id("sheet-part-name"))
                        .desired_width(ui.available_width()),
                )
                .labelled_by(label.id)
                .changed();
        }
        if self.flange_edit.is_none() && self.sketch_bend.reference.is_some() {
            changed |= self.show_reference_mode(ui);
        }
        if self.reference_mode == ReferenceMode::Sketch {
            changed |= self.show_sketch_bend(ui, document);
            if let Some(edit) = &self.flange_edit
                && self.sketch_bend.reference.is_none()
                && ui.button(crate::localization::text("Add Sketch")).clicked()
            {
                return Some(ModelEvent::StartFlangeSketch {
                    target: edit.target,
                    body: self.body,
                });
            }
            let review = self.review(document);
            self.show_folded_section(ui, document, review.as_ref());
            // Keep the dimensioned section next to the sketch position controls.
            if self.sketch_bend.reference.is_some() {
                changed |= self
                    .sketch_bend
                    .row
                    .show_relief(ui, document, review.as_ref());
            }
            if let Some(review) = review {
                for issue in &review.issues {
                    ui.colored_label(
                        egui::Color32::LIGHT_RED,
                        crate::localization::feedback(&issue.message),
                    );
                }
            }
        } else if self.rows.is_some() {
            controls::form_section(
                ui,
                "Flanges",
                Some(
                    "Click a base edge in the diagram or viewport. The viewport shows the bend, leg and direction.",
                ),
            );
            let review = self.review(document);
            if let Some(edge) = self.diagram(ui, review.as_ref()) {
                changed |= self.pick_edge(edge);
            }
            let selected = self.selected;
            let mut select = None;
            let occupied: [bool; 4] = std::array::from_fn(|edge| self.kept_flange_at(edge));
            if let Some(rows) = &mut self.rows {
                for (edge, (row, label)) in rows.iter_mut().zip(edges::EDGE_TEXT).enumerate() {
                    if occupied[edge] {
                        ui.small(crate::localization::localized_format!(
                            "{label} · existing flange",
                            "{label} · vorhandene Lasche"
                        ));
                        continue;
                    }
                    ui.horizontal(|ui| {
                        if ui.checkbox(&mut row.on, "").changed() {
                            changed = true;
                            select = Some(edge);
                        }
                        if ui
                            .selectable_label(selected == Some(edge), label)
                            .on_hover_text(crate::localization::text(
                                "Show this flange's values and dimensions",
                            ))
                            .clicked()
                        {
                            select = Some(edge);
                        }
                    });
                    if !row.on {
                        continue;
                    }
                    if selected == Some(edge) {
                        ui.indent(("sheet-flange", edge), |ui| {
                            changed |= row.show_fields(ui, false);
                            changed |= row.show_relief(ui, document, review.as_ref());
                        });
                    } else {
                        ui.small(format!("    {}", row.summary()));
                    }
                }
            }
            if select.is_some() {
                self.selected = select;
            }
            let review = if changed {
                self.review(document)
            } else {
                review
            };
            self.show_folded_section(ui, document, review.as_ref());
            if let Some(review) = &review {
                if let Some(g) = self
                    .selected
                    .and_then(|e| review.guides.iter().find(|g| g.edge == e))
                {
                    ui.small(crate::localization::localized_format!(
                        "Edge {} as built: {} · {} · t {} mm",
                        "Kante {} im Modell: {} · {} · t {} mm",
                        g.edge + 1,
                        edges::bend_text(g),
                        edges::leg_text(g),
                        review.thickness_mm
                    ));
                }
                for issue in &review.issues {
                    ui.colored_label(
                        egui::Color32::LIGHT_RED,
                        crate::localization::feedback(&issue.message),
                    );
                }
            }
        } else if !self.kept_forming.0.is_empty() {
            ui.small(crate::localization::localized_format!(
                "{} flange(s) are kept as they are; edit them through MCP set_sheet_forming.",
                "Unveränderte Laschen: {}. Bearbeitung über MCP set_sheet_forming.",
                self.kept_forming.0.len()
            ));
        }
        if !self.kept_forming.1.is_empty() {
            ui.small(crate::localization::localized_format!(
                "{} cutout(s) are kept as they are.",
                "Beibehaltene Ausschnitte: {}.",
                self.kept_forming.1.len()
            ));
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
        form::preview_status(ui, self.stamp, preview);
        let validation = self.request(document, enabled);
        if let Err(error) = &validation
            && !self.waiting_for_edge()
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
                    request: ModelRequest::Sheet(Box::new(request)),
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
fn plane_label(plane: PanelPlane) -> &'static str {
    match plane {
        PanelPlane::Xy => "XY · thickness up",
        PanelPlane::Xz => "XZ · thickness toward −Y",
        PanelPlane::Yz => "YZ · thickness toward +X",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use multicad_core::{
        commands::{Actor, Channel},
        document::{Entity, EntityData},
        materials::{Stock, prepare_library},
        model::length,
    };
    use multicad_model::Compiler;

    fn session() -> Session {
        let mut s = Session::new(Document::new("Sheet form").unwrap()).unwrap();
        let steel = Entity::new(
            "DC01",
            EntityData::Material {
                density_kg_m3: None,
                color_rgba: [180, 184, 190, 255],
                section_hatch: None,
            },
        );
        let stock = LibraryDefinition::Stock(Stock {
            material: steel.id,
            paneling: None,
            specification: StockKind::Sheet {
                thickness_mm: 2.,
                length_mm: 2000.,
                width_mm: 1000.,
                inside_bend_radius_mm: 2.,
                k_factor: 0.4,
            },
        })
        .entity(EntityId::new(), "DC01 2.0")
        .unwrap();
        s.commit(prepare_library(&s, 0, Actor::local(Channel::Ui), &[steel, stock]).unwrap())
            .unwrap();
        s
    }

    #[test]
    fn form_places_a_base_sheet_and_edits_its_bend_inputs_in_place() {
        let mut s = session();
        let form = SheetPanel::new(s.document(), "Cover".into());
        assert!(form.stock.is_some());
        let command = form.request(s.document(), true).unwrap();
        assert_eq!(command.edit_id(), None);
        let prepared = command.prepare(&s, Actor::local(Channel::Ui)).unwrap();
        let feature = prepared.outputs[0].feature;
        let records = Compiler::default()
            .compile(prepared.prepared.document(), 1)
            .unwrap()
            .sheet_metal(prepared.prepared.document())
            .unwrap();
        assert_eq!(records[0].flat_size_mm, [200., 100.]);
        assert!((records[0].volume_mm3 - 200. * 100. * 2.).abs() < 1e-6);
        s.commit(prepared.prepared).unwrap();

        let mut edit = SheetPanel::existing(s.document(), feature).unwrap();
        assert!(!edit.radius_override);
        edit.radius_override = true;
        edit.radius = field(5., "mm");
        edit.length = field(250., "mm");
        let command = edit.request(s.document(), true).unwrap();
        assert_eq!(command.edit_id(), Some(feature));
        assert_eq!(command.sheet.inside_radius, Some(length(5.)));
        let prepared = command.prepare(&s, Actor::local(Channel::Ui)).unwrap();
        let records = Compiler::default()
            .compile(prepared.prepared.document(), 2)
            .unwrap()
            .sheet_metal(prepared.prepared.document())
            .unwrap();
        assert_eq!(records[0].inside_radius_mm, 5.);
        assert_eq!(records[0].flat_size_mm, [250., 100.]);
        // Flanges on the long edges; reopening shows them in their rows.
        edit.rows.as_mut().unwrap()[0].on = true;
        let hem = &mut edit.rows.as_mut().unwrap()[2];
        hem.on = true;
        hem.kind = RowKind::Hem;
        let command = edit.request(s.document(), true).unwrap();
        let prepared = command.prepare(&s, Actor::local(Channel::Ui)).unwrap();
        let records = Compiler::default()
            .compile(prepared.prepared.document(), 2)
            .unwrap()
            .sheet_metal(prepared.prepared.document())
            .unwrap();
        assert_eq!(records[0].bends.len(), 2);
        assert_eq!(records[0].bends[1].angle_deg, 180.);
        s.commit(prepared.prepared).unwrap();
        let mut edit = SheetPanel::existing(s.document(), feature).unwrap();
        let rows = edit.rows.as_ref().unwrap();
        assert!(rows[0].on && rows[2].on && !rows[1].on);
        assert_eq!(rows[2].kind, RowKind::Hem);
        // Reopening selects the first applied flange and guides both edges.
        assert_eq!(edit.selected, Some(0));
        let review = edit.review(s.document()).unwrap();
        let edges: Vec<_> = review.guides.iter().map(|g| g.edge).collect();
        assert_eq!(edges, vec![0, 2]);
        assert_eq!(review.guides[1].kind, "hem");
        // A K-factor outside 0–1 is refused before any geometry exists.
        edit.k_override = true;
        edit.k_factor = field(2., "ratio");
        let command = edit.request(s.document(), true).unwrap();
        assert!(command.prepare(&s, Actor::local(Channel::Ui)).is_err());
    }

    const RECT: egui::Rect = egui::Rect {
        min: egui::Pos2::ZERO,
        max: egui::Pos2::new(800., 600.),
    };
    fn camera() -> crate::camera::Camera {
        crate::camera::Camera {
            roll: 0.0,
            yaw: 0.5,
            pitch: 0.6,
            scale: 2.5,
            target: [100., 50., 0.],
            perspective: false,
        }
    }
    fn screen(p: [f64; 3]) -> egui::Pos2 {
        let s = camera().project(p.map(|v| v as f32), RECT);
        egui::pos2(s[0], s[1])
    }
    /// One viewer frame with the pointer at `pointer`; returns whether the
    /// definition changed and every text the overlay painted.
    fn frame(
        form: &mut SheetPanel,
        s: &Session,
        pointer: egui::Pos2,
        clicked: bool,
    ) -> (bool, Vec<String>) {
        let ctx = egui::Context::default();
        let mut changed = false;
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(RECT),
                ..Default::default()
            },
            |ui| {
                changed = form.viewport(
                    s.document(),
                    crate::modeling::TerminationViewport {
                        scene: None,
                        report: None,
                        camera: camera(),
                        rect: RECT,
                        pointer: Some(pointer),
                        clicked,
                        painter: ui.painter(),
                        section: None,
                    },
                );
            },
        );
        output.textures_delta.clear();
        let texts = output
            .shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Text(t) => Some(t.galley.text().to_owned()),
                _ => None,
            })
            .collect();
        (changed, texts)
    }
    fn compile_error(s: &Session, command: &SheetCommand) -> Option<String> {
        let prepared = command.prepare(s, Actor::local(Channel::Ui)).unwrap();
        Compiler::default()
            .compile(prepared.prepared.document(), s.revision() + 1)
            .err()
            .map(|e| e.message)
    }

    fn existing_flat_sheet(s: &mut Session, name: &str) -> SheetPanel {
        let draft = SheetPanel::new(s.document(), name.into());
        let prepared = draft
            .request(s.document(), true)
            .unwrap()
            .prepare(s, Actor::local(Channel::Ui))
            .unwrap();
        let feature = prepared.outputs[0].feature;
        s.commit(prepared.prepared).unwrap();
        SheetPanel::existing(s.document(), feature).unwrap()
    }

    #[test]
    fn positioned_bend_keeps_one_signed_field_and_selected_edge_on_reopen() {
        let mut s = session();
        let base = existing_flat_sheet(&mut s, "Front panel");
        let (feature, mut form) = SheetPanel::for_flange(s.document(), base.body).unwrap();
        form.use_sheet_edge_reference();
        assert!(form.pick_edge(2));
        assert!(form.set_viewport_bend_angle_degrees(-37.25));
        assert!(!form.set_viewport_bend_angle_degrees(-37.25));
        let position = model::FlangePosition::Center;
        let bend = form.rows.as_mut().unwrap()[2].positioned.as_mut().unwrap();
        assert_eq!(bend.angle.text, "-37.25");
        bend.position = position;
        let command = form.request(s.document(), true).unwrap();
        let [flange] = command.sheet.flanges.as_slice() else {
            panic!("one positioned flange")
        };
        assert_eq!(flange.edge, 2);
        assert_eq!(flange.direction, BendDirection::Down);
        assert_eq!(
            flange.kind,
            FlangeKind::PositionedBend {
                angle: model::angle(-37.25),
                reference: FlangeReference::Edge,
                position,
            },
        );
        let prepared = command.prepare(&s, Actor::local(Channel::Ui)).unwrap();
        s.commit(prepared.prepared).unwrap();
        let reopened = SheetPanel::existing(s.document(), feature).unwrap();
        assert_eq!(reopened.selected, Some(2));
        assert_eq!(
            reopened.request(s.document(), true).unwrap().sheet.flanges,
            command.sheet.flanges
        );
        let review = reopened.review(s.document()).unwrap();
        let guide = reopened.selected_bend_guide(&review).unwrap();
        assert!((guide.bends[0].1 + 37.25).abs() < 1e-10);
        assert_eq!(guide.position, Some(position));
    }

    #[test]
    fn viewer_edge_clicks_and_inspector_rows_build_the_same_checked_sheet() {
        let mut s = session();
        let mut form = existing_flat_sheet(&mut s, "Front panel");
        assert!(form.edge_picking());
        // Hovering identifies edge 1 (v = 0) without changing anything.
        let edge1 = screen([100., 0., 0.]);
        let (changed, texts) = frame(&mut form, &s, edge1, false);
        assert!(!changed);
        assert_eq!(form.hover, Some(edges::Target::Edge(0)));
        assert!(!form.rows.as_ref().unwrap()[0].on);
        for label in ["1", "2", "3", "4"] {
            assert!(texts.iter().any(|t| t == label), "{texts:?}");
        }
        let caption = texts.iter().find(|t| t.starts_with("Sheet edges")).unwrap();
        assert!(
            caption.contains("t 2 mm (stock) · R 2 mm (stock) · K 0.4 (stock)"),
            "{caption}"
        );
        // Clicking it adds a 90° flange and shows its bend and leg.
        let (changed, texts) = frame(&mut form, &s, edge1, true);
        assert!(changed);
        assert_eq!(form.selected, Some(0));
        assert!(form.rows.as_ref().unwrap()[0].on);
        assert!(texts.iter().any(|t| t == "Leg 20 mm"), "{texts:?}");
        assert!(texts.iter().any(|t| t == "90° up · R 2 mm"), "{texts:?}");
        // Clicking the selected edge again keeps it.
        assert!(!frame(&mut form, &s, edge1, true).0);
        // The handle at the leg end flips the flange down.
        let review = form.review(s.document()).unwrap();
        let outline = review.outline.as_ref().unwrap();
        let g = &review.guides[0];
        let handle = screen(g.world(outline, g.leg[1], g.width_mm() / 2.));
        let (changed, texts) = frame(&mut form, &s, handle, true);
        assert!(changed);
        assert!(form.rows.as_ref().unwrap()[0].down);
        assert!(texts.iter().any(|t| t == "90° down · R 2 mm"), "{texts:?}");

        // The same intent typed into the Inspector rows.
        let mut typed = SheetPanel::existing(s.document(), form.feature).unwrap();
        let row = &mut typed.rows.as_mut().unwrap()[0];
        row.on = true;
        row.down = true;
        let visual = form.request(s.document(), true).unwrap().sheet;
        let inspector = typed.request(s.document(), true).unwrap().sheet;
        assert_eq!(visual.flanges, inspector.flanges);
        assert_eq!(visual.base, inspector.base);
        let command = form.request(s.document(), true).unwrap();
        assert_eq!(compile_error(&s, &command), None);
        let prepared = command.prepare(&s, Actor::local(Channel::Ui)).unwrap();
        let records = Compiler::default()
            .compile(prepared.prepared.document(), 1)
            .unwrap()
            .sheet_metal(prepared.prepared.document())
            .unwrap();
        assert_eq!(records[0].bends.len(), 1);
        assert_eq!(records[0].bends[0].edge, 0);
        assert_eq!(records[0].bends[0].angle_deg, 90.);
    }

    #[test]
    fn neighboring_flanges_and_invalid_bends_are_diagnosed_on_their_edges() {
        let mut s = session();
        let mut form = existing_flat_sheet(&mut s, "Tray");
        assert!(frame(&mut form, &s, screen([100., 0., 0.]), true).0);
        assert!(frame(&mut form, &s, screen([200., 50., 0.]), true).0);
        assert_eq!(form.selected, Some(1));
        let review = form.review(s.document()).unwrap();
        assert_eq!(review.issues.len(), 1);
        assert_eq!(review.issues[0].edges, vec![0, 1]);
        let (_, texts) = frame(&mut form, &s, egui::pos2(1., 1.), false);
        assert!(
            texts.iter().any(|t| t.ends_with("1 flange problem(s)")),
            "{texts:?}"
        );
        // Native evaluation refuses the same corner.
        let command = form.request(s.document(), true).unwrap();
        let native = compile_error(&s, &command).unwrap();
        assert!(native.contains("Flanges 1 and 2"), "{native}");
        // A corner inset clears both the pre-check and native evaluation.
        form.rows.as_mut().unwrap()[1].inset = field(5., "mm");
        assert_eq!(form.review(s.document()).unwrap().issues, vec![]);
        let command = form.request(s.document(), true).unwrap();
        assert_eq!(compile_error(&s, &command), None);
        // An invalid bend is named with its edge, and the edge has no guide.
        form.rows.as_mut().unwrap()[1].angle = field(190., "deg");
        let review = form.review(s.document()).unwrap();
        assert_eq!(review.issues.len(), 1);
        assert!(
            review.issues[0]
                .message
                .starts_with("Flange on edge 2: the bend angle"),
            "{}",
            review.issues[0].message
        );
        assert!(review.guides.iter().all(|g| g.edge != 1));
        // The Inspector shows the finding and the numbered edge list.
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(360., 1600.),
                )),
                ..Default::default()
            },
            |ui| {
                form.show(ui, s.document(), true, PreviewState::default());
            },
        );
        output.textures_delta.clear();
        let texts: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Text(t) => Some(t.galley.text().replace('\n', " ")),
                _ => None,
            })
            .collect();
        assert!(
            texts
                .iter()
                .any(|t| t.starts_with("Flange on edge 2: the bend angle")),
            "{texts:?}"
        );
        assert!(texts.iter().any(|t| t == "Edge 1 · along length at v = 0"));
        assert!(texts.iter().any(|t| t == "base face · u →"));
    }
}
