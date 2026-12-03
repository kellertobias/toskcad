//! Inspector presentation for the frame draft. The graph and preview live in the parent form.
use super::*;
use crate::modeling::{
    PreviewState,
    form::{self, FormAction, ModelEvent},
};
use crate::{controls, localization::text, numeric_field::NumericField};

impl FramePanel {
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        document: &Document,
        enabled: bool,
        preview: PreviewState<'_>,
    ) -> Option<ModelEvent> {
        let parameters = match multicad_core::parameters::evaluate(document) {
            Ok(parameters) => parameters,
            Err(error) => {
                ui.colored_label(ui.visuals().error_fg_color, error.to_string());
                return None;
            }
        };
        controls::inspector_form_layout(ui);
        controls::inspector_tool_label(ui, self.inspector_title());
        if self.editing {
            ui.weak(&self.name);
        }
        if let Some(error) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }

        let mut changed = false;
        let selected_member = self
            .selected_member
            .filter(|id| self.definition.member(*id).is_some());
        let selected_node = self
            .selected_node
            .filter(|id| self.definition.node(*id).is_some());
        let contextual = !self.drawing && (selected_member.is_some() || selected_node.is_some());
        let show_setup = !self.drawing && !contextual;
        if (show_setup || self.direct_member.is_some())
            && self.show_stock_picker(ui, document, &mut changed)
        {
            return Some(ModelEvent::CreateStock(
                crate::materials::ToolStock::Profile,
            ));
        }
        if self.direct_member.is_none() {
            if show_setup {
                changed |= self.show_plane(ui, document);
            } else if contextual && let Some(member) = selected_member {
                changed |= self.show_member(ui, document, &parameters, member);
            } else if contextual && let Some(node) = selected_node {
                changed |= self.show_joint(ui, document, &parameters, node);
            }
        }
        if let Some(member) = self.direct_member {
            changed |= self.show_direct_member(ui, document, &parameters, member);
        } else {
            self.show_drawing_action(ui);
            if !contextual && !self.drawing {
                changed |= self.show_place_member(ui);
            }
            if self.direct_member.is_none() {
                let create = egui::CollapsingHeader::new(text("Frame settings"))
                    .id_salt(("frame-settings", self.frame))
                    .show_unindented(ui, |ui| {
                        changed |= self.show_defaults(ui);
                        if !show_setup {
                            if self.show_stock_picker(ui, document, &mut changed) {
                                return true;
                            }
                            changed |= self.show_plane(ui, document);
                            if !self.drawing {
                                changed |= self.show_place_member(ui);
                            }
                        }
                        false
                    })
                    .body_returned
                    .unwrap_or(false);
                if create {
                    return Some(ModelEvent::CreateStock(
                        crate::materials::ToolStock::Profile,
                    ));
                }
                if self.direct_member.is_none() && (!contextual || self.drawing) {
                    changed |= self.show_segment_entry(ui, document, &parameters);
                }
            }
        }
        ui.separator();
        form::preview_status(ui, self.stamp, preview);
        let validation = self.request(document, enabled);
        if let Err(error) = &validation
            && (!self.definition.members.is_empty() || self.name.trim().is_empty() || !enabled)
        {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        if let Some((_, Err(error))) = &self.report
            && validation.is_ok()
        {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        let action = form::actions(ui, validation.is_ok(), changed, self.stamp, preview);
        if action == Some(FormAction::Cancel) {
            return Some(ModelEvent::Cancel);
        }
        if changed {
            self.changed();
            if action != Some(FormAction::Preview) {
                return Some(ModelEvent::Changed);
            }
        }
        match action {
            Some(FormAction::Preview) => match self.model_request(document, enabled) {
                Ok(request) => Some(ModelEvent::Preview {
                    stamp: self.stamp,
                    request,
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

    fn show_stock_picker(
        &mut self,
        ui: &mut egui::Ui,
        document: &Document,
        changed: &mut bool,
    ) -> bool {
        // Profile stock with pictures and plain names.
        ui.label(crate::localization::text("Profile stock"));
        let stocks = crate::modeling::weldment::profile_stock_specs(document, false);
        let stock_kind = crate::materials::ToolStock::Profile;
        let selected = self
            .stock
            .and_then(|id| stocks.iter().find(|(s, ..)| *s == id))
            .map_or_else(
                || crate::localization::text("Choose profile stock").to_owned(),
                |(_, spec, name)| {
                    crate::materials::profile_picker::description(spec)
                        .unwrap_or_else(|| name.clone())
                },
            );
        if stocks.is_empty() {
            stock_kind.show_empty_state(ui)
        } else {
            controls::inspector_combo(ui, "frame-stock")
                .selected_text(selected)
                .show_ui(ui, |ui| {
                    ui.set_min_width(260.);
                    for (id, spec, name) in &stocks {
                        let is = self.stock == Some(*id);
                        if crate::materials::profile_picker::stock_row(ui, is, spec, name).clicked()
                            && !is
                        {
                            self.select_stock(*id);
                            *changed = true;
                        }
                    }
                    ui.button(crate::localization::text("New profile stock…"))
                        .clicked()
                })
                .inner
                .unwrap_or(false)
        }
    }

    fn show_plane(&mut self, ui: &mut egui::Ui, document: &Document) -> bool {
        let mut changed = false;
        ui.label(text("Drawing plane"));
        let choices = plane_choices(document);
        let current = choices
            .iter()
            .find(|(_, plane)| *plane == self.definition.plane);
        let name = current
            .map(|(label, _)| label.as_str())
            .or(self.face_label.as_deref())
            .unwrap_or_else(|| text("Custom plane"));
        if self.definition.nodes.is_empty() {
            controls::inspector_combo(ui, "frame-plane")
                .selected_text(name)
                .show_ui(ui, |ui| {
                    for (label, plane) in &choices {
                        if ui
                            .selectable_label(*plane == self.definition.plane, label)
                            .clicked()
                        {
                            self.definition.plane = plane.clone();
                            self.face_label = None;
                            self.hover_world = None;
                            changed = true;
                        }
                    }
                });
            let pick = if self.picking_face {
                "Click a planar face…"
            } else {
                "Pick a planar face"
            };
            if ui
                .button(text(pick))
                .on_hover_text(text("Then click a flat face of a model body to draw on it"))
                .clicked()
            {
                self.picking_face = !self.picking_face;
                self.drawing = false;
                self.hover_world = None;
            }
        } else {
            ui.weak(name);
        }
        changed
    }

    fn show_drawing_action(&mut self, ui: &mut egui::Ui) {
        if let Some((_, label)) = &self.temp_plane {
            ui.label(label);
            if ui.button(text("Back to the frame plane")).clicked() {
                self.temp_plane = None;
                self.chain.clear();
                self.hover_world = None;
            }
        }
        let caption = if self.drawing {
            "Finish drawing"
        } else {
            "Draw in viewport"
        };
        if ui
            .add_sized(
                [controls::inspector_width(ui), ui.spacing().interact_size.y],
                egui::Button::new(text(caption)),
            )
            .clicked()
        {
            self.drawing = !self.drawing;
            self.picking_face = false;
            self.chain.clear();
            self.hover_world = None;
            self.dismiss_corner_menu();
        }
        if !self.definition.nodes.is_empty() || self.drawing {
            ui.small(crate::localization::localized_format!(
                "{} members · {} nodes",
                "Profile: {} · Knoten: {}",
                self.definition.members.len(),
                self.definition.nodes.len()
            ));
        }
    }

    fn show_place_member(&mut self, ui: &mut egui::Ui) -> bool {
        if ui
            .add_enabled(
                self.stock.is_some(),
                egui::Button::new(text("Place member in 3D")),
            )
            .clicked()
        {
            match self.begin_direct_member(None) {
                Ok(()) => return true,
                Err(error) => self.error = Some(error),
            }
        }
        false
    }

    fn show_direct_member(
        &mut self,
        ui: &mut egui::Ui,
        document: &Document,
        parameters: &EvaluatedParameters,
        member: EntityId,
    ) -> bool {
        ui.strong(self.member_name(member));
        let mut changed = false;
        if let Ok(pose) = self.placement_pose(document, parameters)
            && let Some(after) = self.placement.show(ui, pose, true)
        {
            match self.apply_placement(pose, after, parameters) {
                Ok(()) => changed = true,
                Err(error) => self.error = Some(error),
            }
        }
        if ui.button(text("Finish member placement")).clicked() {
            self.direct_member = None;
        }
        changed
    }

    fn show_segment_entry(
        &mut self,
        ui: &mut egui::Ui,
        document: &Document,
        parameters: &EvaluatedParameters,
    ) -> bool {
        let mut changed = false;
        if ui
            .checkbox(
                &mut self.z_lock,
                text("Z lock (draw along the plane normal)"),
            )
            .changed()
        {
            self.chain.clear();
            self.hover_world = None;
        }
        if self.drawing {
            ui.small(text(if self.z_lock {
                "Click the base node, then move along the plane normal."
            } else if self.chain.is_empty() {
                "Click the first point, or type X;Y."
            } else {
                "Click the next point. Click the first point to close the loop."
            }));
        }
        if self.chain.is_empty() && !self.z_lock && self.temp_plane.is_none() {
            egui::CollapsingHeader::new(text("Start coordinates"))
                .id_salt(("frame-start-coordinates", self.frame))
                .show_unindented(ui, |ui| {
                    for (field, (label, help)) in self.start.iter_mut().zip([
                        ("Start u", "First node, along the plane's u axis"),
                        ("Start v", "First node, along the plane's v axis"),
                    ]) {
                        let unit = field.unit().to_owned();
                        changed |= NumericField::new(text(label), &unit)
                            .id(ui.make_persistent_id(("frame-start", label)))
                            .help(text(help))
                            .show(ui, &mut field.text)
                            .input
                            .changed();
                    }
                });
        }
        let label = if self.z_lock {
            "Rise"
        } else {
            "Segment length"
        };
        let unit = self.segment_length.unit().to_owned();
        let length_response = NumericField::new(text(label), &unit)
            .id(ui.make_persistent_id("frame-segment-length"))
            .hint(text("1000, 1 m, 39 in or =$width"))
            .help(if self.z_lock {
                text("Use a negative rise for the opposite direction.")
            } else {
                ""
            })
            .show(ui, &mut self.segment_length.text)
            .input;
        if !self.z_lock {
            NumericField::new(text("Turn angle"), "deg")
                .id(ui.make_persistent_id("frame-segment-angle"))
                .hint("90")
                .help(text("Counterclockwise from the previous member."))
                .show(ui, &mut self.segment_angle.text);
        }
        // Enter adds the staged segment. The checked frame is applied from the footer.
        let entered =
            length_response.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
        ui.horizontal_wrapped(|ui| {
            if ui.button(text("Add segment")).clicked() || entered {
                match self.add_segment(document, parameters) {
                    Ok(()) => changed = true,
                    Err(error) => self.error = Some(error),
                }
            }
            if !self.z_lock
                && ui
                    .add_enabled(self.chain.len() >= 3, egui::Button::new(text("Close loop")))
                    .clicked()
            {
                match self.close_loop() {
                    Ok(()) => changed = true,
                    Err(error) => self.error = Some(error),
                }
            }
        });
        changed
    }

    fn show_defaults(&mut self, ui: &mut egui::Ui) -> bool {
        let mut changed = false;
        if !self.editing {
            ui.label(text("Frame name"));
            changed |= ui
                .add(
                    controls::inspector_text_edit(&mut self.name)
                        .desired_width(controls::inspector_width(ui)),
                )
                .changed();
        }
        ui.label(text("Section placement"));
        controls::inspector_combo(ui, "frame-side")
            .selected_text(text(side_label(self.definition.side)))
            .show_ui(ui, |ui| {
                for (side, label) in SIDES {
                    if ui
                        .selectable_label(self.definition.side == side, text(label))
                        .clicked()
                    {
                        self.definition.side = side;
                        changed = true;
                    }
                }
            });
        changed
    }

    fn show_member(
        &mut self,
        ui: &mut egui::Ui,
        document: &Document,
        parameters: &EvaluatedParameters,
        member: EntityId,
    ) -> bool {
        let mut changed = false;
        ui.strong(self.member_name(member));
        if ui
            .button(crate::localization::text("Adjust member in 3D"))
            .clicked()
            && let Err(error) = self.begin_direct_member(Some(member))
        {
            self.error = Some(error);
        }
        if self.direct_member.is_some() {
            return changed;
        }
        ui.label(text("Section placement"));
        let own = self.definition.member(member).and_then(|m| m.side);
        controls::inspector_combo(ui, "frame-member-side")
            .selected_text(text(own.map_or("Frame placement", side_label)))
            .show_ui(ui, |ui| {
                if ui
                    .selectable_label(own.is_none(), crate::localization::text("Frame placement"))
                    .clicked()
                {
                    if let Some(m) = self.definition.members.iter_mut().find(|m| m.id == member) {
                        m.side = None;
                    }
                    changed = true;
                }
                for (side, label) in SIDES {
                    if ui
                        .selectable_label(own == Some(side), text(label))
                        .clicked()
                    {
                        if let Some(m) = self.definition.members.iter_mut().find(|m| m.id == member)
                        {
                            m.side = Some(side);
                        }
                        changed = true;
                    }
                }
            });
        ui.horizontal_wrapped(|ui| {
            if ui.button(crate::localization::text("Reverse")).clicked() {
                self.reverse_member(member);
                changed = true;
            }
            if ui
                .button(crate::localization::text("Delete member"))
                .clicked()
            {
                match self.definition.remove_member(member) {
                    Ok(()) => {
                        self.new_members.remove(&member);
                        self.selected_member = None;
                        self.direct_member = None;
                        changed = true;
                    }
                    Err(e) => self.error = Some(e.to_string()),
                }
            }
        });
        if self.selected_member == Some(member) {
            egui::CollapsingHeader::new(text("Section adjustments"))
                .id_salt(("frame-section-adjustments", self.frame, member))
                .show_unindented(ui, |ui| {
                    changed |= self.placement_diagram(ui, document, parameters, member);
                });
        }
        changed
    }

    fn show_joint(
        &mut self,
        ui: &mut egui::Ui,
        document: &Document,
        parameters: &EvaluatedParameters,
        node: EntityId,
    ) -> bool {
        let mut changed = false;
        controls::form_intro(ui, "Joint", None);
        if ui
            .button(crate::localization::text("Move node"))
            .on_hover_text(crate::localization::text(
                "Then click the node's new place on the plane",
            ))
            .clicked()
        {
            self.moving = Some(node);
        }
        if self.moving == Some(node) && !self.dragging {
            ui.small(text(
                "Click the new position on the plane; Esc keeps the node where it is.",
            ));
        }
        if let Some(problem) = self.joint(node).and_then(|j| j.problem.clone()) {
            ui.colored_label(ui.visuals().error_fg_color, problem);
        }
        let mut joint = self
            .definition
            .joint(node)
            .cloned()
            .unwrap_or(JointOverride {
                node,
                ..Default::default()
            });
        let before = joint.clone();
        let mut picked = false;
        if let Some(corner) = joint.corner {
            ui.label(crate::localization::localized_format!(
                "Corner: {}",
                "Ecke: {}",
                corner.label()
            ));
        }
        ui.horizontal_wrapped(|ui| {
            for (kind, label) in [
                (None, "Automatic"),
                (Some(ConnectionKind::Miter), "Mitre"),
                (Some(ConnectionKind::Butt), "Butt"),
                (Some(ConnectionKind::Cope), "Cope"),
                (Some(ConnectionKind::Overlap), "Overlap"),
                (Some(ConnectionKind::Notch), "Notch"),
                (Some(ConnectionKind::TabSlot), "Tab and slot"),
            ] {
                if ui
                    .selectable_label(joint.kind == kind, text(label))
                    .clicked()
                {
                    picked = true;
                    joint.kind = kind;
                    if matches!(kind, Some(ConnectionKind::Miter | ConnectionKind::Overlap)) {
                        joint.through = None;
                    }
                }
            }
        });
        let incident: Vec<EntityId> = self
            .definition
            .members
            .iter()
            .filter(|m| m.start == node || m.end == node)
            .map(|m| m.id)
            .collect();
        // Slotted joints use fasteners in place of weld options.
        let slot = self.is_slot_node(document, node);
        if slot {
            ui.label(crate::localization::text("Fastener"));
            let label = |f: Option<FrameFastener>| {
                f.map_or(
                    "Automatic (universal end, else angle bracket)",
                    FrameFastener::label,
                )
            };
            controls::inspector_combo(ui, "frame-joint-fastener")
                .selected_text(text(label(joint.fastener)))
                .show_ui(ui, |ui| {
                    for choice in std::iter::once(None).chain(FrameFastener::ALL.map(Some)) {
                        if ui
                            .selectable_label(joint.fastener == choice, text(label(choice)))
                            .clicked()
                        {
                            picked = true;
                            joint.fastener = choice;
                        }
                    }
                });
        }
        egui::CollapsingHeader::new(text("Joint settings"))
            .id_salt(("frame-joint-settings", self.frame, node))
            .show_unindented(ui, |ui| {
                if !slot {
                    let unit = self.segment_length.unit().to_owned();
                    let gap = NumericField::new(text("Weld gap"), &unit)
                        .id(ui.make_persistent_id(("frame-joint-gap", node)))
                        .hint("0")
                        .help(text("Leave empty to use the frame default of zero."))
                        .show(ui, &mut self.gap_text)
                        .input;
                    if gap.changed() {
                        joint.gap = if self.gap_text.trim().is_empty() {
                            None
                        } else {
                            let mut field = self.segment_length.clone();
                            field.text = self.gap_text.clone();
                            field.resolve(document).ok()
                        };
                    }
                    // Weld preparation, built as exact chamfers on the cut
                    // ends (CAD-444), and the node's weld records.
                    ui.label(crate::localization::text("Weld preparation"));
                    let groove = joint.prep.as_ref().map(|p| p.groove);
                    ui.horizontal_wrapped(|ui| {
                        for (choice, label) in [
                            (None, "None"),
                            (Some(model::Groove::Bevel), "Bevel"),
                            (Some(model::Groove::V), "V groove"),
                        ] {
                            if ui.selectable_label(groove == choice, text(label)).clicked() {
                                joint.prep = choice.map(|groove| model::WeldPrep {
                                    groove,
                                    angle: joint
                                        .prep
                                        .as_ref()
                                        .map_or_else(|| model::angle(30.), |p| p.angle.clone()),
                                    land: joint.prep.as_ref().and_then(|p| p.land.clone()),
                                });
                            }
                        }
                    });
                    if let Some(prep) = joint.prep.as_mut() {
                        let value = |d: &multicad_core::constraint_sketch::Dimension, unit| {
                            d.value_in(unit, Some(parameters)).unwrap_or_default()
                        };
                        let mut angle = value(&prep.angle, multicad_core::parameters::Unit::Degree);
                        let mut land = prep.land.as_ref().map_or(0., |d| {
                            value(d, multicad_core::parameters::Unit::Millimeter)
                        });
                        if NumericField::new(text("Bevel angle"), "deg")
                            .value(ui, &mut angle, 1.0..=89.0)
                            .input
                            .changed()
                        {
                            prep.angle = model::angle(angle);
                        }
                        if NumericField::new(text("Root face"), "mm")
                            .value(ui, &mut land, 0.0..=100.0)
                            .input
                            .changed()
                        {
                            prep.land = (land > 0.).then(|| model::length(land));
                        }
                    }
                    ui.checkbox(
                        &mut joint.weld,
                        crate::localization::text("Create weld record"),
                    );
                }
                ui.label(crate::localization::text("Through member"));
                controls::inspector_combo(ui, "frame-joint-through")
                    .selected_text(joint.through.map_or(text("Automatic").to_owned(), |m| {
                        format!("{} through", self.member_name(m))
                    }))
                    .show_ui(ui, |ui| {
                        if ui
                            .selectable_label(
                                joint.through.is_none(),
                                crate::localization::text("Automatic"),
                            )
                            .clicked()
                        {
                            picked = true;
                            joint.through = None;
                        }
                        for m in &incident {
                            let label = format!("{} through", self.member_name(*m));
                            if ui
                                .selectable_label(joint.through == Some(*m), label)
                                .clicked()
                            {
                                picked = true;
                                joint.through = Some(*m);
                            }
                        }
                    });
            });
        if !slot && matches!(incident.len(), 1 | 2) {
            egui::CollapsingHeader::new(text("Reinforcement"))
                .id_salt(("frame-node-reinforcement", self.frame, node))
                .show_unindented(ui, |ui| {
                    // Gussets and end caps are Parts of Project sheet stock.
                    let sheets: Vec<(EntityId, String)> =
                        document
                            .entities()
                            .filter(|e| {
                                matches!(
                                    multicad_core::materials::read(e).ok().flatten(),
                                    Some(multicad_core::materials::LibraryDefinition::Stock(
                                        multicad_core::materials::Stock {
                                            specification:
                                                multicad_core::materials::StockKind::Sheet { .. },
                                            ..
                                        }
                                    ))
                                )
                            })
                            .map(|e| (e.id, e.name.clone()))
                            .collect();
                    let sheet_name = |id: EntityId| {
                        sheets
                            .iter()
                            .find(|(s, _)| *s == id)
                            .map_or("Missing sheet stock".to_owned(), |(_, n)| n.clone())
                    };
                    if incident.len() == 2 {
                        let mut on = joint.gusset.is_some();
                        if ui
                            .checkbox(&mut on, crate::localization::text("Gusset"))
                            .changed()
                        {
                            joint.gusset = match (on, sheets.first()) {
                                (true, Some((stock, _))) => Some(model::GussetSpec {
                                    stock: *stock,
                                    leg: model::length(100.),
                                    chamfer: None,
                                }),
                                (true, None) => {
                                    self.error = Some(
                                        "Add sheet stock in Project → Materials for gussets".into(),
                                    );
                                    None
                                }
                                (false, _) => None,
                            };
                        }
                        if let Some(g) = joint.gusset.as_mut() {
                            controls::inspector_combo(ui, "frame-gusset-stock")
                                .selected_text(sheet_name(g.stock))
                                .show_ui(ui, |ui| {
                                    for (id, name) in &sheets {
                                        if ui.selectable_label(g.stock == *id, name).clicked() {
                                            g.stock = *id;
                                        }
                                    }
                                });
                            let mm = |d: &multicad_core::constraint_sketch::Dimension| {
                                d.value_in(
                                    multicad_core::parameters::Unit::Millimeter,
                                    Some(parameters),
                                )
                                .unwrap_or_default()
                            };
                            let mut leg = mm(&g.leg);
                            let mut chamfer = g.chamfer.as_ref().map_or(0., mm);
                            if NumericField::new(text("Gusset leg"), "mm")
                                .value(ui, &mut leg, 1.0..=5000.0)
                                .input
                                .changed()
                            {
                                g.leg = model::length(leg);
                            }
                            if NumericField::new(text("Corner chamfer"), "mm")
                                .value(ui, &mut chamfer, 0.0..=5000.0)
                                .input
                                .changed()
                            {
                                g.chamfer = (chamfer > 0.).then(|| model::length(chamfer));
                            }
                        }
                    }
                    if incident.len() == 1 {
                        let mut on = joint.end_cap.is_some();
                        if ui
                            .checkbox(&mut on, crate::localization::text("End cap"))
                            .changed()
                        {
                            joint.end_cap = match (on, sheets.first()) {
                                (true, Some((stock, _))) => {
                                    Some(model::EndCapSpec { stock: *stock })
                                }
                                (true, None) => {
                                    self.error = Some(
                                        "Add sheet stock in Project → Materials for end caps"
                                            .into(),
                                    );
                                    None
                                }
                                (false, _) => None,
                            };
                        }
                        if let Some(c) = joint.end_cap.as_mut() {
                            controls::inspector_combo(ui, "frame-end-cap-stock")
                                .selected_text(sheet_name(c.stock))
                                .show_ui(ui, |ui| {
                                    for (id, name) in &sheets {
                                        if ui.selectable_label(c.stock == *id, name).clicked() {
                                            c.stock = *id;
                                        }
                                    }
                                });
                        }
                    }
                });
        }
        // Member order where three or more members end here.
        let ends = &incident;
        let station = matches!(
            self.definition.node(node).map(|n| &n.position),
            Some(NodePosition::Along { .. })
        );
        if ends.len() >= 3 && !station && !slot {
            let mut order = joint.order.clone().unwrap_or_else(|| {
                // The derived order: the member others are cut against
                // first.
                let through = self.joint(node).and_then(|j| {
                    let mut counts = BTreeMap::<EntityId, usize>::new();
                    for p in &j.pairs {
                        *counts.entry(p.members[1]).or_default() += 1;
                    }
                    counts.into_iter().max_by_key(|(_, c)| *c).map(|(m, _)| m)
                });
                let mut order: Vec<EntityId> = through.into_iter().collect();
                order.extend(ends.iter().copied().filter(|m| Some(*m) != through));
                order
            });
            controls::form_section(
                ui,
                "Member order",
                Some(
                    "The first member runs through. Later members are cut against the earlier ones.",
                ),
            );
            let mut moved = None;
            for (k, m) in order.iter().enumerate() {
                ui.horizontal_wrapped(|ui| {
                    let name = self.member_name(*m);
                    ui.label(format!(
                        "{}. {}{}",
                        k + 1,
                        name,
                        if k == 0 { " (through)" } else { "" }
                    ));
                    if k > 0 && ui.small_button(format!("Move {name} up")).clicked() {
                        moved = Some(k);
                    }
                });
            }
            if let Some(k) = moved {
                order.swap(k - 1, k);
                joint.order = Some(order);
                joint.through = None;
                joint.corner = None;
                self.corner_menu = None;
            }
        }
        changed |= self.show_node_actions(ui, document, parameters, node, ends);
        if picked {
            // A joint kind or through member replaces a corner
            // construction and a member order.
            joint.corner = None;
            joint.order = None;
            self.corner_menu = None;
        }
        if joint != before {
            if let Some(menu) = self.corner_menu.as_mut() {
                // Keep a typed gap when the dropdown restores or applies.
                menu.before.get_or_insert_with(|| JointOverride {
                    node,
                    ..Default::default()
                });
                if let Some(b) = menu.before.as_mut() {
                    b.gap = joint.gap.clone();
                }
            }
            self.definition.set_joint(joint);
            changed = true;
        }
        changed
    }

    fn show_node_actions(
        &mut self,
        ui: &mut egui::Ui,
        document: &Document,
        parameters: &EvaluatedParameters,
        node: EntityId,
        ends: &[EntityId],
    ) -> bool {
        let station_member = match self.definition.node(node).map(|node| &node.position) {
            Some(NodePosition::Along { member, .. }) => Some(*member),
            _ => None,
        };
        let merge_pair = match ends {
            [a, b] if station_member.is_none() => {
                let mut probe = self.definition.clone();
                probe
                    .merge_members(parameters, *a, *b)
                    .is_ok()
                    .then_some((*a, *b))
            }
            _ => None,
        };
        let mut work_planes = Vec::new();
        if self.temp_plane.is_none() {
            for (index, &a) in ends.iter().enumerate() {
                for &b in &ends[index + 1..] {
                    if let Some(plane) = self.plane_through(parameters, node, a, b) {
                        work_planes.push((a, b, plane));
                    }
                }
            }
        }
        if station_member.is_none() && merge_pair.is_none() && work_planes.is_empty() {
            return false;
        }
        let mut changed = false;
        egui::CollapsingHeader::new(text("Node actions"))
            .id_salt(("frame-node-actions", self.frame, node))
            .show_unindented(ui, |ui| {
                if let Some(member) = station_member
                    && ui
                        .button(format!("Split {} here", self.member_name(member)))
                        .on_hover_text(text(
                            "The member keeps its Part up to this node; a new member continues",
                        ))
                        .clicked()
                {
                    match self.split(document, parameters, member, node) {
                        Ok(()) => changed = true,
                        Err(error) => self.error = Some(error),
                    }
                }
                if let Some((a, b)) = merge_pair
                    && ui
                        .button(format!(
                            "Merge {} and {}",
                            self.member_name(a),
                            self.member_name(b)
                        ))
                        .on_hover_text(text("The first member runs on and keeps its Part"))
                        .clicked()
                {
                    match self.definition.merge_members(parameters, a, b) {
                        Ok(()) => {
                            self.new_members.remove(&b);
                            self.selected_node = None;
                            changed = true;
                        }
                        Err(error) => self.error = Some(error.to_string()),
                    }
                }
                for (a, b, plane) in work_planes {
                    let label = format!(
                        "Draw on the plane of {} and {}",
                        self.member_name(a),
                        self.member_name(b)
                    );
                    if ui.button(&label).clicked() {
                        self.dismiss_corner_menu();
                        self.temp_plane = Some((plane, label.replacen("Draw on", "Drawing on", 1)));
                        self.drawing = true;
                        self.z_lock = false;
                        self.chain.clear();
                        self.selected_node = None;
                    }
                }
            });
        changed
    }
}
