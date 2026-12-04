//! The gizmo's orientation belongs to the viewport. A reference pick is
//! independent of the model tools' target acquisition and document edits.
use super::*;
use crate::{
    localization,
    modeling::{GizmoBasis, object_gizmo_basis},
    viewport::{PickFilter, PickOptions, Selection},
};
use multicad_core::commands::SessionStamp;
use std::collections::BTreeSet;

pub(super) struct ReferencePick {
    session: SessionStamp,
    pub(super) error: Option<String>,
}

impl SketchEditor {
    pub(super) fn inherited_transform_frame(&self) -> TransformFrame {
        match self.coordinates {
            Coordinates::World => TransformFrame::World,
            Coordinates::Object => TransformFrame::Object,
            Coordinates::Custom(datum) => TransformFrame::Datum(datum),
        }
    }

    pub(super) fn resolve_model_transform_frame(
        &self,
        session: &Session,
        frame: TransformFrame,
    ) -> Result<GizmoBasis, String> {
        match frame {
            TransformFrame::World => Ok(GizmoBasis::default()),
            TransformFrame::Object if self.model.mesh_placement_active() => {
                Ok(GizmoBasis::default())
            }
            TransformFrame::Object => self.resolve_object_transform_frame(
                session,
                self.model
                    .placement_targets()
                    .ok_or("Select a transform target first")?,
            ),
            TransformFrame::Datum(datum) => {
                let frame = datum.frame();
                Ok(GizmoBasis {
                    axes: [frame.u, frame.v, frame.n],
                })
            }
            TransformFrame::Custom(basis) => Ok(basis),
            TransformFrame::Reference(reference) => {
                if session.document().get(reference).is_none() {
                    return Err(localization::localized_format!(
                        "The gizmo reference is missing. Choose another object or frame.",
                        "Das Bezugsobjekt fehlt. Wählen Sie ein anderes Objekt oder Koordinatensystem."
                    ));
                }
                self.resolve_object_transform_frame(session, &BTreeSet::from([reference]))
            }
        }
    }

    fn resolve_object_transform_frame(
        &self,
        session: &Session,
        objects: &BTreeSet<EntityId>,
    ) -> Result<GizmoBasis, String> {
        let scene = self
            .display_scene
            .as_deref()
            .ok_or("Wait for current native geometry")?;
        object_gizmo_basis(session.document(), session.revision(), scene, objects)
            .map(|resolved| resolved.basis)
    }

    pub(super) fn begin_gizmo_reference_pick(&mut self, session: &Session) {
        self.gizmo_reference_pick = Some(ReferencePick {
            session: session.stamp(),
            error: None,
        });
    }

    pub(super) fn reconcile_gizmo_reference_pick(&mut self, session: &Session) {
        if self
            .gizmo_reference_pick
            .as_ref()
            .is_some_and(|pick| pick.session != session.stamp() || !self.model.placement_active())
        {
            self.cancel_gizmo_reference_pick();
        }
    }

    pub(crate) fn cancel_gizmo_reference_pick(&mut self) -> bool {
        self.gizmo_reference_pick.take().is_some()
    }

    pub(crate) fn gizmo_reference_picking(&self) -> bool {
        self.gizmo_reference_pick.is_some()
    }

    pub(crate) fn gizmo_custom_orientation_open(&self) -> bool {
        self.model_coordinates.editing()
    }

    pub(super) fn gizmo_reference_viewport(
        &mut self,
        session: &Session,
        response: &egui::Response,
        rect: Rect,
    ) -> Option<Selection> {
        let candidate = self.gizmo_reference_at(session, response, rect);
        if candidate.is_ok() {
            response.ctx.set_cursor_icon(egui::CursorIcon::Crosshair);
        }
        if response.clicked() {
            let result = candidate.and_then(|id| {
                self.resolve_object_transform_frame(session, &BTreeSet::from([id]))?;
                Ok(id)
            });
            match result {
                Ok(reference) => {
                    self.model_coordinates.set_reference(reference);
                    self.gizmo_reference_pick = None;
                    response.ctx.request_repaint();
                    return Some(Selection::Part(reference));
                }
                Err(error) => {
                    if let Some(pick) = &mut self.gizmo_reference_pick {
                        pick.error = Some(localization::feedback(&error));
                    }
                }
            }
            return None;
        }
        candidate.ok().map(Selection::Part)
    }

    fn gizmo_reference_at(
        &self,
        session: &Session,
        response: &egui::Response,
        rect: Rect,
    ) -> Result<EntityId, String> {
        let scene = self
            .display_scene
            .as_deref()
            .filter(|scene| {
                scene.stamp().document == session.document().id()
                    && scene.stamp().revision == session.revision()
            })
            .ok_or("Wait for current native geometry")?;
        let hit = response
            .interact_pointer_pos()
            .filter(|_| response.clicked())
            .or_else(|| response.hover_pos())
            .and_then(|pointer| {
                scene.pick_screen_with(
                    self.camera,
                    rect,
                    pointer,
                    PickOptions {
                        filter: PickFilter::Parts,
                        include_hidden: false,
                        section: self.modeling_section(),
                    },
                )
            })
            .ok_or_else(|| {
                localization::localized_format!(
                    "Pick a visible Part or Instance.",
                    "Wählen Sie ein sichtbares Teil oder eine sichtbare Instanz."
                )
            })?;
        let targets = self
            .model
            .placement_targets()
            .ok_or("Select a transform target first")?;
        let candidate = session
            .document()
            .get(hit.instance)
            .map(|object| &object.data);
        if targets.contains(&hit.instance)
            || matches!(candidate, Some(EntityData::Instance { component, .. }) if targets.contains(component))
        {
            return Err(localization::localized_format!(
                "Pick an object outside the current transform selection.",
                "Wählen Sie ein Objekt außerhalb der Transformationsauswahl."
            ));
        }
        if !matches!(
            candidate,
            Some(EntityData::Part { .. } | EntityData::Instance { .. })
        ) {
            return Err(localization::localized_format!(
                "Pick a visible Part or Instance.",
                "Wählen Sie ein sichtbares Teil oder eine sichtbare Instanz."
            ));
        }
        Ok(hit.instance)
    }
}
