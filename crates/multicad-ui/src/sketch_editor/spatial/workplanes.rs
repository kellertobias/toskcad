//! A 3D sketch keeps its free XYZ path while the normal sketch editor owns
//! a plane through the last point. No curve is converted to display segments.
use super::*;

pub(in crate::sketch_editor) struct WorkplaneEdit {
    draft: Draft,
    profile: EntityId,
}

fn view_frame(camera: Camera) -> Frame {
    // Re-orthogonalize the single-precision camera axes for a persisted frame.
    let [right, _, normal] = camera.basis().map(|p| p.map(f64::from));
    let unit = |v: Point| {
        let length = sketch::dot(v, v).sqrt();
        v.map(|c| c / length)
    };
    let cross = |u, v| {
        multicad_core::references::ReferenceFrame {
            origin_mm: [0.; 3],
            u,
            v,
        }
        .normal()
    };
    let n = unit(normal);
    let v = unit(cross(n, right));
    Frame {
        origin: [0.; 3],
        u: cross(v, n),
        v,
        n,
    }
}

impl SketchEditor {
    pub(crate) fn spatial_ready(&self) -> bool {
        self.spatial.as_ref().is_some_and(Draft::ready)
    }

    pub(crate) fn spatial_path_tool(&mut self, arc: bool) -> Result<(), String> {
        let draft = self.spatial.as_mut().ok_or("Open a 3D sketch first")?;
        if draft.grip.is_some() {
            return Err("Finish editing the point first".into());
        }
        draft.arc = arc;
        if !arc {
            draft.through = None;
        }
        draft.error = None;
        Ok(())
    }

    pub(crate) fn start_workplane(
        &mut self,
        session: &mut Session,
        existing: Option<EntityId>,
    ) -> Result<(), String> {
        let d = self.spatial.as_ref().ok_or("Open a 3D sketch first")?;
        session
            .validate_stamp(&d.stamp)
            .map_err(|e| e.to_string())?;
        if d.grip.is_some() || d.through.is_some() || d.name.trim().is_empty() {
            return Err("Finish the point or arc and name the 3D sketch first".into());
        }
        let (profile, frame) = if let Some(id) = existing {
            let entity = session.document().get(id).ok_or("Missing workplane")?;
            if spatial::workplane_owner(&entity.data) != Some(d.id) {
                return Err("Select a workplane of this 3D sketch".into());
            }
            let (_, frame, _) = self
                .read_source(session.document(), id, session.revision())
                .map_err(|e| e.to_string())?;
            (id, frame)
        } else {
            let mut frame = d
                .plane
                .map_or_else(|| view_frame(self.camera), Datum::frame);
            let start;
            let path = if let Some(path) = &d.sketch {
                path
            } else {
                start = spatial::Sketch {
                    start: d.coordinates()?,
                    segments: vec![],
                };
                &start
            };
            frame.origin = path.end();
            let new = spatial::prepare_workplane(
                session,
                session.revision(),
                Actor::local(d.channel),
                d.id,
                d.name.clone(),
                path,
                frame,
            )
            .map_err(|e| e.to_string())?;
            session.commit(new.prepared).map_err(|e| e.to_string())?;
            (new.sketch, new.frame)
        };
        let draft = self.spatial.take().unwrap();
        if let Err(err) = self.activate_sketch(profile) {
            self.spatial = Some(draft);
            return Err(err);
        }
        self.spatial_return = Some(Box::new(WorkplaneEdit { draft, profile }));
        self.occurrence = None;
        self.creation_evaluation = None;
        self.refresh_contexts(session.document(), session.revision());
        // Preserve the model perspective unless a plane is edge-on.
        if sketch::dot(self.camera.basis()[2].map(f64::from), frame.n).abs() < 1e-4 {
            self.orient_to(frame);
        }
        if existing.is_none() {
            self.fresh_sketch = Some((profile, session.revision()));
        }
        self.message = text("Finish sketch to return to the 3D path").into();
        Ok(())
    }

    pub(crate) fn close_workplane(
        &mut self,
        session: &mut Session,
        abort: bool,
        channel: Channel,
    ) -> Result<(), String> {
        if abort {
            self.abort(session, channel)?;
        } else {
            self.finish()?;
        }
        if let Some(edit) = self.spatial_return.take() {
            let WorkplaneEdit { mut draft, profile } = *edit;
            // Aborting a fresh untouched plane retracts the path insertion too.
            // Keep the original draft, including a not-yet-committed first point.
            if draft.sketch.is_none() && session.document().get(profile).is_some() {
                draft.sketch =
                    Some(spatial::read(session.document(), draft.id).map_err(|e| e.to_string())?);
                draft.xyz = draft.origin().map(|v| v.to_string());
            }
            draft.stamp = session.stamp();
            self.selected = None;
            self.tree_selection.clear();
            self.spatial = Some(draft);
            self.message = text("3D sketch path").into();
        }
        Ok(())
    }

    pub(super) fn workplane_controls(&mut self, ui: &mut egui::Ui, session: &mut Session) -> bool {
        let d = self.spatial.as_mut().unwrap();
        ui.strong(text("Workplane"));
        ui.horizontal(|ui| {
            for (plane, label) in [
                (Some(Datum::Xy), "XY"),
                (Some(Datum::Yz), "YZ"),
                (Some(Datum::Xz), "ZX"),
                (None, text("View")),
            ] {
                ui.selectable_value(&mut d.plane, plane, label);
            }
        });
        ui.small(text("Shapes use the plane through the last point. View follows the camera when you start drawing."));
        let mut open = inspector_action(
            ui,
            text("Draw on plane"),
            d.grip.is_none() && d.through.is_none(),
        )
        .clicked()
        .then_some(None);
        let mut profiles: Vec<_> = session
            .document()
            .entities()
            .filter(|e| spatial::workplane_owner(&e.data) == Some(d.id))
            .collect();
        profiles.sort_by_key(|e| &e.name);
        for e in profiles {
            let label = crate::localization::localized_format!("Edit {}", "{} bearbeiten", e.name);
            if inspector_action(ui, label, d.grip.is_none() && d.through.is_none()).clicked() {
                open = Some(Some(e.id));
            }
        }
        ui.separator();
        ui.strong(text("3D sketch path"));
        if let Some(existing) = open {
            match self.start_workplane(session, existing) {
                Ok(()) => return true,
                Err(message) => self.spatial.as_mut().unwrap().error = Some(message),
            }
        }
        false
    }
}
