use super::super::termination::PickChoice;
use super::*;
use crate::localization::text;
use multicad_core::{
    document::EntityData,
    model::{BodyInput, ProfileSource, SurfaceExtrudeRequest},
};

pub(super) struct Surface {
    pub active: bool,
    target: Option<FaceInput>,
    angle: DimensionField,
    shift: DimensionField,
    depth: DimensionField,
}
impl Surface {
    pub fn new(source: Option<&SurfaceExtrudeRequest>) -> Result<Self, String> {
        Ok(Self {
            active: source.is_some(),
            target: source.map(|s| FaceInput {
                source: s.input.producer,
                intent: s.face.clone(),
            }),
            angle: DimensionField::from_dimension(
                source.map(|s| &s.angle).unwrap_or(&degrees(0.)),
                "deg",
            )?,
            shift: DimensionField::from_dimension(
                source.map(|s| &s.axial_offset).unwrap_or(&millimeters(0.)),
                "mm",
            )?,
            depth: DimensionField::from_dimension(
                source.map(|s| &s.depth).unwrap_or(&millimeters(1.)),
                "mm",
            )?,
        })
    }
}
impl Draft {
    pub(super) fn accept_target(&mut self, side: EndSide, choice: PickChoice) {
        if self.surface.active {
            if let PickChoice::Face {
                input,
                placement: Some([angle, shift]),
                ..
            } = choice
            {
                self.surface.target = Some(input);
                self.surface.angle.set_literal(angle, "deg");
                self.surface.shift.set_literal(shift, "mm");
            }
        } else {
            match side {
                EndSide::Forward => self.forward.accept(choice),
                EndSide::Backward => self.backward.accept(choice),
            }
        }
    }
    fn surface_request(&self, doc: &Document) -> Result<SurfaceExtrudeRequest, String> {
        let [output] = self.request.outputs.as_slice() else {
            return Err("Select one closed sketch region".into());
        };
        if output.face.is_some() || !output.region.holes.is_empty() {
            return Err("Use a sketch outline without interior holes".into());
        }
        if self.picker.active.is_some() {
            return Err("Pick a point on the curved side to center the profile".into());
        }
        let s = &self.surface;
        let target = s
            .target
            .as_ref()
            .ok_or("Pick the curved side of the cylinder")?;
        let body = doc
            .entities()
            .find_map(|e| match &e.data {
                EntityData::Part { features, .. } if features.contains(&target.source) => {
                    Some(e.id)
                }
                _ => None,
            })
            .ok_or("The selected cylinder is missing")?;
        Ok(SurfaceExtrudeRequest {
            feature: output.feature,
            input: BodyInput {
                body,
                producer: target.source,
            },
            profile: ProfileSource {
                sketch: self.request.sketch,
                region: output.region.clone(),
            },
            face: target.intent.clone(),
            angle: s.angle.resolve(doc)?,
            axial_offset: s.shift.resolve(doc)?,
            depth: s.depth.resolve(doc)?,
        })
    }
}
impl ExtrudePanel {
    pub(in crate::modeling) fn existing_surface(
        source: SurfaceExtrudeRequest,
    ) -> Result<Self, String> {
        let mut request = ExtrudeRequest::new(
            source.profile.sketch,
            vec![source.profile.region.clone()],
            Default::default(),
        );
        request.outputs[0].feature = source.feature;
        let mut draft = Draft::new(request)?;
        draft.surface = Surface::new(Some(&source))?;
        Ok(Self {
            draft: Some(draft),
            ..Default::default()
        })
    }
    pub(in crate::modeling) fn surface_active(&self) -> bool {
        self.draft.as_ref().is_some_and(|d| d.surface.active)
    }
    pub(in crate::modeling) fn surface_request(
        &self,
        document: &Document,
    ) -> Result<SurfaceExtrudeRequest, String> {
        self.draft
            .as_ref()
            .ok_or("Start Extrude first")?
            .surface_request(document)
    }
    pub(super) fn show_surface(
        &mut self,
        ui: &mut egui::Ui,
        doc: &Document,
        preview: PreviewState<'_>,
        mut changed: bool,
    ) -> Option<ExtrudeEvent> {
        let draft = self.draft.as_mut()?;
        let s = &mut draft.surface;
        ui.small(text("Use one closed sketch with horizontal and vertical lines. Pick the center on the cylinder."));
        if let Some(target) = &s.target
            && let Some(entity) = doc.get(target.source)
        {
            ui.strong(&entity.name);
        }
        if self.allow_surface {
            let picking = draft.picker.active.is_some();
            let button = if picking {
                "Stop picking"
            } else {
                "Pick cylinder side"
            };
            if ui
                .add_enabled(
                    self.picking_available && !draft.request.outputs.is_empty(),
                    egui::Button::new(text(button)),
                )
                .clicked()
            {
                changed = true;
                if picking {
                    draft.picker.cancel()
                } else {
                    draft.picker.begin(EndSide::Forward, EndKind::Face);
                    draft.picker.cylindrical = true;
                }
            }
        } else {
            ui.strong(text("Surface Normal"));
        }
        if let Some(message) = draft.picker.message() {
            ui.colored_label(
                egui::Color32::LIGHT_YELLOW,
                crate::localization::feedback(message),
            );
        }
        changed |= s.angle.show(
            ui,
            text("Around cylinder"),
            text("Angle of the profile center about the cylinder axis"),
        );
        changed |= s.shift.show(
            ui,
            text("Axial offset"),
            text("Distance from the middle along the cylinder axis"),
        );
        changed |= s.depth.show(
            ui,
            text("Signed depth"),
            text("Positive raises the surface. Negative cuts into it."),
        );
        let mode = match millimeter_value(doc, &s.depth) {
            Ok(v) if v > 0. => "Emboss",
            Ok(v) if v < 0. => "Deboss",
            _ => "Enter a nonzero depth",
        };
        ui.strong(text(mode));
        ui.small(text("Positive raises the surface. Negative cuts into it."));
        let validation = draft.surface_request(doc);
        if let Err(message) = &validation {
            ui.small(crate::localization::feedback(message));
        }
        form::preview_status(ui, draft.stamp, preview);
        let action = form::actions(ui, validation.is_ok(), changed, draft.stamp, preview);
        if changed {
            draft.stamp.changed();
            self.error = None;
        }
        let stamp = draft.stamp;
        match action {
            Some(Action::Cancel) => {
                self.cancel();
                Some(ExtrudeEvent::Cancel)
            }
            Some(Action::Preview) => Some(ExtrudeEvent::SurfacePreview {
                stamp,
                request: Box::new(validation.ok()?),
            }),
            Some(Action::Apply) if preview.ready(stamp) && validation.is_ok() => {
                Some(ExtrudeEvent::Apply(stamp))
            }
            _ if changed => Some(ExtrudeEvent::Changed(stamp)),
            _ => None,
        }
    }
}
