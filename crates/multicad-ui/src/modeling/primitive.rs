use super::{
    FormStamp, ModelingTool, PreviewState,
    dimension::DimensionField,
    form::{self, FormAction, ModelEvent, ModelRequest},
};
use crate::{controls, egui};
use multicad_core::{
    commands::Session,
    document::Document,
    model::{self, PrimitiveFrame, PrimitiveParameters, PrimitiveRequest, ResolvedPrimitive},
    sketch::{Datum, Frame},
};

pub(super) mod corner_inputs;
pub(super) mod gizmo;
mod pose;

#[derive(Default)]
pub(super) struct PrimitiveViewportResult {
    pub input_owned: bool,
    pub changed: bool,
    pub released: bool,
    pub confirm: bool,
}

pub(super) struct PrimitivePanel {
    request: PrimitiveRequest,
    kind: ModelingTool,
    stamp: FormStamp,
    name: String,
    origin: [DimensionField; 3],
    size: [DimensionField; 3],
    radius: DimensionField,
    height: DimensionField,
    basis: [[f64; 3]; 2],
    error: Option<String>,
    editing: bool,
    resize: gizmo::ResizeGizmo,
    pose: pose::PoseGizmo,
    corner_inputs: corner_inputs::CornerInputs,
    inspector_owns_dimension_validation: bool,
    last_shape: Option<ResolvedPrimitive>,
    /// Displayed grid spacing for corner and move drags (CAD-402).
    snap: super::drag_snap::DragSnap,
}
impl PrimitivePanel {
    pub fn new(request: PrimitiveRequest) -> Result<Self, String> {
        let (kind, frame, size, radius, height) = match &request.parameters {
            PrimitiveParameters::Box { size, frame } => (
                ModelingTool::Box,
                frame,
                size.clone(),
                model::length(20.),
                model::length(50.),
            ),
            PrimitiveParameters::Cylinder {
                radius,
                height,
                frame,
            } => (
                ModelingTool::Cylinder,
                frame,
                [model::length(100.), model::length(60.), model::length(20.)],
                radius.clone(),
                height.clone(),
            ),
            PrimitiveParameters::Sphere { radius, frame } => (
                ModelingTool::Sphere,
                frame,
                [model::length(100.), model::length(60.), model::length(20.)],
                radius.clone(),
                model::length(50.),
            ),
        };
        frame.validate().map_err(|error| error.to_string())?;
        let basis = [frame.u, frame.v];
        Ok(Self {
            stamp: FormStamp::new(),
            name: request.name.clone(),
            origin: [
                DimensionField::from_dimension(&frame.origin[0], "mm")?,
                DimensionField::from_dimension(&frame.origin[1], "mm")?,
                DimensionField::from_dimension(&frame.origin[2], "mm")?,
            ],
            size: [
                DimensionField::from_dimension(&size[0], "mm")?,
                DimensionField::from_dimension(&size[1], "mm")?,
                DimensionField::from_dimension(&size[2], "mm")?,
            ],
            radius: DimensionField::from_dimension(&radius, "mm")?,
            height: DimensionField::from_dimension(&height, "mm")?,
            kind,
            request,
            basis,
            error: None,
            editing: false,
            resize: Default::default(),
            pose: Default::default(),
            corner_inputs: Default::default(),
            inspector_owns_dimension_validation: false,
            last_shape: None,
            snap: Default::default(),
        })
    }
    pub fn existing(request: PrimitiveRequest) -> Result<Self, String> {
        let mut panel = Self::new(request)?;
        panel.editing = true;
        Ok(panel)
    }
    pub fn stamp(&self) -> FormStamp {
        self.stamp
    }
    pub fn label(&self) -> &'static str {
        self.kind.label()
    }
    fn plane(&self) -> Option<Datum> {
        Datum::ALL.into_iter().find(|datum| {
            let frame = datum.frame();
            self.basis == [frame.u, frame.v]
        })
    }
    fn set_plane(&mut self, plane: Datum) {
        let frame = plane.frame();
        self.basis = [frame.u, frame.v];
    }
    fn frame(&self, document: &Document) -> Result<PrimitiveFrame, String> {
        Ok(PrimitiveFrame {
            origin: [
                self.origin[0].resolve(document)?,
                self.origin[1].resolve(document)?,
                self.origin[2].resolve(document)?,
            ],
            u: self.basis[0],
            v: self.basis[1],
        })
    }
    pub fn request(&self, document: &Document, enabled: bool) -> Result<PrimitiveRequest, String> {
        if !enabled {
            return Err("The native modeling preview provider is unavailable".into());
        }
        if self.name.trim().is_empty() || self.name.len() > 1000 {
            return Err("Enter a body name with 1–1000 bytes".into());
        }
        let frame = self.frame(document)?;
        let parameters = match self.kind {
            ModelingTool::Box => PrimitiveParameters::Box {
                size: [
                    self.size[0].resolve(document)?,
                    self.size[1].resolve(document)?,
                    self.size[2].resolve(document)?,
                ],
                frame,
            },
            ModelingTool::Cylinder => PrimitiveParameters::Cylinder {
                radius: self.radius.resolve(document)?,
                height: self.height.resolve(document)?,
                frame,
            },
            ModelingTool::Sphere => PrimitiveParameters::Sphere {
                radius: self.radius.resolve(document)?,
                frame,
            },
            _ => return Err("Choose a primitive shape".into()),
        };
        Ok(PrimitiveRequest {
            feature: self.request.feature,
            body: self.request.body,
            name: self.name.clone(),
            parameters,
        })
    }
    pub(super) fn remember(&mut self, request: &PrimitiveRequest) {
        let frame = match &request.parameters {
            PrimitiveParameters::Box { size, frame } => {
                for (field, value) in self.size.iter_mut().zip(size) {
                    field.remember(value);
                }
                frame
            }
            PrimitiveParameters::Cylinder {
                radius,
                height,
                frame,
            } => {
                self.radius.remember(radius);
                self.height.remember(height);
                frame
            }
            PrimitiveParameters::Sphere { radius, frame } => {
                self.radius.remember(radius);
                frame
            }
        };
        for (field, value) in self.origin.iter_mut().zip(&frame.origin) {
            field.remember(value);
        }
    }
    /// Snap new and running drags to the grid spacing the viewport shows.
    pub(super) fn set_drag_snap(&mut self, snap: super::drag_snap::DragSnap) {
        self.snap = snap;
        self.resize.set_snap(snap);
    }
    /// Size readout and active snap spacing shown with the corner handles.
    #[cfg(test)]
    pub(super) fn drag_feedback(&self) -> Option<&str> {
        self.resize.feedback()
    }
    pub(super) fn dragging(&self) -> bool {
        self.resize.active() || self.pose.active()
    }
    #[cfg(test)]
    pub(super) fn corner_input_active(&self) -> bool {
        self.corner_inputs.active()
    }
    pub(super) fn corner_input_focused(&self) -> bool {
        self.corner_inputs.focused()
    }
    /// Open the viewport dimension inputs at the far corner so a new draft
    /// is directly editable without first discovering the corner click.
    pub(super) fn open_dimension_inputs(&mut self) {
        self.corner_inputs.open(7);
    }
    pub(super) fn dimension_error(&self, session: &Session) -> Option<String> {
        let fields: &[&DimensionField] = match self.kind {
            ModelingTool::Box => &[&self.size[0], &self.size[1], &self.size[2]],
            ModelingTool::Cylinder => &[&self.radius, &self.height],
            _ => &[&self.radius],
        };
        fields
            .iter()
            .find_map(|field| field.validate_positive_length(session).err())
    }
    fn resolved(&self, session: &multicad_core::commands::Session) -> Option<ResolvedPrimitive> {
        self.request(session.document(), true)
            .ok()?
            .parameters
            .resolve(session.parameters())
            .ok()
    }
    pub(super) fn envelope(
        &self,
        session: &multicad_core::commands::Session,
    ) -> Option<[[f64; 3]; 8]> {
        Some(gizmo::corners(&self.resolved(session)?))
    }

    pub(super) fn viewport(
        &mut self,
        ui: &mut egui::Ui,
        session: &multicad_core::commands::Session,
        camera: crate::camera::Camera,
        rect: egui::Rect,
        start_allowed: bool,
        guide: bool,
    ) -> PrimitiveViewportResult {
        let document = session.document();
        let parameters = session.parameters();
        let current = self.resolved(session);
        let valid = current.is_some();
        if valid {
            self.last_shape = current.clone();
        } else {
            self.resize = Default::default();
            self.resize.set_snap(self.snap);
            self.pose = Default::default();
        }
        let Some(shape) = current.or_else(|| self.last_shape.clone()) else {
            return PrimitiveViewportResult::default();
        };
        let over_inputs = ui.input(|input| {
            input
                .pointer
                .interact_pos()
                .is_some_and(|position| self.corner_inputs.contains_pointer(position))
        });
        let start_allowed = start_allowed && !over_inputs;
        let resize = self.resize.show(
            ui,
            &shape,
            camera,
            rect,
            valid && start_allowed && !self.pose.active(),
            guide || !valid,
        );
        if let Some(corner) = resize.clicked_corner {
            self.corner_inputs.open(corner);
        }
        let mut result = PrimitiveViewportResult {
            input_owned: resize.input_owned || over_inputs,
            changed: resize
                .changed
                .is_some_and(|next| self.resize_draft(&shape, &next)),
            released: resize.released,
            confirm: false,
        };
        if valid {
            let view = super::PlacementViewport {
                scene: None,
                camera,
                rect,
                basis: Default::default(),
                start_allowed: start_allowed && !resize.input_owned,
                snap: match self.snap.grid_mm() {
                    Some(step) => super::TransformSnap::grid(step),
                    None => super::TransformSnap::OFF,
                },
            };
            match self.frame(document).and_then(|frame| {
                self.pose
                    .show(ui, &view, &frame, parameters)
                    .map(|gesture| (frame, gesture))
            }) {
                Ok((before, gesture)) => {
                    result.input_owned |= gesture.input_owned;
                    result.released |= gesture.released;
                    if let Some(frame) = gesture.changed {
                        result.changed |= self.pose_draft(&before, &frame);
                    }
                }
                Err(error) => {
                    self.pose = Default::default();
                    self.error = Some(error);
                }
            }
        }
        if self.corner_inputs.active() {
            let anchor_shape = if result.changed {
                self.resolved(session).unwrap_or(shape)
            } else {
                shape
            };
            let edit = self.show_corner_inputs(ui, session, camera, rect, &anchor_shape);
            result.changed |= edit.changed;
            result.confirm = edit.confirm && self.resolved(session).is_some();
        }
        if result.changed {
            self.stamp.changed();
            self.error = None;
        }
        result
    }

    fn show_corner_inputs(
        &mut self,
        ui: &mut egui::Ui,
        session: &multicad_core::commands::Session,
        camera: crate::camera::Camera,
        rect: egui::Rect,
        shape: &ResolvedPrimitive,
    ) -> corner_inputs::CornerEdit {
        use corner_inputs::CornerField;
        let show_explanation = !self.inspector_owns_validation(ui);
        let mut fields = if self.kind == ModelingTool::Box {
            self.size
                .iter_mut()
                .zip(["Width", "Depth", "Height"])
                .map(|(value, label)| CornerField { label, value })
                .collect::<Vec<_>>()
        } else {
            let mut fields = vec![CornerField {
                label: "Radius",
                value: &mut self.radius,
            }];
            if self.kind == ModelingTool::Cylinder {
                fields.push(CornerField {
                    label: "Height",
                    value: &mut self.height,
                });
            }
            fields
        };
        let edit = self.corner_inputs.show(
            ui,
            self.request.body,
            rect,
            camera,
            gizmo::corners(shape),
            session,
            &mut fields,
            &[],
            show_explanation,
        );
        if self.corner_inputs.focused() && self.inspector_owns_dimension_validation {
            self.inspector_owns_dimension_validation = false;
            ui.ctx().request_repaint();
        }
        edit
    }

    fn pose_draft(&mut self, before: &PrimitiveFrame, frame: &PrimitiveFrame) -> bool {
        let basis = [frame.u, frame.v];
        let mut changed = self.basis != basis;
        self.basis = basis;
        for (index, field) in self.origin.iter_mut().enumerate() {
            if before.origin[index] != frame.origin[index]
                && let Ok(replacement) = DimensionField::from_dimension(&frame.origin[index], "mm")
            {
                *field = replacement;
                changed = true;
            }
        }
        changed
    }

    fn resize_draft(&mut self, before: &ResolvedPrimitive, after: &ResolvedPrimitive) -> bool {
        let mut changed = set_lengths(
            &mut self.origin,
            resolved_frame(before).origin,
            resolved_frame(after).origin,
        );
        changed |= match (before, after) {
            (
                ResolvedPrimitive::Box {
                    size_mm: before, ..
                },
                ResolvedPrimitive::Box { size_mm: after, .. },
            ) => set_lengths(&mut self.size, *before, *after),
            (
                ResolvedPrimitive::Cylinder {
                    radius_mm: old_radius,
                    height_mm: old_height,
                    ..
                },
                ResolvedPrimitive::Cylinder {
                    radius_mm: new_radius,
                    height_mm: new_height,
                    ..
                },
            ) => {
                set_length(&mut self.radius, *old_radius, *new_radius)
                    | set_length(&mut self.height, *old_height, *new_height)
            }
            (
                ResolvedPrimitive::Sphere {
                    radius_mm: before, ..
                },
                ResolvedPrimitive::Sphere {
                    radius_mm: after, ..
                },
            ) => set_length(&mut self.radius, *before, *after),
            _ => unreachable!("resize must retain the primitive kind"),
        };
        changed
    }
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        session: &Session,
        enabled: bool,
        preview: PreviewState<'_>,
    ) -> Option<ModelEvent> {
        let document = session.document();
        controls::inspector_form(ui, self.label());
        if matches!(preview, PreviewState::Failed { .. }) && self.dimension_error(session).is_none()
        {
            form::preview_status(ui, self.stamp, preview);
        }
        controls::form_section(
            ui,
            "Dimensions",
            Some(
                "Click a corner to enter dimensions, or drag it to resize. In a field, enter a value or a formula such as =$width.",
            ),
        );
        let mut changed = self.show_dimensions(ui, session);
        ui.add_space(5.);
        let label = ui.label(crate::localization::text("Body name"));
        changed |= ui
            .add_enabled(
                !self.editing,
                crate::controls::inspector_text_edit(&mut self.name)
                    .id(ui.make_persistent_id("primitive-name"))
                    .desired_width(ui.available_width()),
            )
            .labelled_by(label.id)
            .on_hover_text(crate::localization::text(
                "Editable body name; intentional duplicate names are allowed",
            ))
            .changed();
        let placement_help = format!(
            "{} {}",
            crate::localization::text("Use the origin gizmo to move or rotate the body."),
            snap_hint(self.snap),
        );
        controls::form_section(ui, "Placement", Some(&placement_help));
        ui.label(crate::localization::text("Orientation plane"));
        let current = self.plane();
        controls::inspector_combo(ui,"primitive-plane").selected_text(current.map_or("Custom orientation", Datum::label)).show_ui(ui,|ui| {
            for plane in Datum::ALL {
                if ui.selectable_label(current == Some(plane), plane.label()).clicked() {
                    if current != Some(plane) {
                        self.set_plane(plane);
                        changed = true;
                    }
                    ui.close();
                }
            }
        }).response.on_hover_text(crate::localization::text("Choose a datum orientation or rotate freely in the viewport. The origin stays in world XYZ."));
        controls::form_instruction(
            ui,
            match self.plane() {
                Some(Datum::Xy) => "U = +X · V = +Y · height = +Z",
                Some(Datum::Xz) => "U = +X · V = +Z · height = −Y",
                Some(Datum::Yz) => "U = +Y · V = +Z · height = +X",
                None => "Width, depth and height follow the rotated primitive axes.",
            },
        );
        for (field, label) in self
            .origin
            .iter_mut()
            .zip(["Origin X", "Origin Y", "Origin Z"])
        {
            changed |= field.show_named(
                ui,
                label,
                label,
                "World coordinates of the primitive origin. Formulas can reference $parameters.",
            );
        }
        ui.separator();
        let dimensions_valid = self.dimension_error(session).is_none();
        if dimensions_valid && !changed && !matches!(preview, PreviewState::Failed { .. }) {
            form::preview_status(ui, self.stamp, preview);
        }
        let validation = self.request(document, enabled);
        if let Err(error) = &validation
            && dimensions_valid
        {
            ui.colored_label(
                egui::Color32::LIGHT_RED,
                crate::localization::feedback(error),
            );
        }
        let action = form::actions(
            ui,
            dimensions_valid && validation.is_ok(),
            changed,
            self.stamp,
            preview,
        );
        if let Some(error) = &self.error {
            ui.colored_label(
                egui::Color32::LIGHT_RED,
                crate::localization::feedback(error),
            );
        }
        self.finish_frame(changed, action, document, enabled, preview)
    }

    fn show_dimensions(&mut self, ui: &mut egui::Ui, session: &Session) -> bool {
        let inspector_owns_validation = self.inspector_owns_validation(ui);
        let fields: &mut [(&mut DimensionField, &str, &str, &str)] = match self.kind {
            ModelingTool::Box => {
                let [width, depth, height] = &mut self.size;
                let help = "Positive size along the selected orientation axis.";
                &mut [
                    (width, "Width along U", "Width along U", help),
                    (depth, "Depth along V", "Depth along V", help),
                    (height, "Height along normal", "Height along normal", help),
                ]
            }
            ModelingTool::Cylinder => &mut [
                (
                    &mut self.radius,
                    "primitive-radius",
                    "Radius",
                    "Positive distance from the center to the curved surface",
                ),
                (
                    &mut self.height,
                    "primitive-height",
                    "Height along normal",
                    "Positive height from the cylinder base center",
                ),
            ],
            _ => &mut [(
                &mut self.radius,
                "primitive-radius",
                "Radius",
                "Positive distance from the center to the curved surface",
            )],
        };
        let focused = fields.iter().position(|(_, salt, _, _)| {
            ui.memory(|memory| memory.has_focus(ui.make_persistent_id(salt)))
        });
        let errors = fields
            .iter()
            .map(|(field, _, _, _)| field.validate_positive_length(session).err())
            .collect::<Vec<_>>();
        let explain = if inspector_owns_validation {
            focused
                .filter(|&index| errors[index].is_some())
                .or_else(|| errors.iter().position(Option::is_some))
        } else {
            None
        };
        let mut changed = false;
        for (index, (field, salt, label, help)) in fields.iter_mut().enumerate() {
            let id = ui.make_persistent_id(salt);
            let error = errors[index].as_deref();
            let explanation = error.filter(|_| explain == Some(index));
            let response = field.show_validation(ui, id, label, help, error.is_some(), explanation);
            if response.has_focus() && !self.inspector_owns_dimension_validation {
                self.inspector_owns_dimension_validation = true;
                ui.ctx().request_repaint();
            }
            changed |= response.changed();
        }
        changed
    }

    fn inspector_owns_validation(&self, ui: &egui::Ui) -> bool {
        // A click can transfer focus between painting the Inspector and the
        // viewport. Both surfaces use the same answer for that pass.
        let key = egui::Id::new(("primitive-dimension-validation", self.request.body));
        let pass = ui.ctx().cumulative_pass_nr();
        if let Some((saved_pass, inspector)) = ui.data(|data| data.get_temp::<(u64, bool)>(key))
            && saved_pass == pass
        {
            return inspector;
        }
        let inspector = !self.corner_inputs.active() || self.inspector_owns_dimension_validation;
        ui.data_mut(|data| data.insert_temp(key, (pass, inspector)));
        inspector
    }
    fn finish_frame(
        &mut self,
        changed: bool,
        action: Option<FormAction>,
        document: &Document,
        enabled: bool,
        preview: PreviewState<'_>,
    ) -> Option<ModelEvent> {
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
                Ok(request) => {
                    self.remember(&request);
                    self.error = None;
                    Some(ModelEvent::Preview {
                        stamp: self.stamp,
                        request: ModelRequest::Primitive(Box::new(request)),
                    })
                }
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

/// Inspector note naming the active drag spacing (CAD-402).
pub(super) fn snap_hint(snap: super::drag_snap::DragSnap) -> String {
    match snap.grid_mm() {
        Some(step) => crate::localization::localized_format!(
            "Drags snap to the {} grid shown in the viewport; hold Shift for free sizes. Typed values are kept exactly.",
            "Beim Ziehen gilt das {}-Raster im Ansichtsfenster. Halte die Umschalttaste für freie Maße. Eingegebene Werte bleiben exakt.",
            crate::preferences::format_mm(step)
        ),
        None => crate::localization::text(
            "Drags move in 0.001 mm steps. Typed values are kept exactly.",
        )
        .into(),
    }
}

fn resolved_frame(primitive: &ResolvedPrimitive) -> &Frame {
    match primitive {
        ResolvedPrimitive::Box { frame, .. }
        | ResolvedPrimitive::Cylinder { frame, .. }
        | ResolvedPrimitive::Sphere { frame, .. } => frame,
    }
}

fn set_length(field: &mut DimensionField, before: f64, after: f64) -> bool {
    if (after - before).abs() <= 1e-8 {
        return false;
    }
    field.set_exact_literal(after, "mm");
    true
}

fn set_lengths(fields: &mut [DimensionField; 3], before: [f64; 3], after: [f64; 3]) -> bool {
    let mut changed = false;
    for (index, field) in fields.iter_mut().enumerate() {
        changed |= set_length(field, before[index], after[index]);
    }
    changed
}

#[cfg(test)]
mod tests;
