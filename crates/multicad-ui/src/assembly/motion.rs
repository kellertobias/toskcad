use super::widgets::{self, Fields};
use crate::{controls, egui, localization::localized_format};
use multicad_core::{
    constraint_sketch::Dimension,
    document::{Document, EntityId},
    model::{self, JointAnchor, JointCoordinate, JointKind, JointParameters, JointPoseValue},
    parameters::{EvaluatedParameters, Unit},
};

#[derive(Clone)]
pub(super) struct MotionControls {
    joints: Vec<MotionJoint>,
    preferred_joint: Option<EntityId>,
}

#[derive(Clone)]
struct MotionJoint {
    name: String,
    source: JointParameters,
    staged: JointPoseValue,
}

fn is_movable(document: &Document, joint: EntityId, owner: EntityId, p: &JointParameters) -> bool {
    p.kind != JointKind::Fixed
        && ![&p.moving, &p.target]
            .into_iter()
            .any(|anchor| matches!(anchor, JointAnchor::GearPairFrame { .. }))
        && model::joint_driver(document, owner).is_ok_and(|driver| driver == Some(joint))
}

impl MotionControls {
    pub fn available(document: &Document) -> bool {
        document.entities().any(|entity| {
            model::read_joint(document, entity.id).is_ok_and(|(source, _)| {
                is_movable(document, entity.id, source.owner, &source.parameters)
            })
        })
    }

    pub fn new(document: &Document, preferred_joint: Option<EntityId>) -> Self {
        let mut joints: Vec<_> = document
            .entities()
            .filter_map(|entity| {
                let (source, _) = model::read_joint(document, entity.id).ok()?;
                is_movable(document, entity.id, source.owner, &source.parameters).then(|| {
                    MotionJoint {
                        name: widgets::name(document, source.owner),
                        staged: JointPoseValue {
                            joint: entity.id,
                            values: source.parameters.values.clone(),
                        },
                        source: source.parameters,
                    }
                })
            })
            .collect();
        joints.sort_by(|a, b| (&a.name, a.staged.joint).cmp(&(&b.name, b.staged.joint)));
        Self {
            joints,
            preferred_joint,
        }
    }

    pub fn has_changes(&self) -> bool {
        self.joints.iter().any(MotionJoint::changed)
    }

    pub fn changed_values(&self) -> Vec<JointPoseValue> {
        self.joints
            .iter()
            .filter(|joint| joint.changed())
            .map(|joint| joint.staged.clone())
            .collect()
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        document: &Document,
        parameters: &EvaluatedParameters,
        fields: &mut Fields,
    ) -> bool {
        if self.joints.is_empty() {
            controls::form_instruction(
                ui,
                &localized_format!(
                    "Create a moving relationship before posing joints.",
                    "Erstelle zuerst eine bewegliche Beziehung."
                ),
            );
            return false;
        }
        ui.small(localized_format!(
            "Move the sliders to preview the assembled pose. Apply saves the joint positions.",
            "Die Regler zeigen die Baugruppe in der gewählten Pose. Übernehmen speichert die Gelenkpositionen."
        ));
        let mut changed = false;
        let short_list = self.joints.len() <= 6;
        for (index, joint) in self.joints.iter_mut().enumerate() {
            let id = joint.staged.joint;
            let label = if joint.name.is_empty() {
                widgets::name(document, id)
            } else {
                joint.name.clone()
            };
            ui.push_id(id, |ui| {
                controls::inspector_collapsing_open(
                    ui,
                    "motion-relationship",
                    &label,
                    short_list || self.preferred_joint.map_or(index == 0, |joint| joint == id),
                    |ui| {
                        ui.small(match joint.source.kind {
                            JointKind::Slider => localized_format!(
                                "Slider along local Z",
                                "Schieber entlang der lokalen Z-Achse"
                            ),
                            JointKind::Revolute => localized_format!(
                                "Hinge around local Z",
                                "Scharnier um die lokale Z-Achse"
                            ),
                            JointKind::Cylindrical => localized_format!(
                                "Travel and rotation on local Z",
                                "Verschiebung und Drehung auf der lokalen Z-Achse"
                            ),
                            JointKind::Planar => localized_format!(
                                "Travel in local XY and rotation around Z",
                                "Verschiebung in der lokalen XY-Ebene und Drehung um Z"
                            ),
                            JointKind::Fixed => unreachable!("fixed relationships are filtered"),
                        });
                        changed |= joint.sliders(ui, parameters, fields);
                        controls::inspector_collapsing(
                            ui,
                            "exact",
                            &localized_format!("Exact positions", "Exakte Positionen"),
                            |ui| {
                                for axis in Axis::ALL {
                                    if joint.source.kind.allows(axis.coordinate()) {
                                        fields.dimension(
                                            ui,
                                            document,
                                            &axis.key(id),
                                            axis.label(),
                                            axis.value(&mut joint.staged),
                                            axis.unit_text(),
                                        );
                                    }
                                }
                                for line in
                                    widgets::limit_labels(joint.source.kind, &joint.source.limits)
                                {
                                    ui.small(line);
                                }
                            },
                        );
                    },
                );
            });
        }
        if ui
            .add_enabled(
                self.has_changes() || fields.validation_error(document, false).is_some(),
                egui::Button::new(localized_format!(
                    "Reset joint positions",
                    "Gelenkpositionen zurücksetzen"
                )),
            )
            .clicked()
        {
            for joint in &mut self.joints {
                joint.staged.values = joint.source.values.clone();
            }
            fields.reset();
            changed = true;
        }
        changed
    }

    #[cfg(test)]
    pub fn staged(&mut self, joint: EntityId) -> &mut JointPoseValue {
        &mut self
            .joints
            .iter_mut()
            .find(|value| value.staged.joint == joint)
            .expect("known moving relationship")
            .staged
    }
}

impl MotionJoint {
    fn changed(&self) -> bool {
        self.source.values != self.staged.values
    }

    fn sliders(
        &mut self,
        ui: &mut egui::Ui,
        parameters: &EvaluatedParameters,
        fields: &mut Fields,
    ) -> bool {
        let mut changed = false;
        for axis in Axis::ALL {
            if !self.source.kind.allows(axis.coordinate()) {
                continue;
            }
            let id = self.staged.joint;
            let dimension = axis.value(&mut self.staged);
            let bounds = axis.bounds(&self.source, parameters);
            let value = dimension.value_in(axis.unit(), Some(parameters));
            let (Ok((min, max, limited)), Ok(mut value)) = (bounds, value) else {
                ui.colored_label(
                    egui::Color32::LIGHT_RED,
                    localized_format!(
                        "The joint position or its limits cannot be evaluated.",
                        "Die Gelenkposition oder ihre Grenzen lassen sich nicht berechnen."
                    ),
                );
                continue;
            };
            let caption = ui.label(crate::localization::text(axis.label()));
            let mut response = ui
                .scope(|ui| {
                    ui.spacing_mut().slider_width = (ui.available_width() - 66.).clamp(28., 170.);
                    ui.add_enabled(
                        min < max,
                        egui::Slider::new(&mut value, min..=max)
                            .suffix(axis.suffix())
                            .max_decimals(3)
                            .clamping(if limited {
                                egui::SliderClamping::Edits
                            } else {
                                egui::SliderClamping::Never
                            }),
                    )
                })
                .inner
                .labelled_by(caption.id);
            if !limited {
                response = response.on_hover_text(localized_format!(
                    "This relationship has no authored limit. Enter any value in Exact positions.",
                    "Für diese Beziehung ist keine Grenze festgelegt. Unter Exakte Positionen lässt sich jeder Wert eingeben."
                ));
            }
            if response.changed() {
                *dimension = widgets::literal(value, axis.unit_text());
                fields.forget(&axis.key(id));
                changed = true;
            }
        }
        changed
    }
}

#[derive(Clone, Copy)]
struct Axis(usize);

impl Axis {
    const ALL: [Self; 4] = [Self(0), Self(1), Self(2), Self(3)];
    fn coordinate(self) -> JointCoordinate {
        [
            JointCoordinate::X,
            JointCoordinate::Y,
            JointCoordinate::Z,
            JointCoordinate::Rotation,
        ][self.0]
    }

    fn label(self) -> &'static str {
        ["X travel", "Y travel", "Z travel", "Rotation"][self.0]
    }

    fn key(self, id: EntityId) -> String {
        format!("motion/{id}/{}", self.0)
    }

    fn unit(self) -> Unit {
        if self.0 == 3 {
            Unit::Degree
        } else {
            Unit::Millimeter
        }
    }

    fn unit_text(self) -> &'static str {
        if self.0 == 3 { "deg" } else { "mm" }
    }

    fn suffix(self) -> &'static str {
        if self.0 == 3 { "°" } else { " mm" }
    }

    fn value(self, staged: &mut JointPoseValue) -> &mut Dimension {
        if self.0 == 3 {
            &mut staged.values.rotation
        } else {
            &mut staged.values.translation[self.0]
        }
    }

    fn bounds(
        self,
        source: &JointParameters,
        parameters: &EvaluatedParameters,
    ) -> Result<(f64, f64, bool), String> {
        let (limit, initial, span) = if self.0 == 3 {
            (&source.limits.rotation, &source.values.rotation, 180.)
        } else {
            (
                &source.limits.translation[self.0],
                &source.values.translation[self.0],
                100.,
            )
        };
        let resolve = |dimension: &Dimension| dimension.value_in(self.unit(), Some(parameters));
        if let Some(limit) = limit {
            Ok((resolve(&limit.min)?, resolve(&limit.max)?, true))
        } else {
            let current = resolve(initial)?;
            Ok((current - span, current + span, false))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use multicad_core::{commands::Session, project_file};

    #[test]
    fn shipped_cabinet_exposes_two_hinges_two_drawers_and_the_saved_travel_study() {
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/cabinet.tcd");
        let project = project_file::read(
            &mut std::fs::File::open(path).unwrap(),
            Default::default(),
            &project_file::supported_capabilities(),
        )
        .unwrap()
        .project;
        let session = Session::new(project.document).unwrap();
        let controls = MotionControls::new(session.document(), None);
        for (name, axis, kind, expected) in [
            ("Left door", Axis(3), JointKind::Revolute, 110.),
            ("Right door", Axis(3), JointKind::Revolute, 110.),
            ("Drawer 1", Axis(2), JointKind::Slider, 450.),
            ("Drawer 2", Axis(2), JointKind::Slider, 450.),
        ] {
            let joint = controls
                .joints
                .iter()
                .find(|joint| joint.name == name)
                .unwrap_or_else(|| {
                    panic!("{name} has no moving relationship in the shipped cabinet")
                });
            assert_eq!(joint.source.kind, kind);
            assert!(joint.source.kind.allows(axis.coordinate()));
            let (min, max, limited) = axis.bounds(&joint.source, session.parameters()).unwrap();
            assert!(limited && min == 0. && (max - expected).abs() < 1e-8);
        }
        let study = session
            .document()
            .entities()
            .find(|entity| entity.name == "Drawer 1 travel")
            .expect("a saved travel study on the shipped document");
        let study = model::read_saved_motion_study(session.document(), study.id).unwrap();
        assert!(
            study
                .query(&session)
                .unwrap()
                .sample_values()
                .unwrap()
                .len()
                > 1
        );
        assert!(!controls.has_changes());
    }
}
