//! A modeled source is repeated with its native component identity and size.
use super::super::{FormStamp, outline::OutlineEditor, route::RoutePanel};
use crate::{controls, egui, localization::text, viewport::Scene};
use multicad_core::{
    commands::Session,
    constraint_sketch::source::TYPE as CONSTRAINED_SKETCH_TYPE,
    document::{Document, EntityData, EntityId},
    model::{self, ModeledFenceLayout, ModeledFenceRequest, ModeledFenceSection, WallRoute},
    sketch::{Geometry, Sketch},
};
use std::{cell::RefCell, sync::Arc};

type DraftResult = Result<(ModeledFenceRequest, ModeledFenceLayout), String>;

#[derive(Default)]
pub(super) struct ModeledSectionPanel {
    pub selected: bool,
    pub route: RoutePanel,
    choices: Vec<(EntityId, String)>,
    component: Option<EntityId>,
    scene: Option<Arc<Scene>>,
    draft: RefCell<Option<(FormStamp, Arc<DraftResult>)>>,
}

impl ModeledSectionPanel {
    pub fn restore(&mut self, component: EntityId, route: WallRoute) {
        self.selected = true;
        self.component = Some(component);
        self.route.restore(Some(route));
    }

    pub fn sync_source(&mut self, document: &Document, assembly: EntityId) {
        self.choices = document
            .entities()
            .filter(|entity| {
                entity.id != assembly
                    && match &entity.data {
                        EntityData::Part { features, .. } => !features.is_empty(),
                        EntityData::Assembly { instances } => !instances.is_empty(),
                        _ => false,
                    }
            })
            .map(|entity| (entity.id, entity.name.clone()))
            .collect();
        self.choices.sort_by(|a, b| (&a.1, a.0).cmp(&(&b.1, b.0)));
        self.clear_draft();
    }

    pub fn sync_scene(&mut self, session: &Session, scene: Option<&Arc<Scene>>) -> bool {
        let scene = scene.filter(|scene| {
            scene.stamp().document == session.document().id()
                && scene.stamp().revision == session.revision()
                && scene.is_full_model()
                && scene
                    .model_evaluation()
                    .is_some_and(|info| session.source_hash().ok() == Some(info.source_hash))
        });
        let evidence = |scene: &Arc<Scene>| {
            scene.model_evaluation().map(|info| {
                let stamp = scene.stamp();
                (stamp.document, stamp.revision, info.source_hash)
            })
        };
        // Camera-driven display refinement can publish a new generation of
        // the same native source. Keep a ready preview across that refinement.
        if self.scene.as_ref().and_then(evidence) == scene.and_then(evidence) {
            return false;
        }
        self.scene = scene.cloned();
        self.clear_draft();
        true
    }

    pub fn applied_stale(&self, run: EntityId) -> Option<&str> {
        self.scene
            .as_ref()?
            .modeled_fence_evaluation(run)?
            .stale
            .as_deref()
    }

    pub fn clear_draft(&mut self) {
        *self.draft.get_mut() = None;
    }

    pub fn show_component(&mut self, ui: &mut egui::Ui) -> bool {
        let previous = self.component;
        let label = ui.label(text("Fence section"));
        egui::ComboBox::from_id_salt("modeled-fence-section")
            .selected_text(
                self.choices
                    .iter()
                    .find(|(id, _)| Some(*id) == self.component)
                    .map_or_else(|| text("Choose a section"), |(_, name)| name.as_str()),
            )
            .width(controls::inspector_width(ui))
            .show_ui(ui, |ui| {
                for (id, name) in &self.choices {
                    ui.selectable_value(&mut self.component, Some(*id), name);
                }
            })
            .response
            .labelled_by(label.id);
        if self.choices.is_empty() {
            ui.small(text(
                "Create a Part or Assembly, or add one to this project from Library.",
            ));
        } else {
            ui.small(text(
                "The section's local X axis follows the route. Its size stays fixed.",
            ));
        }
        self.component != previous
    }

    pub fn draft(&self, parent: &super::FencePanel, session: &Session) -> Arc<DraftResult> {
        if let Some((stamp, draft)) = &*self.draft.borrow()
            && *stamp == parent.stamp
        {
            return Arc::clone(draft);
        }
        let draft = Arc::new(self.build(parent, session));
        *self.draft.borrow_mut() = Some((parent.stamp, Arc::clone(&draft)));
        draft
    }

    fn build(&self, parent: &super::FencePanel, session: &Session) -> DraftResult {
        if parent.name.trim().is_empty() || parent.name.len() > 1000 {
            return Err("Fence name must contain 1-1000 bytes".into());
        }
        let component = self
            .component
            .ok_or("Choose a Part or Assembly for the fence section")?;
        if !self.choices.iter().any(|(id, _)| *id == component) {
            return Err("The selected fence section is no longer available".into());
        }
        let scene = self
            .scene
            .as_deref()
            .ok_or("Waiting for the current native model")?;
        let [bounds_min_mm, bounds_max_mm] = scene
            .native_instance_bounds(component)
            .ok_or("The selected fence section has no current native solid")?;
        let document = session.document();
        let level_mm = parent.level.map_or(Ok(0.), |id| {
            model::resolve_level(document, session.parameters(), id)
                .map(|level| level.elevation_mm)
                .map_err(|error| error.to_string())
        })?;
        let base_z_mm = level_mm
            + parent.base_z.resolve(document)?.value_in(
                multicad_core::parameters::Unit::Millimeter,
                Some(session.parameters()),
            )?;
        let section = ModeledFenceSection {
            bounds_min_mm,
            bounds_max_mm,
            base_z_mm,
        };
        let route = match self.route.request()? {
            Some(route) => route,
            None => straight_route(&parent.outline, document)?,
        };
        let route_curves = match &route {
            WallRoute::Drawn { curves } => curves.clone(),
            WallRoute::Sketch { sketch, curves } => {
                selected_curves(session, scene, *sketch, curves)?
            }
        };
        let resolved =
            model::resolve_wall_route(&route_curves).map_err(|error| error.to_string())?;
        let layout = model::layout_modeled_fence_route(&resolved, section)
            .map_err(|error| error.to_string())?;
        let request = ModeledFenceRequest {
            id: parent.run,
            assembly: parent.group,
            name: parent.name.clone(),
            component,
            route,
            section,
            route_curves,
        };
        Ok((request, layout))
    }
}

fn straight_route(outline: &OutlineEditor, document: &Document) -> Result<WallRoute, String> {
    let points = outline.positions(document)?;
    let ids = outline.vertex_ids();
    if ids.len() != points.len() || points.len() < 2 {
        return Err("Draw at least two route points".into());
    }
    let last = points.len() - usize::from(!outline.closed());
    let curves = (0..last)
        .map(|i| Geometry::Line {
            id: ids[i],
            a: points[i],
            b: points[(i + 1) % points.len()],
        })
        .collect();
    Ok(WallRoute::Drawn { curves })
}

fn selected_curves(
    session: &Session,
    scene: &Scene,
    sketch: EntityId,
    ids: &[EntityId],
) -> Result<Vec<Geometry>, String> {
    let document = session.document();
    let revision = session.revision();
    let references = scene.native_reference_report(session.source_hash()?);
    let (frame, geometry) = if matches!(document.get(sketch).map(|entity| &entity.data),
        Some(EntityData::Sketch { definition, .. }) if definition.type_id == CONSTRAINED_SKETCH_TYPE)
    {
        let solved = multicad_solver::evaluate_document_sketch_with_parameters(
            document,
            revision,
            sketch,
            references,
            session.parameters(),
        )
        .map_err(|error| error.to_string())?;
        (
            solved.frame,
            solved.geometry().map_err(|error| error.to_string())?,
        )
    } else {
        let (source, frame, _) = match references {
            Some(report) => Sketch::read_evaluated(document, sketch, revision, report),
            None => Sketch::read(document, sketch),
        }
        .map_err(|error| error.to_string())?;
        (frame, source.geometry)
    };
    model::resolve_modeled_fence_sketch_curves(&frame, &geometry, ids)
        .map_err(|error| error.to_string())
}
