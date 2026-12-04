//! Model gizmo orientation. These controls describe the handles without
//! changing the transform target, pivot, or staged placement.
use super::{GizmoBasis, gizmo::math::angle_literal};
use crate::{controls, egui, localization, numeric_field::NumericField};
use multicad_core::{
    document::EntityId,
    model::{NumericTransform, RigidPose, angle},
    parameters::EvaluatedParameters,
    sketch::Datum,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum TransformFrame {
    World,
    Object,
    Datum(Datum),
    Custom(GizmoBasis),
    Reference(EntityId),
}

impl TransformFrame {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::World => "World",
            Self::Object => "Object",
            Self::Datum(_) => "Custom datum",
            Self::Custom(_) => "Custom",
            Self::Reference(_) => "Reference object",
        }
    }

    pub(crate) fn badge(self) -> &'static str {
        match self {
            Self::World => "W",
            Self::Object => "O",
            Self::Datum(_) | Self::Custom(_) | Self::Reference(_) => "C",
        }
    }

    pub(crate) fn toolbar_label(
        self,
        reference_name: Option<&str>,
        reference_ready: bool,
    ) -> String {
        let frame = match self {
            Self::Datum(datum) => localization::localized_format!(
                "Custom {} datum",
                "Benutzerdefinierte {}-Ebene",
                datum.label()
            ),
            Self::Reference(_) => match (reference_name, reference_ready) {
                (Some(name), true) => localization::localized_format!(
                    "Custom coordinates · Reference object {name}",
                    "Benutzerdefinierte Koordinaten · Bezugsobjekt {name}"
                ),
                (Some(name), false) => localization::localized_format!(
                    "Custom coordinates · Reference object {name} unavailable",
                    "Benutzerdefinierte Koordinaten · Bezugsobjekt {name} nicht verfügbar"
                ),
                (None, _) => localization::localized_format!(
                    "Custom coordinates · Reference object unavailable",
                    "Benutzerdefinierte Koordinaten · Bezugsobjekt nicht verfügbar"
                ),
            },
            frame => localization::localized_format!(
                "{} coordinates",
                "{}-Koordinaten",
                localization::text(frame.label())
            ),
        };
        localization::localized_format!(
            "Transform gizmo · {frame} · right-click to choose axes",
            "Transformationsgriff · {frame} · Rechtsklick zur Achsenauswahl"
        )
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum CoordinatesAction {
    Changed,
    PickReference,
}

#[derive(Default)]
pub(crate) struct TransformCoordinates {
    frame: Option<TransformFrame>,
    custom_angles: [f64; 3],
    draft: Option<[String; 3]>,
}

impl TransformCoordinates {
    pub(crate) fn frame(&self) -> Option<TransformFrame> {
        self.frame
    }

    pub(crate) fn set_reference(&mut self, reference: EntityId) {
        self.frame = Some(TransformFrame::Reference(reference));
    }

    pub(crate) fn editing(&self) -> bool {
        self.draft.is_some()
    }

    pub(crate) fn cancel_custom(&mut self) -> bool {
        self.draft.take().is_some()
    }

    pub(crate) fn menu(
        &mut self,
        ui: &mut egui::Ui,
        fallback: TransformFrame,
        reference_name: Option<&str>,
    ) -> Option<CoordinatesAction> {
        let current = self.frame.unwrap_or(fallback);
        ui.strong(localization::text("Transform coordinates"));
        for frame in [TransformFrame::World, TransformFrame::Object] {
            if ui
                .selectable_label(current == frame, localization::text(frame.label()))
                .clicked()
            {
                self.frame = Some(frame);
                ui.close();
                return Some(CoordinatesAction::Changed);
            }
        }
        if ui
            .selectable_label(
                matches!(current, TransformFrame::Custom(_)),
                localization::localized_format!("Custom…", "Benutzerdefiniert …"),
            )
            .clicked()
        {
            self.draft = Some(self.custom_angles.map(|angle| angle.to_string()));
            ui.close();
            return None;
        }
        if ui
            .selectable_label(
                matches!(current, TransformFrame::Reference(_)),
                localization::localized_format!(
                    "Align gizmo to object",
                    "Transformationsgriff am Objekt ausrichten"
                ),
            )
            .clicked()
        {
            ui.close();
            return Some(CoordinatesAction::PickReference);
        }
        if let Some(name) =
            reference_name.filter(|_| matches!(current, TransformFrame::Reference(_)))
        {
            ui.small(name);
        }
        ui.separator();
        for datum in Datum::ALL {
            let frame = TransformFrame::Datum(datum);
            if ui
                .selectable_label(
                    current == frame,
                    localization::localized_format!(
                        "Custom {} datum",
                        "Benutzerdefinierte {}-Ebene",
                        datum.label()
                    ),
                )
                .clicked()
            {
                self.frame = Some(frame);
                ui.close();
                return Some(CoordinatesAction::Changed);
            }
        }
        None
    }

    /// Return true after accepting a new custom frame. The draft is isolated
    /// so dismissal leaves the previous frame and its angles intact.
    pub(crate) fn show_custom(
        &mut self,
        ctx: &egui::Context,
        parameters: &EvaluatedParameters,
    ) -> bool {
        let Some(draft) = &mut self.draft else {
            return false;
        };
        let title =
            localization::localized_format!("Custom orientation", "Benutzerdefinierte Ausrichtung");
        let result = controls::modal(ctx, "custom-gizmo-orientation", &title, |ui| {
            ui.small(localization::localized_format!(
                "Rotate around world X, then Y, then Z.",
                "Um die Weltachsen X, dann Y und dann Z drehen."
            ));
            let captions = [
                localization::localized_format!("X angle", "X-Winkel"),
                localization::localized_format!("Y angle", "Y-Winkel"),
                localization::localized_format!("Z angle", "Z-Winkel"),
            ];
            for (caption, text) in captions.iter().zip(draft.iter_mut()) {
                let previous = angle_literal(text.trim()).err();
                NumericField::new(caption, "deg")
                    .error(previous.as_deref())
                    .show(ui, text);
            }
            let parsed = draft.each_ref().map(|text| angle_literal(text.trim()));
            let valid_fields = parsed.iter().all(Result::is_ok);
            let orientation = parsed_orientation(parsed, parameters);
            if let Err(error) = &orientation
                && valid_fields
            {
                ui.colored_label(ui.visuals().error_fg_color, localization::text(error));
            }
            ui.add_space(8.);
            ui.horizontal(|ui| {
                let set = ui
                    .add_enabled(
                        orientation.is_ok(),
                        egui::Button::new(localization::localized_format!(
                            "Set orientation",
                            "Ausrichtung festlegen"
                        )),
                    )
                    .clicked();
                let cancel = ui.button(localization::text("Cancel")).clicked();
                (set.then_some(orientation.ok()).flatten(), cancel)
            })
            .inner
        });
        if let Some((angles, basis)) = result.inner.0 {
            self.frame = Some(TransformFrame::Custom(basis));
            self.custom_angles = angles;
            self.draft = None;
            return true;
        }
        if result.inner.1 || result.should_close() {
            self.cancel_custom();
        }
        false
    }
}

fn parsed_orientation(
    [x, y, z]: [Result<f64, String>; 3],
    parameters: &EvaluatedParameters,
) -> Result<([f64; 3], GizmoBasis), String> {
    let angles = [x?, y?, z?].map(|degrees| degrees % 360.);
    let axes = GizmoBasis::default().axes;
    let pose = angles
        .into_iter()
        .zip(axes)
        .try_fold(RigidPose::default(), |orientation, (degrees, axis)| {
            let rotation = NumericTransform {
                axis,
                angle: angle(degrees),
                ..Default::default()
            }
            .resolve(parameters)?;
            orientation.then(rotation)
        })
        .map_err(|error| error.to_string())?;
    let basis = GizmoBasis {
        axes: axes.map(|axis| pose.vector(axis)),
    };
    basis.validate()?;
    Ok((angles, basis))
}

#[cfg(test)]
mod tests {
    use super::*;
    use multicad_core::{document::Document, parameters::evaluate};

    #[test]
    fn custom_rotation_composes_world_axes_and_accepts_explicit_units() {
        let document = Document::new("Gizmo orientation").unwrap();
        let parameters = evaluate(&document).unwrap();
        let angles = ["90 deg", "0", "1.5707963267948966 rad"].map(angle_literal);
        let (angles, basis) = parsed_orientation(angles, &parameters).unwrap();
        assert_eq!(angles, [90., 0., 90.]);
        assert_eq!(basis.axes, [[0., 1., 0.], [0., 0., 1.], [1., 0., 0.]]);

        let invalid = ["1", "NaN", "0"].map(angle_literal);
        assert!(parsed_orientation(invalid, &parameters).is_err());
    }

    #[test]
    fn cancelling_custom_preserves_the_previous_reference() {
        let reference = EntityId::new();
        let mut coordinates = TransformCoordinates::default();
        coordinates.set_reference(reference);
        coordinates.draft = Some(["0", "45", "30"].map(str::to_owned));
        assert!(coordinates.editing());
        assert!(coordinates.cancel_custom());
        assert_eq!(
            coordinates.frame(),
            Some(TransformFrame::Reference(reference))
        );
        assert!(!coordinates.editing());
    }
}
