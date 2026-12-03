//! Source feature derivation stays inside the shared native command host.
use super::*;
use crate::{
    transfer::{TransferCaptureKind, TransferOutcome, TransferPick, TransferSelection},
    viewport::{PickFilter, PickOptions, Scene, SceneFeed, Selection},
};
use multicad_core::{
    model::OccurrencePath,
    project_file::ProjectResources,
    references::{AnalyticGeometry, GeometryIntent, TopologyKind},
};
use std::{collections::BTreeSet, sync::Arc};

pub(super) struct TransferSourceView {
    canonical: Arc<Scene>,
    pick: TransferPick,
    view: Arc<Scene>,
    camera: Camera,
}
impl SketchEditor {
    pub(super) fn selected_wood_screw(
        &self,
        session: &Session,
        feed: &SceneFeed,
    ) -> Option<OccurrencePath> {
        use multicad_core::model::{
            self, CustomConnectionHardwareParameters, MechanicalPartParameters,
        };

        let document = session.document();
        if !feed.is_current(document.id(), session.revision()) {
            return None;
        }
        let selected: BTreeSet<_> = self
            .tree_selection
            .iter()
            .copied()
            .chain(self.solid.selected_ids())
            .collect();
        if selected.is_empty() {
            return None;
        }
        let mut screws = feed
            .visible()?
            .assembly_evaluation()?
            .leaves
            .iter()
            .filter(|leaf| {
                if !selected.contains(&leaf.path.root) && !selected.contains(&leaf.component) {
                    return false;
                }
                let Some(EntityData::Part { features, .. }) =
                    document.get(leaf.component).map(|entity| &entity.data)
                else {
                    return false;
                };
                features.iter().any(|&feature| {
                    model::read_mechanical_part(document, feature).is_ok_and(|part| {
                        match part.parameters {
                            MechanicalPartParameters::WoodScrew { .. } => true,
                            MechanicalPartParameters::CustomConnection { parameters } => matches!(
                                *parameters,
                                CustomConnectionHardwareParameters::WoodScrew { .. }
                            ),
                            _ => false,
                        }
                    })
                })
            });
        let screw = screws.next()?;
        screws.next().is_none().then(|| screw.path.clone())
    }

    pub(super) fn begin_wood_pilot_transfer(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        feed: &SceneFeed,
        screw: OccurrencePath,
    ) -> Result<(), String> {
        if !self.modeling_available() || self.measurement.active() {
            return Err("Apply or cancel the active tool before creating a pilot hole".into());
        }
        let scene = feed
            .visible()
            .ok_or("Wait for the current screw geometry")?;
        self.finish()?;
        self.transfer
            .begin_wood_pilot(session, resources, scene, screw, Channel::Ui)?;
        self.transfer_source_view = None;
        self.message =
            "Pilot hole · choose the receiving face and enter the diameter and depth".into();
        Ok(())
    }
    pub fn set_transfer_backend(&mut self, backend: Box<dyn crate::viewport::SceneBackend>) {
        self.transfer.set_backend(backend);
    }
    pub fn has_transfer_backend(&self) -> bool {
        self.transfer.has_backend()
    }
    pub fn begin_transfer_tool(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        feed: &SceneFeed,
        channel: Channel,
    ) -> Result<(), String> {
        if !self.modeling_available() || self.measurement.active() {
            return Err("Apply or cancel the active tool before transferring features".into());
        }
        let document = session.document();
        let ids: BTreeSet<_> = self
            .tree_selection
            .iter()
            .copied()
            .chain(self.solid.selected_ids())
            .collect();
        let scene = feed
            .visible()
            .filter(|_| feed.is_current(document.id(), session.revision()));
        let paths: BTreeSet<OccurrencePath> = scene
            .and_then(|scene| scene.assembly_evaluation())
            .into_iter()
            .flat_map(|receipt| &receipt.leaves)
            .filter(|leaf| ids.contains(&leaf.path.root) || ids.contains(&leaf.component))
            .map(|leaf| leaf.path.clone())
            .collect();
        let feature = ids
            .iter()
            .copied()
            .find(|id| crate::transfer::TransferController::editable(document, *id));
        let source =
            (ids.len() == 1 && paths.len() == 1).then(|| paths.first().expect("one path").clone());
        let targets = if ids.len() > 1 {
            paths.into_iter().collect()
        } else {
            vec![]
        };
        self.finish()?;
        self.transfer.begin(
            session,
            resources,
            scene,
            TransferSelection {
                source,
                targets,
                feature,
            },
            channel,
        )?;
        self.transfer_source_view = None;
        self.message =
            "Transfer features · choose source geometry and receiving faces in the Inspector"
                .into();
        Ok(())
    }
    pub(super) fn begin_transfer_edit(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        feed: &SceneFeed,
        feature: EntityId,
        channel: Channel,
    ) -> Result<(), String> {
        if !self.modeling_available() || self.measurement.active() {
            return Err("Apply or cancel pending edits before editing a transfer".into());
        }
        self.finish()?;
        let scene = feed
            .visible()
            .filter(|_| feed.is_current(session.document().id(), session.revision()));
        self.transfer
            .begin_existing(session, resources, scene, feature, channel)?;
        self.transfer_source_view = None;
        Ok(())
    }
    pub(super) fn accept_transfer_outcome(&mut self, outcome: TransferOutcome) {
        self.tree_scene_stamp = None;
        self.solid.clear();
        match outcome {
            TransferOutcome::Applied { selected, label } => {
                self.tree_selection = selected.into_iter().collect();
                self.selected = None;
                self.message = crate::localization::localized_format!(
                    "{label} applied · one undoable source edit",
                    "{label} übernommen · ein rückgängig machbarer Bearbeitungsschritt"
                );
            }
            TransferOutcome::Cancelled => {
                self.message = "Transfer tool closed · document unchanged".into()
            }
            TransferOutcome::OpenModel => self.prerequisite_model_requested = true,
        }
    }
    pub(super) fn transfer_pick_scene(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
    ) -> Result<Option<Arc<Scene>>, String> {
        let Some(pick) = self.transfer.picker() else {
            if let Some(previous) = self.transfer_source_view.take() {
                self.camera = previous.camera;
                self.fit_requested = false;
            }
            return Ok(None);
        };
        let inspected = self.transfer.capture_scene(session, resources);
        let Some(canonical) = inspected.as_ref() else {
            return Ok(None);
        };
        if let Some(previous) = &self.transfer_source_view
            && previous.pick == pick
            && Arc::ptr_eq(&previous.canonical, canonical)
        {
            return Ok(Some(previous.view.clone()));
        }
        // A receiving producer is frozen before the machining operation. Its
        // current treated Part head must never replace that explicit source.
        let view = canonical.isolated_source(pick.producer)?;
        self.transfer_source_view = Some(TransferSourceView {
            canonical: canonical.clone(),
            pick,
            view: view.clone(),
            camera: self
                .transfer_source_view
                .as_ref()
                .map_or(self.camera, |previous| previous.camera),
        });
        self.fit_requested = true;
        Ok(Some(view))
    }
    pub(super) fn transfer_viewport(
        &mut self,
        response: &egui::Response,
        session: &Session,
        resources: &ProjectResources,
        rect: Rect,
    ) {
        let Some(pick) = self.transfer.picker() else {
            return;
        };
        let source = match self.transfer_pick_scene(session, resources) {
            Ok(Some(view)) => view,
            _ => return,
        };
        let Some(canonical) = self
            .transfer_source_view
            .as_ref()
            .map(|view| view.canonical.clone())
        else {
            return;
        };
        let Some(topology) = canonical.geometry_snapshot(pick.producer) else {
            return;
        };
        let eligible: BTreeSet<_> = topology
            .elements
            .iter()
            .filter(|element| match pick.kind {
                TransferCaptureKind::PlanarFace => {
                    matches!(element.geometry, Some(AnalyticGeometry::Plane { .. }))
                }
                TransferCaptureKind::CircularFeature
                    if self.transfer.is_wood_pilot()
                        && multicad_core::model::is_wood_screw_tip(element) =>
                {
                    true
                }
                TransferCaptureKind::CircularFeature => match element.geometry {
                    Some(AnalyticGeometry::CircularArc { sweep_rad, .. }) => {
                        (sweep_rad.abs() - std::f64::consts::TAU).abs() < 1e-9
                    }
                    None => element.key.kind == TopologyKind::Face,
                    _ => false,
                },
            })
            .map(|element| element.key)
            .collect();
        let hit = response.hover_pos().and_then(|pointer| {
            let filters: &[PickFilter] = match pick.kind {
                TransferCaptureKind::CircularFeature => &[PickFilter::Edges, PickFilter::Faces],
                TransferCaptureKind::PlanarFace => &[PickFilter::Faces],
            };
            filters.iter().find_map(|filter| {
                source.pick_screen_matching(
                    self.camera,
                    rect,
                    pointer,
                    PickOptions {
                        filter: *filter,
                        include_hidden: false,
                        section: None,
                    },
                    |instance, key| instance == pick.producer && eligible.contains(&key),
                )
            })
        });
        self.solid
            .highlight_reference(hit.as_ref().map(|hit| match hit.key.kind {
                TopologyKind::Face => Selection::Face {
                    instance: hit.instance,
                    ordinal: hit.key.ordinal,
                },
                TopologyKind::Edge => Selection::Edge {
                    instance: hit.instance,
                    ordinal: hit.key.ordinal,
                },
                TopologyKind::Vertex => Selection::Vertex {
                    instance: hit.instance,
                    ordinal: hit.key.ordinal,
                },
            }));
        if !response.clicked() {
            return;
        }
        let Some(hit) = hit else {
            self.message = match pick.kind {
                TransferCaptureKind::CircularFeature if self.transfer.is_wood_pilot() => "Choose the circular screw tip or cylindrical shank".into(),
                TransferCaptureKind::CircularFeature => "Choose a complete circular edge or cylindrical face; Preview checks its exact axis".into(),
                TransferCaptureKind::PlanarFace => "Choose a planar face on this explicit source producer".into(),
            };
            return;
        };
        match GeometryIntent::capture(&topology, hit.key).and_then(|intent| {
            self.transfer
                .set_capture(session, resources, &canonical, pick.lane, intent)
        }) {
            Ok(()) => {
                self.message =
                    "Transfer reference selected · native Preview validates the complete result"
                        .into()
            }
            Err(error) => self.message = error,
        }
    }

    pub(super) fn paint_wood_pilot_guides(
        &self,
        session: &Session,
        resources: &ProjectResources,
        presented: Option<&Scene>,
        painter: &egui::Painter,
        rect: Rect,
    ) {
        let Some(presented) = presented else { return };
        let project = |point: [f64; 3]| {
            let [x, y, _] = self.camera.project(point.map(|value| value as f32), rect);
            egui::pos2(x, y)
        };
        let color = egui::Color32::from_rgb(82, 205, 235);
        let stroke = egui::Stroke::new(1.75, color);
        let painter = painter.with_clip_rect(rect);
        for guide in self
            .transfer
            .wood_pilot_guides(session, resources, presented)
        {
            let frame = guide.rim;
            let center = project(frame.origin_mm);
            let normal = frame.normal();
            let half = (guide.radius_mm * 2.).max(12.);
            let ends = [-half, half]
                .map(|s| project(std::array::from_fn(|i| frame.origin_mm[i] + s * normal[i])));
            let ring: Vec<_> = (0..=32)
                .map(|step| {
                    let (sin, cos) =
                        (std::f64::consts::TAU * f64::from(step) / 32.).portable_sin_cos();
                    project(std::array::from_fn(|i| {
                        frame.origin_mm[i] + guide.radius_mm * (cos * frame.u[i] + sin * frame.v[i])
                    }))
                })
                .collect();
            if !center.is_finite() || ends.iter().chain(&ring).any(|p| !p.is_finite()) {
                continue;
            }
            painter.add(egui::Shape::line(ring, stroke));
            if (ends[0] - ends[1]).length_sq() < 36. {
                for axis in [egui::vec2(6., 0.), egui::vec2(0., 6.)] {
                    painter.line_segment([center - axis, center + axis], stroke);
                }
            } else {
                painter.line_segment(ends, stroke);
            }
            let receiver = &guide.receiver;
            painter.text(
                center + egui::vec2(9., -6.),
                egui::Align2::LEFT_BOTTOM,
                crate::localization::localized_format!(
                    "Screw axis · pilot hole in {receiver}",
                    "Schraubenachse · Vorbohrung in {receiver}"
                ),
                egui::FontId::proportional(12.),
                color,
            );
        }
    }
}
