//! Visual placement for the machining form: the receiving faces,
//! their local axes and the resolved cuts are drawn over the scene, and a
//! click on a visible face adds that Part and places the hole,
//! pocket, groove or shelf-pin row at the snapped face point. The Inspector
//! fields are the same values, so either can edit them.
use super::{GrooveMode, Kind, MachiningPanel, Side, drill_coordinates::DrillRow, field};
use crate::{
    egui,
    modeling::{
        TerminationViewport,
        panel_face::{self, FaceHit},
        placement::points::{self, SnapPoint},
    },
    viewport::{Hit, PickFilter, PickOptions, Scene},
    wood_navigation::Preset,
};
use multicad_core::{
    document::{Document, EntityId},
    model::{self, MachiningFace, PanelAxis, PanelEdgeName, RowEdge},
    parameters::{EvaluatedParameters, Unit},
    references::{AnalyticGeometry, ReferenceFrame},
    sketch::dot,
};
use multicad_precision::PortableMath as _;
use std::collections::BTreeMap;

/// Screen distance within which a click selects an existing hole.
const SELECT_PX: f32 = 8.;
const BOUNDARY_MM: f64 = 1e-4;
const GROOVE_SAME_FACE: &str = "Pick the groove end on the same panel face";

fn matching_plane(frame: &model::MachiningFaceFrame, plane: ReferenceFrame) -> bool {
    frame.local(plane.origin_mm).1.abs() <= BOUNDARY_MM
        && dot(frame.inward, plane.u).abs() <= 1e-6
        && dot(frame.inward, plane.v).abs() <= 1e-6
}

fn paint_positioned_groove(
    view: &TerminationViewport<'_>,
    frame: &model::MachiningFaceFrame,
    groove: &model::ResolvedRecess,
    color: egui::Color32,
) {
    let [start_left, end_left, end_right, start_right] = groove.outline.as_slice() else {
        return;
    };
    let midpoint = |a: &[f64; 2], b: &[f64; 2]| [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5];
    let start = midpoint(start_left, start_right);
    let end = midpoint(end_left, end_right);
    let (a, b) = (
        panel_face::on_screen(view, frame, start),
        panel_face::on_screen(view, frame, end),
    );
    view.painter.extend(egui::Shape::dashed_line(
        &[a, b],
        egui::Stroke::new(1.0, color),
        5.,
        3.,
    ));
    for (point, label) in [(a, "Start"), (b, "End")] {
        view.painter.circle_filled(point, 2.5, color);
        if a.distance(b) >= 70. {
            panel_face::label(
                view,
                point + egui::vec2(4., 7.),
                crate::localization::text(label),
                color,
            );
        }
    }
    let [length, width] = groove.size_mm;
    let depth = groove.depth_mm;
    panel_face::label(
        view,
        a + (b - a) * 0.5 + egui::vec2(4., -12.),
        &crate::localization::localized_format!(
            "{length:.1} × {width:.1} mm · Depth {depth:.1} mm",
            "{length:.1} × {width:.1} mm · Tiefe {depth:.1} mm"
        ),
        color,
    );
}

impl MachiningPanel {
    pub fn picking(&self) -> bool {
        self.place
    }

    pub(in crate::modeling) fn overlay_visible(&self) -> bool {
        self.picking() || self.positioned_groove_mode().is_some() || self.wood_pocket()
    }

    fn positioned_groove_mode(&self) -> Option<GrooveMode> {
        let mode = self.groove_placement.mode;
        (self.family == Some(Preset::Groove)
            && self.kind == Kind::Groove
            && mode != GrooveMode::FaceDimensions)
            .then_some(mode)
    }

    pub(in crate::modeling) fn coordinate_tool_active(&self) -> bool {
        (self.kind == Kind::Drill && self.family == Some(Preset::Drill))
            || self.positioned_groove_mode().is_some()
            || self.wood_pocket()
    }

    fn wood_pocket(&self) -> bool {
        self.kind == Kind::Pocket && self.family == Some(Preset::Pocket)
    }

    pub(in crate::modeling) fn coordinate_key(&mut self, switch_face: bool) -> bool {
        if !self.coordinate_tool_active() {
            return false;
        }
        if switch_face {
            self.side = if self.side == Side::Top {
                Side::Bottom
            } else {
                Side::Top
            };
            self.coordinate_face_locked = true;
            if self.positioned_groove_mode().is_some()
                && let Some((part, _)) = self.groove_face
            {
                self.groove_face = Some((part, self.coordinate_face()));
            }
            self.hover = None;
            self.pick_note = None;
            self.error = None;
            self.stamp.changed();
        } else {
            self.coordinate_entry.cycle_corner();
        }
        true
    }

    /// The Parts the current values cut, with the face each one is cut on,
    /// or why the values are refused for it.
    pub(super) fn resolved(
        &self,
        document: &Document,
        parameters: &EvaluatedParameters,
    ) -> Vec<(EntityId, Result<model::ResolvedMachining, String>)> {
        let request = self.request(document, true);
        self.targets
            .iter()
            .map(|&t| {
                let r = match &request {
                    Ok(c) => model::resolve_machining(document, parameters, &c.machining, t)
                        .map_err(|e| e.to_string()),
                    Err(e) => Err(e.clone()),
                };
                (t, r)
            })
            .collect()
    }
    /// Paint the targets and cuts, track the hovered face and apply a click.
    /// Returns true when a click changed the form.
    #[cfg(test)]
    pub fn viewport(
        &mut self,
        document: &Document,
        revision: u64,
        view: TerminationViewport<'_>,
    ) -> bool {
        self.viewport_with_snap(document, revision, view, None)
    }

    pub fn viewport_with_snap(
        &mut self,
        document: &Document,
        revision: u64,
        view: TerminationViewport<'_>,
        sketch_snap: Option<SnapPoint>,
    ) -> bool {
        let Ok(parameters) = multicad_core::parameters::evaluate(document) else {
            return false;
        };
        self.paint(document, &parameters, &view);
        if !self.place {
            self.hover = None;
            return false;
        }
        if self.kind == Kind::Rabbet
            && let Some(edge) = self.rabbet_edge(document, revision, &parameters, &view)
            && view.clicked
        {
            self.edge = edge;
            self.rabbet_edge_ready = true;
            self.pick_note = None;
            self.error = None;
            self.stamp.changed();
            return true;
        }
        let native_hit = self.native_face(document, revision, &parameters, &view);
        if self.positioned_groove_mode() == Some(GrooveMode::EdgeOffset)
            && let Some((part, face, edge)) =
                self.positioned_boundary_edge(document, revision, &parameters, &view, native_hit)
        {
            if !view.clicked {
                return false;
            }
            let previous_face = self.groove_face;
            let Some(changed_target) = self.choose_positioned_groove_face(part, face) else {
                return false;
            };
            let changed_edge = edge != self.groove_placement.edge;
            if changed_target || changed_edge {
                self.groove_placement.edge = edge;
                self.groove_placement.edge_extent = None;
                self.groove_placement.points = None;
            }
            self.pick_note = None;
            let changed = changed_target || changed_edge || self.groove_face != previous_face;
            if changed {
                self.error = None;
                self.stamp.changed();
            }
            return changed;
        }
        let reference_hit = self.coordinate_snap_to_selected(
            document,
            revision,
            &parameters,
            &view,
            native_hit.map(|hit| hit.part),
            sketch_snap,
        );
        self.hover = reference_hit.map(|(hit, _)| hit).or(native_hit);
        let Some(hit) = self.hover else {
            if self.kind == Kind::Drill
                && view.clicked
                && let Some(part) = panel_face::hovered_part(document, revision, &view)
                && model::member_feature(document, part).is_some()
            {
                self.pick_note = Some(match model::drill_target_box(document, &parameters, part) {
                    Ok(_) => "Choose a flat side or square end of the batten".into(),
                    Err(error) => error.to_string(),
                });
            } else if view.clicked {
                self.pick_note = Some("Choose a planar workpiece face in the viewport".into());
            }
            return false;
        };
        let snap = reference_hit.map(|(_, point)| (point, hit.at)).or_else(|| {
            if self.wood_pocket() && matches!(self.targets.as_slice(), [part] if *part != hit.part)
            {
                return None;
            }
            self.coordinate_snap(&view, &hit, sketch_snap)
        });
        let at = snap.map_or_else(|| self.snapped(&hit), |(_, at)| at);
        let entry_frame = self.reference_frame(hit.frame);
        let (entry_at, _) = entry_frame.local(hit.frame.point(at));
        let front = panel_face::faces_viewer(&view, &hit.frame);
        let highlight = if front {
            panel_face::HOVER
        } else {
            panel_face::far_side(panel_face::HOVER)
        };
        panel_face::outline(&view, &hit.frame, highlight);
        panel_face::axes(&view, &entry_frame);
        panel_face::offsets(&view, &entry_frame, entry_at);
        if let Some((point, _)) = snap
            && let Some([source, target]) =
                view.camera
                    .segment(point.shown, hit.frame.point(at), view.rect)
            && source.distance(target) > 2.
        {
            view.painter.extend(egui::Shape::dashed_line(
                &[source, target],
                egui::Stroke::new(1., highlight),
                5.,
                3.,
            ));
        }
        let p = panel_face::on_screen(&view, &hit.frame, at);
        if self.positioned_groove_mode() == Some(GrooveMode::Points)
            && self.positioned_groove_face() == Some((hit.part, hit.face))
            && let Some(start) = self.groove_placement.first_point
        {
            let start = panel_face::on_screen(&view, &hit.frame, start);
            view.painter
                .line_segment([start, p], egui::Stroke::new(1.5, highlight));
        }
        // The feature the click would place, red where it would leave the face.
        let pocket = self.hover_pocket(document, &parameters, &hit, at);
        let problem = if self.positioned_groove_mode() == Some(GrooveMode::Points)
            && self.groove_placement.first_point.is_some()
            && self.positioned_groove_face() != Some((hit.part, hit.face))
        {
            Some(crate::localization::text(GROOVE_SAME_FACE).into())
        } else {
            match &pocket {
                Some(Ok(_)) => None,
                Some(Err(error)) => Some(crate::localization::feedback(error)),
                None => self.hover_problem(document, &parameters, &hit, at),
            }
        };
        let color = if problem.is_some() {
            panel_face::INVALID
        } else {
            highlight
        };
        if let Some(Ok(pocket)) = pocket {
            for recess in &pocket.recesses {
                panel_face::polygon(&view, &pocket.frame, &recess.outline, color);
            }
        }
        if let Some(d) = self.hover_diameter(document, &parameters) {
            panel_face::circle(&view, &hit.frame, at, d, color);
        } else {
            view.painter
                .circle_stroke(p, 4., egui::Stroke::new(2., color));
        }
        let name = document.get(hit.part).map_or("", |e| e.name.as_str());
        panel_face::label(
            &view,
            p + egui::vec2(8., -8.),
            &match &problem {
                Some(problem) => problem.clone(),
                None => {
                    let face = crate::localization::text(panel_face::face_label(hit.face));
                    let mut label =
                        format!("{name} · {face} · ({:.1}, {:.1})", entry_at[0], entry_at[1]);
                    if let Some((point, _)) = snap {
                        label.push_str(" · ");
                        label.push_str(crate::localization::text(point.label));
                    }
                    label
                }
            },
            color,
        );
        if !view.clicked {
            return false;
        }
        let pointer = view.pointer.unwrap_or(p);
        let changed = self.click(document, &parameters, hit, at, |frame, q| {
            panel_face::on_screen(&view, frame, q).distance(pointer)
        });
        if changed {
            self.stamp.changed();
            self.error = None;
        }
        changed
    }

    pub(in crate::modeling) fn command_machining(
        &mut self,
        document: &Document,
        parameters: &EvaluatedParameters,
        scene: &Scene,
        hit: &Hit,
        at: Option<[f64; 2]>,
    ) -> Result<(), String> {
        let mut face = self
            .native_face_from_hit(document, parameters, scene, hit)
            .ok_or("Choose a supported flat face on the workpiece")?;
        if let Some(at) = at {
            if at
                .iter()
                .zip(face.frame.size)
                .any(|(v, max)| !v.is_finite() || !(0.0..=max).contains(v))
            {
                return Err("Choose U and V within the workpiece face".into());
            }
            face.at = at;
        }
        let at = face.at;
        if !self.click(document, parameters, face, at, |_, p| {
            if p == at { 0. } else { f32::INFINITY }
        }) {
            return Err(self
                .pick_note
                .clone()
                .unwrap_or_else(|| "This operation cannot use that point".into()));
        }
        self.stamp.changed();
        self.error = None;
        Ok(())
    }

    fn native_face(
        &self,
        document: &Document,
        revision: u64,
        parameters: &EvaluatedParameters,
        view: &TerminationViewport<'_>,
    ) -> Option<FaceHit> {
        let hit = panel_face::current_surface_hit(document, revision, view)?;
        self.native_face_from_hit(document, parameters, view.scene?, &hit)
    }

    fn native_face_from_hit(
        &self,
        document: &Document,
        parameters: &EvaluatedParameters,
        scene: &Scene,
        hit: &Hit,
    ) -> Option<FaceHit> {
        hit.intent.as_ref()?;
        let AnalyticGeometry::Plane { frame: plane } = scene.analytic_hit(hit)? else {
            return None;
        };
        let target = self.target_box(document, parameters, hit.instance)?;
        let hit =
            panel_face::locate_in_box_matching(hit.instance, hit.point_mm, &target, |frame| {
                matching_plane(frame, plane)
            })?;
        if self.coordinate_tool_active() && self.coordinate_face_locked {
            if !matches!(hit.face, MachiningFace::Top | MachiningFace::Bottom) {
                return self.positioned_groove_mode().is_some().then_some(hit);
            }
            let face = self.coordinate_face();
            let frame = model::panel_face_frame(&target, face);
            return Some(FaceHit { face, frame, ..hit });
        }
        Some(hit)
    }

    fn coordinate_face(&self) -> MachiningFace {
        match self.side {
            Side::Bottom => MachiningFace::Bottom,
            Side::Edge => MachiningFace::Edge { edge: self.edge },
            Side::Top | Side::Inside => MachiningFace::Top,
        }
    }

    fn positioned_groove_face(&self) -> Option<(EntityId, MachiningFace)> {
        self.groove_face.map(|(part, face)| {
            let face = if self.coordinate_face_locked {
                self.coordinate_face()
            } else {
                face
            };
            (part, face)
        })
    }

    /// A hovered reference can obscure the selected receiving panel. Only a
    /// real snap on an exact current face can place a point in this case.
    fn coordinate_snap_to_selected(
        &self,
        document: &Document,
        revision: u64,
        parameters: &EvaluatedParameters,
        view: &TerminationViewport<'_>,
        hovered_part: Option<EntityId>,
        sketch_snap: Option<SnapPoint>,
    ) -> Option<(FaceHit, SnapPoint)> {
        let [part] = self.targets.as_slice() else {
            return None;
        };
        if !self.coordinate_tool_active() || Some(*part) == hovered_part {
            return None;
        }
        let scene = view.scene?;
        if scene.stamp().document != document.id()
            || scene.stamp().revision != revision
            || !scene.displays_instance(*part)
        {
            return None;
        }
        let target = self.target_box(document, parameters, *part)?;
        let mut face = self.coordinate_face();
        if self.wood_pocket()
            && !self.coordinate_face_locked
            && let Some(pointer) = view.pointer
            && let Some(ray) = view.camera.ray(pointer, view.rect)
            && let Some(actual) = scene.pick_face_on_instance(ray, view.section, *part)
        {
            let actual = self.native_face_from_hit(document, parameters, scene, &actual)?;
            if !matches!(actual.face, MachiningFace::Top | MachiningFace::Bottom) {
                return None;
            }
            face = actual.face;
        }
        let frame = model::panel_face_frame(&target, face);
        let mut hit = FaceHit {
            part: *part,
            face,
            frame,
            at: [0.; 2],
        };
        let (point, at) = self.coordinate_snap(view, &hit, sketch_snap)?;
        if !scene.topology_snapshot(*part)?.elements.iter().any(|e| {
            matches!(e.geometry, Some(AnalyticGeometry::Plane { frame: plane })
                if matching_plane(&frame, plane))
        }) {
            return None;
        }
        hit.at = at;
        Some((hit, point))
    }

    /// The entry corner changes the displayed axes and distances, while a
    /// saved hole always uses the receiving face's canonical (u, v).
    fn reference_frame(&self, face: model::MachiningFaceFrame) -> model::MachiningFaceFrame {
        if !self.coordinate_tool_active() {
            return face;
        }
        let corner = self.coordinate_entry.corner_offset(face.size);
        model::MachiningFaceFrame {
            origin: face.point(corner),
            a: if corner[0] == 0. {
                face.a
            } else {
                face.a.map(|v| -v)
            },
            b: if corner[1] == 0. {
                face.b
            } else {
                face.b.map(|v| -v)
            },
            ..face
        }
    }

    fn coordinate_snap(
        &self,
        view: &TerminationViewport<'_>,
        hit: &FaceHit,
        sketch_snap: Option<SnapPoint>,
    ) -> Option<(SnapPoint, [f64; 2])> {
        if !self.coordinate_tool_active() {
            return None;
        }
        let pointer = view.pointer?;
        let scene = view.scene?;
        let centers = scene.instances().iter().filter_map(|instance| {
            let [low, high] = scene.native_instance_bounds(instance.id)?;
            let canonical = std::array::from_fn(|i| (low[i] + high[i]) * 0.5);
            Some(SnapPoint {
                owner: Some(instance.id),
                canonical,
                shown: canonical,
                label: "Object center",
            })
        });
        let candidates: Vec<_> = sketch_snap
            .into_iter()
            .chain(centers)
            .filter(|point| {
                let (at, _) = hit.frame.local(point.canonical);
                (0..2).all(|axis| (0. ..=hit.frame.size[axis]).contains(&at[axis]))
                    && view.section.is_none_or(|plane| {
                        plane.contains(point.shown) && plane.contains(hit.frame.point(at))
                    })
            })
            .collect();
        let (point, _) = points::nearest(view.camera, view.rect, pointer, &candidates)?;
        Some((point, hit.frame.local(point.canonical).0))
    }

    fn rabbet_edge(
        &self,
        document: &Document,
        revision: u64,
        parameters: &EvaluatedParameters,
        view: &TerminationViewport<'_>,
    ) -> Option<PanelEdgeName> {
        let (part, face) = self.rabbet_face?;
        if !self.targets.contains(&part) {
            return None;
        }
        Self::native_boundary_edge(document, revision, parameters, view, part, face)
    }

    fn positioned_boundary_edge(
        &self,
        document: &Document,
        revision: u64,
        parameters: &EvaluatedParameters,
        view: &TerminationViewport<'_>,
        hovered: Option<FaceHit>,
    ) -> Option<(EntityId, MachiningFace, PanelEdgeName)> {
        let part = self
            .positioned_groove_face()
            .map(|(part, _)| part)
            .or(match self.targets.as_slice() {
                [part] => Some(*part),
                _ => None,
            })
            .or_else(|| hovered.map(|hit| hit.part))?;
        let face = self
            .positioned_groove_face()
            .filter(|(receiver, _)| *receiver == part)
            .map(|(_, face)| face)
            .or_else(|| {
                hovered
                    .filter(|hit| {
                        hit.part == part
                            && matches!(hit.face, MachiningFace::Top | MachiningFace::Bottom)
                    })
                    .map(|hit| hit.face)
            })
            .unwrap_or_else(|| self.coordinate_face());
        Self::native_boundary_edge(document, revision, parameters, view, part, face)
            .map(|edge| (part, face, edge))
    }

    fn native_boundary_edge(
        document: &Document,
        revision: u64,
        parameters: &EvaluatedParameters,
        view: &TerminationViewport<'_>,
        part: EntityId,
        face: MachiningFace,
    ) -> Option<PanelEdgeName> {
        let scene = view.scene?;
        if scene.stamp().document != document.id() || scene.stamp().revision != revision {
            return None;
        }
        let frame = panel_face::frame(document, parameters, part, face)?;
        let topology = scene.topology_snapshot(part)?;
        let edges = topology
            .elements
            .iter()
            .filter_map(|element| {
                let AnalyticGeometry::Line { a_mm, b_mm } = element.geometry? else {
                    return None;
                };
                let (a, a_depth) = frame.local(a_mm);
                let (b, b_depth) = frame.local(b_mm);
                if a_depth.abs() > BOUNDARY_MM || b_depth.abs() > BOUNDARY_MM {
                    return None;
                }
                let on_boundary = |i: usize, value: f64| {
                    (a[i] - value).abs() <= BOUNDARY_MM
                        && (b[i] - value).abs() <= BOUNDARY_MM
                        && [a[1 - i], b[1 - i]]
                            .into_iter()
                            .all(|v| (-BOUNDARY_MM..=frame.size[1 - i] + BOUNDARY_MM).contains(&v))
                        && (a[1 - i] - b[1 - i]).abs() > BOUNDARY_MM
                };
                [
                    (0, 0., PanelEdgeName::UStart),
                    (0, frame.size[0], PanelEdgeName::UEnd),
                    (1, 0., PanelEdgeName::VStart),
                    (1, frame.size[1], PanelEdgeName::VEnd),
                ]
                .into_iter()
                .find(|&(axis, value, _)| on_boundary(axis, value))
                .map(|(_, _, edge)| (element.key, (edge, a, b)))
            })
            .collect::<BTreeMap<_, _>>();
        let pointer = view.pointer.filter(|p| view.rect.contains(*p))?;
        let hit = scene.pick_screen_matching(
            view.camera,
            view.rect,
            pointer,
            PickOptions {
                filter: PickFilter::Edges,
                include_hidden: false,
                section: view.section,
            },
            |id, key| id == part && edges.contains_key(&key),
        )?;
        hit.intent.as_ref()?;
        let &(edge, a, b) = edges.get(&hit.key)?;
        view.painter.line_segment(
            [
                panel_face::on_screen(view, &frame, a),
                panel_face::on_screen(view, &frame, b),
            ],
            egui::Stroke::new(3., panel_face::HOVER),
        );
        Some(edge)
    }
    /// Face points snap to whole millimeters and the face edges and center
    /// lines.
    fn snapped(&self, hit: &FaceHit) -> [f64; 2] {
        panel_face::snap(hit.at, hit.frame.size, 1., 5.)
    }
    fn target_box(
        &self,
        document: &Document,
        parameters: &EvaluatedParameters,
        part: EntityId,
    ) -> Option<model::PanelBox> {
        if self.kind == Kind::Drill {
            model::drill_target_box(document, parameters, part).ok()
        } else {
            model::machining_panel_box(document, parameters, part).ok()
        }
    }
    fn mm(
        field: &super::DimensionField,
        document: &Document,
        p: &EvaluatedParameters,
    ) -> Option<f64> {
        field
            .resolve(document)
            .ok()
            .and_then(|d| d.value_in(Unit::Millimeter, Some(p)).ok())
    }
    /// The hole diameter a drilling click would place.
    fn hover_diameter(&self, document: &Document, p: &EvaluatedParameters) -> Option<f64> {
        if self.kind != Kind::Drill {
            return None;
        }
        self.selected_hole
            .and_then(|i| self.drill_rows().ok()?.get(i)?.diameter)
            .or_else(|| Self::mm(&self.diameter, document, p))
    }

    /// Resolve the same pocket as Apply, translated to the pointer's
    /// candidate center on the exact receiving face.
    fn hover_pocket(
        &self,
        document: &Document,
        parameters: &EvaluatedParameters,
        hit: &FaceHit,
        at: [f64; 2],
    ) -> Option<Result<model::ResolvedMachining, String>> {
        if !self.wood_pocket()
            || self.suppressed
            || !matches!(hit.face, MachiningFace::Top | MachiningFace::Bottom)
        {
            return None;
        }
        let mut machining = self.request(document, true).ok()?.machining;
        match &mut machining.kind {
            model::MachiningKind::Pocket { center, .. }
            | model::MachiningKind::PositionedPocket { center, .. } => {
                *center = at.map(model::length);
            }
            _ => return None,
        }
        machining.face = hit.face;
        machining.targets = vec![hit.part];
        Some(
            model::resolve_machining(document, parameters, &machining, hit.part)
                .map_err(|error| error.to_string()),
        )
    }

    /// Why a click at `at` would place a hole or pocket off the face.
    pub(super) fn hover_problem(
        &self,
        document: &Document,
        p: &EvaluatedParameters,
        hit: &FaceHit,
        at: [f64; 2],
    ) -> Option<String> {
        let half = match self.kind {
            Kind::Drill => {
                let r = self.hover_diameter(document, p)? / 2.;
                [r, r]
            }
            Kind::Pocket => [
                Self::mm(&self.size[0], document, p)? / 2.,
                Self::mm(&self.size[1], document, p)? / 2.,
            ],
            _ => return None,
        };
        let size = hit.frame.size;
        let off = (0..2).any(|k| at[k] - half[k] < -1e-6 || at[k] + half[k] > size[k] + 1e-6);
        off.then(|| {
            crate::localization::localized_format!(
                "Outside the {:.0} × {:.0} mm face here; move inward",
                "Außerhalb der Fläche ({:.0} × {:.0} mm) · weiter nach innen bewegen",
                size[0],
                size[1]
            )
        })
    }
    /// The selected hole's coordinates, editable in the Inspector.
    pub(super) fn show_selected_hole(&mut self, ui: &mut egui::Ui) -> bool {
        let Some(i) = self.selected_hole else {
            ui.small(crate::localization::text(
                "Click a face to add a hole. Click an existing hole to select and move it.",
            ));
            return false;
        };
        let Ok(mut holes) = self.drill_rows() else {
            return false;
        };
        let Some(row) = holes.get_mut(i) else {
            self.selected_hole = None;
            return false;
        };
        let mut changed = false;
        ui.label(crate::localization::localized_format!(
            "Hole {} (the next face click moves it)",
            "Bohrung {} (der nächste Klick auf die Fläche verschiebt sie)",
            i + 1
        ));
        ui.horizontal(|ui| {
            ui.label("u");
            changed |= ui
                .add(
                    egui::DragValue::new(&mut row.at[0])
                        .speed(0.5)
                        .suffix(" mm"),
                )
                .changed();
            ui.label("v");
            changed |= ui
                .add(
                    egui::DragValue::new(&mut row.at[1])
                        .speed(0.5)
                        .suffix(" mm"),
                )
                .changed();
        });
        let mut remove = false;
        ui.horizontal(|ui| {
            remove = ui
                .small_button(crate::localization::text("Delete hole"))
                .clicked();
            if ui
                .small_button(crate::localization::text("Add holes"))
                .clicked()
            {
                self.selected_hole = None;
            }
        });
        if remove {
            holes.remove(i);
            self.selected_hole = None;
            self.store_drill_rows(&holes);
            return true;
        }
        if changed {
            self.store_drill_rows(&holes);
        }
        changed
    }
    fn paint(
        &self,
        document: &Document,
        parameters: &EvaluatedParameters,
        view: &TerminationViewport<'_>,
    ) {
        for (k, (part, resolved)) in self.resolved(document, parameters).into_iter().enumerate() {
            let name = document.get(part).map_or(String::new(), |e| e.name.clone());
            match resolved {
                Ok(r) => {
                    // The overlay is drawn above the model; a cut face seen
                    // from behind is faded and named so, not shown as visible.
                    let front = panel_face::faces_viewer(view, &r.frame);
                    let tone = |c| if front { c } else { panel_face::far_side(c) };
                    panel_face::outline(view, &r.frame, tone(panel_face::TARGET));
                    if k == 0 && self.hover.is_none() && front {
                        panel_face::axes(view, &self.reference_frame(r.frame));
                    }
                    panel_face::label(
                        view,
                        panel_face::on_screen(view, &r.frame, [0., r.frame.size[1]]),
                        &format!(
                            "{name} · {}{}",
                            panel_face::face_label(r.face),
                            if front { "" } else { " (far side)" }
                        ),
                        tone(panel_face::TARGET),
                    );
                    for (i, h) in r.holes.iter().enumerate() {
                        let color = if self.kind == Kind::Drill && self.selected_hole == Some(i) {
                            panel_face::HOVER
                        } else {
                            panel_face::CUT
                        };
                        panel_face::circle(view, &r.frame, h.at, h.diameter_mm, tone(color));
                    }
                    for x in &r.recesses {
                        let color = tone(panel_face::CUT);
                        panel_face::polygon(view, &r.frame, &x.outline, color);
                        if self.positioned_groove_mode().is_some() {
                            paint_positioned_groove(view, &r.frame, x, color);
                        }
                    }
                }
                Err(error) => {
                    let face = match self.side {
                        Side::Bottom => MachiningFace::Bottom,
                        Side::Edge => MachiningFace::Edge { edge: self.edge },
                        _ => MachiningFace::Top,
                    };
                    if let Some(target) = self.target_box(document, parameters, part) {
                        let frame = model::panel_face_frame(&target, face);
                        if let Some(start) = self.groove_placement.first_point
                            && self.positioned_groove_mode() == Some(GrooveMode::Points)
                            && self.positioned_groove_face() == Some((part, face))
                        {
                            let color = if panel_face::faces_viewer(view, &frame) {
                                panel_face::TARGET
                            } else {
                                panel_face::far_side(panel_face::TARGET)
                            };
                            panel_face::outline(view, &frame, color);
                            let start = panel_face::on_screen(view, &frame, start);
                            view.painter.circle_filled(start, 3.5, color);
                            panel_face::label(
                                view,
                                start + egui::vec2(4., 7.),
                                crate::localization::text("Start"),
                                color,
                            );
                        } else {
                            panel_face::outline(view, &frame, panel_face::INVALID);
                            panel_face::label(
                                view,
                                panel_face::on_screen(view, &frame, [0., frame.size[1]]),
                                &format!("{name}: {error}"),
                                panel_face::INVALID,
                            );
                        }
                    }
                }
            }
        }
    }
    /// Apply a face click: add the Part as a target, take its face, then
    /// place the feature at `at` in that face's coordinates. `distance`
    /// measures the screen distance from the pointer to a face point.
    pub(super) fn click(
        &mut self,
        document: &Document,
        parameters: &EvaluatedParameters,
        hit: FaceHit,
        at: [f64; 2],
        distance: impl Fn(&model::MachiningFaceFrame, [f64; 2]) -> f32,
    ) -> bool {
        self.pick_note = None;
        if let Some(mode) = self.positioned_groove_mode() {
            return self.click_positioned_groove(mode, hit, at);
        }
        let drilling = matches!(self.kind, Kind::Drill | Kind::Hardware);
        if matches!(hit.face, MachiningFace::Edge { .. }) && !drilling {
            self.pick_note = Some(crate::localization::localized_format!(
                "{} are cut into a top, bottom or inside face; click the face of {name}",
                "{} werden in die Ober-, Unter- oder Innenseite geschnitten. Eine Fläche von {name} anklicken.",
                crate::localization::text(self.kind_noun()),
                name = document
                    .get(hit.part)
                    .map_or("", |entity| entity.name.as_str()),
            ));
            return false;
        }
        if let Some(end) = self.groove_end_pick {
            if self.groove_face != Some((hit.part, hit.face)) {
                self.pick_note = Some("Pick the stopped end on the selected face".into());
                return false;
            }
            let axis = usize::from(self.along == PanelAxis::V);
            let along = (hit.at[axis] * 10.).round() / 10.;
            let span = hit.frame.size[axis];
            if along <= BOUNDARY_MM || along >= span - BOUNDARY_MM {
                self.pick_note = Some("Pick a stopped end inside the face".into());
                return false;
            }
            self.groove_insets[end] = field(if end == 0 { along } else { span - along });
            self.groove_end_pick = None;
            return true;
        }
        let mut drill_rows = if self.kind == Kind::Drill {
            match self.drill_rows() {
                Ok(rows) => rows,
                Err(error) => {
                    self.pick_note = Some(error);
                    return false;
                }
            }
        } else {
            Vec::new()
        };
        let name = document.get(hit.part).map_or_else(
            || crate::localization::text("This Part").into(),
            |e| e.name.clone(),
        );
        if !self.targets.contains(&hit.part) {
            if self.existing.is_some() {
                self.pick_note = Some(crate::localization::localized_format!(
                    "{name} is not a target of this operation; its target Parts are fixed",
                    "{name} ist kein Ziel dieser Bearbeitung. Die Zielbauteile sind festgelegt."
                ));
                return false;
            }
            self.targets.push(hit.part);
            if self.kind == Kind::ShelfPins && self.side == Side::Inside {
                self.add_pin_partners(document);
            }
        }
        self.pin_inferred_targets.retain(|part| *part != hit.part);
        if self.clear_initial_batten_hole(document) {
            drill_rows.clear();
        }
        if self.side == Side::Inside && self.has_batten_target(document) {
            self.side = Side::Top;
        }
        let shelf_pin_inside = self.kind == Kind::ShelfPins
            && (self.targets.len() > 1
                || model::panel_feature(document, hit.part)
                    .and_then(|feature| model::read_panel(document, feature).ok())
                    .is_some_and(|panel| {
                        matches!(
                            panel.source,
                            model::PanelSource::Carcass { .. } | model::PanelSource::WoodBox { .. }
                        )
                    }));
        let keep_inside = self.side == Side::Inside && (self.family.is_none() || shelf_pin_inside);
        match (self.side, hit.face) {
            (_, MachiningFace::Edge { edge }) => {
                self.side = Side::Edge;
                self.edge = edge;
            }
            // Inside keeps choosing each panel's inner face; top and bottom
            // share the panel (u, v) coordinates, so the point is the same.
            (Side::Inside, _) if keep_inside => {}
            (_, face) => {
                self.side = if face == MachiningFace::Bottom {
                    Side::Bottom
                } else {
                    Side::Top
                };
            }
        }
        let size = hit.frame.size;
        match self.kind {
            Kind::Drill => {
                if self.coordinate_tool_active() && self.initial_hole {
                    self.store_drill_rows(&[DrillRow::new(at)]);
                    return true;
                }
                let mut holes = drill_rows;
                let near = holes
                    .iter()
                    .position(|hole| distance(&hit.frame, hole.at) <= SELECT_PX);
                match (near, self.selected_hole) {
                    (Some(i), _) => {
                        self.selected_hole = Some(i);
                        return true;
                    }
                    (None, Some(i)) if i < holes.len() => holes[i].at = at,
                    _ => holes.push(DrillRow::new(at)),
                }
                self.store_drill_rows(&holes);
            }
            Kind::Pocket | Kind::ElongatedHole => self.center = [field(at[0]), field(at[1])],
            Kind::Hardware => self.at = [field(at[0]), field(at[1])],
            Kind::Groove | Kind::StoppedGroove => {
                self.groove_face = Some((hit.part, hit.face));
                let width = self
                    .width
                    .resolve(document)
                    .ok()
                    .and_then(|d| d.value_in(Unit::Millimeter, Some(parameters)).ok())
                    .unwrap_or(0.);
                let across = if self.along == PanelAxis::U {
                    at[1]
                } else {
                    at[0]
                };
                self.offset = field((across - width / 2.).max(0.));
            }
            Kind::Rabbet => {
                self.rabbet_face = Some((hit.part, hit.face));
                self.rabbet_edge_ready = false;
            }
            Kind::ShelfPins => {
                let (c, across) = match self.pin_along {
                    PanelAxis::U => (at[1], size[1]),
                    PanelAxis::V => (at[0], size[0]),
                };
                if let Some((from, offset)) = self.pin_rows.get_mut(self.active_row) {
                    *offset = field(match from {
                        RowEdge::Start => c,
                        RowEdge::End => across - c,
                    });
                }
            }
        }
        true
    }

    fn choose_positioned_groove_face(
        &mut self,
        part: EntityId,
        face: MachiningFace,
    ) -> Option<bool> {
        let side = match face {
            MachiningFace::Top => Side::Top,
            MachiningFace::Bottom => Side::Bottom,
            _ => {
                self.pick_note = Some("Choose the top or bottom face of the panel".into());
                return None;
            }
        };
        if self.existing.is_some() && self.targets.as_slice() != [part] {
            self.pick_note = Some("Choose the panel that owns this groove".into());
            return None;
        }
        let changed = self.targets.as_slice() != [part] || self.side != side;
        self.targets.clear();
        self.targets.push(part);
        self.side = side;
        self.groove_face = Some((part, face));
        Some(changed)
    }

    fn click_positioned_groove(&mut self, mode: GrooveMode, hit: FaceHit, at: [f64; 2]) -> bool {
        if self.groove_placement.first_point.is_some()
            && self.positioned_groove_face() != Some((hit.part, hit.face))
        {
            self.pick_note = Some(GROOVE_SAME_FACE.into());
            return false;
        }
        let Some(changed_target) = self.choose_positioned_groove_face(hit.part, hit.face) else {
            return false;
        };
        if mode == GrooveMode::EdgeOffset {
            if changed_target {
                self.groove_placement.points = None;
                self.groove_placement.edge_extent = None;
            }
            self.pick_note = Some("Choose a straight panel boundary edge".into());
            return changed_target;
        }
        if let Some(start) = self.groove_placement.first_point {
            if (start[0] - at[0]).portable_hypot(start[1] - at[1]) <= BOUNDARY_MM {
                self.pick_note = Some("Choose a groove end different from the start".into());
                return false;
            }
            self.groove_placement.points = Some([start, at]);
            self.groove_placement.first_point = None;
        } else {
            self.groove_placement.points = None;
            self.groove_placement.first_point = Some(at);
        }
        true
    }
    fn kind_noun(&self) -> &'static str {
        match self.kind {
            Kind::Groove | Kind::StoppedGroove => "Grooves",
            Kind::Rabbet => "Rabbets",
            Kind::Pocket => "Pockets",
            Kind::ShelfPins => "Shelf-pin rows",
            Kind::Drill | Kind::ElongatedHole | Kind::Hardware => "Holes",
        }
    }
    #[cfg(test)]
    pub(super) fn hole_points(&self) -> Vec<[f64; 2]> {
        self.drill_rows()
            .unwrap_or_default()
            .into_iter()
            .map(|hole| hole.at)
            .collect()
    }
    /// Inspector controls of the System 32 shelf-pin rows.
    pub(super) fn show_shelf_pins(&mut self, ui: &mut egui::Ui, document: &Document) -> bool {
        let mut changed = false;
        ui.small(crate::localization::text("Rows of blind shelf-pin holes on each target's face, every pitch along the row. Opposite sides targeted together get the same rows, so a shelf sits level on matching pins."));
        ui.horizontal(|ui| {
            changed |= ui
                .radio_value(
                    &mut self.pin_along,
                    PanelAxis::V,
                    crate::localization::text("Rows along width (v)"),
                )
                .changed();
            changed |= ui
                .radio_value(
                    &mut self.pin_along,
                    PanelAxis::U,
                    crate::localization::text("Rows along length (u)"),
                )
                .changed();
        });
        let mut remove = None;
        for (i, (from, offset)) in self.pin_rows.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                ui.radio_value(
                    &mut self.active_row,
                    i,
                    crate::localization::localized_format!("Row {}", "Reihe {}", i + 1),
                )
                .on_hover_text(crate::localization::text(
                    "A face click in the viewport moves this row",
                ));
                changed |= ui
                    .selectable_value(
                        from,
                        RowEdge::Start,
                        crate::localization::text("from start"),
                    )
                    .changed();
                changed |= ui
                    .selectable_value(from, RowEdge::End, crate::localization::text("from end"))
                    .changed();
                if ui
                    .small_button(crate::localization::text("Remove"))
                    .clicked()
                {
                    remove = Some(i);
                }
            });
            changed |= offset.show(
                ui,
                crate::localization::text("Row offset"),
                crate::localization::text("Distance from the chosen edge across the rows"),
            );
        }
        if let Some(i) = remove.filter(|_| self.pin_rows.len() > 1) {
            self.pin_rows.remove(i);
            self.active_row = self.active_row.min(self.pin_rows.len() - 1);
            changed = true;
        }
        if self.pin_rows.len() < model::MAX_PIN_ROWS
            && ui.button(crate::localization::text("Add row")).clicked()
        {
            self.pin_rows
                .push((RowEdge::Start, field(super::SYSTEM32_ROW_OFFSET_MM)));
            changed = true;
        }
        ui.horizontal(|ui| {
            ui.label(crate::localization::text("Pitch"));
            if ui
                .button(format!("System 32 ({} mm)", model::SYSTEM32_PITCH_MM))
                .clicked()
            {
                self.pitch = field(model::SYSTEM32_PITCH_MM);
                changed = true;
            }
        });
        changed |= self.pitch.show(
            ui,
            crate::localization::text("Pitch"),
            crate::localization::text("Distance between hole centers along a row"),
        );
        changed |= self.pin_start.show(
            ui,
            crate::localization::text("Start"),
            crate::localization::text("First hole center from the start edge along the row"),
        );
        changed |= self.pin_end.show(
            ui,
            crate::localization::text("End limit"),
            crate::localization::text("No hole center closer than this to the end edge"),
        );
        let mut fixed = self.pin_count.is_some();
        if ui
            .checkbox(&mut fixed, crate::localization::text("Fixed hole count"))
            .changed()
        {
            self.pin_count = fixed.then_some(self.pin_count.unwrap_or(10));
            changed = true;
        }
        if let Some(count) = &mut self.pin_count {
            changed |= ui
                .add(egui::DragValue::new(count).range(1..=model::MAX_HOLES as u32))
                .changed();
        }
        changed |= self.pin_diameter.show(
            ui,
            crate::localization::text("Diameter"),
            crate::localization::text("Hole diameter"),
        );
        changed |= self.pin_depth.show(
            ui,
            crate::localization::text("Depth"),
            crate::localization::text("Blind hole depth"),
        );
        if let Ok(parameters) = multicad_core::parameters::evaluate(document) {
            for (part, r) in self.resolved(document, &parameters) {
                let name = document.get(part).map_or(String::new(), |e| e.name.clone());
                if let Ok(r) = r {
                    ui.small(crate::localization::localized_format!(
                        "{name}: {} holes on the {}",
                        "{name}: Bohrungen: {} · Fläche: {}",
                        r.holes.len(),
                        panel_face::face_label(r.face)
                    ));
                }
            }
            let carcasses: std::collections::BTreeSet<_> = self
                .targets
                .iter()
                .filter_map(|t| model::panel_feature(document, *t))
                .filter_map(|f| model::read_panel(document, f).ok())
                .filter_map(|p| match p.source {
                    model::PanelSource::Carcass { carcass, .. } => Some(carcass),
                    _ => None,
                })
                .collect();
            if let Some(levels) = self.request(document, true).ok().and_then(|_| {
                carcasses
                    .first()
                    .and_then(|c| model::shelf_support_offsets(document, &parameters, *c).ok())
            }) && !levels.is_empty()
            {
                ui.small(crate::localization::localized_format!(
                    "Applied shelf support levels (interior bottom to shelf underside): {}",
                    "Übernommene Bodenträgerhöhen (vom Innenboden bis zur Fachbodenunterseite): {}",
                    levels
                        .iter()
                        .take(12)
                        .map(|l| format!("{l:.1}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
        }
        changed
    }
}

#[cfg(test)]
mod snap_tests {
    use super::super::angle_field;
    use super::*;
    use crate::{
        camera::Camera,
        modeling::{
            native_fixture::{NativeBackend, scene},
            panel_fixture::{actor, click, flat_panel},
        },
        registry::Mode,
        sketch_editor::{DrawTool, SketchEditor},
        viewport::SceneFeed,
    };
    use multicad_core::{
        commands::{Channel, Session},
        model::{PrimitiveFrame, PrimitiveParameters, PrimitiveRequest, length},
        sketch::Datum,
    };
    use multicad_model::Compiler;
    use std::time::{Duration, Instant};

    fn add_reference_box(session: &mut Session, height: f64) -> EntityId {
        let reference = PrimitiveRequest::new(
            "Reference box",
            PrimitiveParameters::Box {
                frame: PrimitiveFrame {
                    origin: [220.25, 116.75, height].map(length),
                    ..Default::default()
                },
                size: [40., 50., 12.].map(length),
            },
        );
        let prepared =
            model::prepare_primitive(session, session.revision(), actor(), &reference).unwrap();
        session.commit(prepared.prepared).unwrap();
        reference.body
    }

    #[test]
    fn wood_drill_snaps_to_native_object_center_over_the_selected_panel() {
        let (mut session, receiver) = flat_panel();
        let reference = add_reference_box(&mut session, 48.);
        let mut form =
            MachiningPanel::preset("Drill".into(), Preset::Drill).with_targets(vec![receiver]);
        let before = session.document().clone();

        assert!(click(&session, [242.25, 144.75, 60.], |view| {
            let front =
                panel_face::current_surface_hit(session.document(), session.revision(), &view)
                    .expect("the reference box covers the panel at the pointer");
            assert_eq!(front.instance, reference);
            form.viewport(session.document(), session.revision(), view)
        }));

        assert_eq!(form.target_parts(), &[receiver]);
        assert_eq!(form.hole_points(), [[240.25, 141.75]]);
        assert_eq!(session.document(), &before);
        let resolved = form.resolved(session.document(), session.parameters());
        let [(target, cut)] = resolved.as_slice() else {
            panic!("expected exactly one target");
        };
        assert_eq!(*target, receiver);
        let cut = cut.as_ref().unwrap();
        assert_eq!(cut.face, MachiningFace::Top);
        assert_eq!(cut.frame.point(cut.holes[0].at), [240.25, 141.75, 18.]);
    }

    #[test]
    fn wood_pocket_snaps_to_an_occluding_native_center_without_changing_its_shape() {
        let (mut session, receiver) = flat_panel();
        let reference = add_reference_box(&mut session, -60.);
        let native = Compiler::default()
            .compile(session.document(), session.revision())
            .unwrap();
        let scene = scene(session.document(), native.snapshot(), 0).unwrap();
        let camera = Camera {
            yaw: Camera::PLAN_YAW,
            pitch: -std::f32::consts::FRAC_PI_2,
            scale: 0.8,
            target: [300., 200., 9.],
            perspective: false,
            ..Default::default()
        };
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600., 600.));
        let [x, y, _] = camera.project([242.25, 144.75, -60.], rect);
        let pointer = egui::pos2(x, y);
        let ray = camera.ray(pointer, rect).unwrap();
        assert!(ray.origin()[2] < -60.);
        assert_eq!(ray.direction(), [0., 0., 1.]);
        let rear_surface = scene.pick_face_on_instance(ray, None, receiver).unwrap();
        assert!(rear_surface.point_mm[2].abs() < 1e-8);
        let mut form =
            MachiningPanel::preset("Pocket".into(), Preset::Pocket).with_targets(vec![receiver]);
        form.size = [61.5, 31.25].map(field);
        form.depth = field(6.5);
        form.pocket_radius = field(4.25);
        form.pocket_direction = angle_field(30.);
        let before = session.document().clone();
        let mut staged = false;
        egui::Context::default()
            .run_ui(egui::RawInput::default(), |ui| {
                let view = TerminationViewport {
                    scene: Some(&scene),
                    report: None,
                    camera,
                    rect,
                    pointer: Some(pointer),
                    clicked: true,
                    painter: ui.painter(),
                    section: None,
                };
                let foreground =
                    panel_face::current_surface_hit(session.document(), session.revision(), &view)
                        .unwrap();
                assert_eq!(foreground.instance, reference);
                staged = form.viewport(session.document(), session.revision(), view);
            })
            .drop_without_applying_deltas();

        assert!(staged);
        assert_eq!(session.document(), &before);
        let resolved = form.resolved(session.document(), session.parameters());
        let [(target, Ok(cut))] = resolved.as_slice() else {
            panic!("expected exactly one resolved pocket on the selected panel");
        };
        assert_eq!(*target, receiver);
        assert_eq!(cut.face, MachiningFace::Bottom);
        let [recess] = cut.recesses.as_slice() else {
            panic!("expected one recess");
        };
        let profile = recess.positioned_pocket.as_ref().unwrap();
        assert_eq!(profile.center, [240.25, 141.75]);
        assert_eq!(cut.frame.point(profile.center), [240.25, 141.75, 0.]);
        assert_eq!(recess.size_mm, [61.5, 31.25]);
        assert_eq!(recess.depth_mm, 6.5);
        assert_eq!(profile.radius_mm, 4.25);
        assert!((profile.direction_deg - 30.).abs() < 1e-10);
    }

    fn apply_at_visible_sketch_reference(preset: Preset) -> (model::ResolvedMachining, [f64; 2]) {
        let (mut session, panel) = flat_panel();
        let mut editor = SketchEditor::default();
        let mut feed = SceneFeed::default();
        feed.set_backend(Box::new(NativeBackend::new()));
        editor.set_model_backend(Box::new(NativeBackend::new()));
        editor.set_workspace_mode(Mode::Model);
        editor.create(&mut session, Datum::Xy, Channel::Ui).unwrap();
        let endpoint = [173.25, 82.75];
        editor
            .add(
                &mut session,
                DrawTool::Line,
                endpoint,
                [213.25, 82.75],
                Channel::Ui,
            )
            .unwrap();
        editor.finish().unwrap();
        let resources = Default::default();
        editor
            .begin_wood_preset(&session, &resources, Channel::Ui, preset)
            .unwrap();
        let camera = Camera {
            yaw: Camera::PLAN_YAW,
            pitch: -std::f32::consts::FRAC_PI_2,
            scale: 0.8,
            target: [300., 200., 9.],
            perspective: false,
            ..Default::default()
        };
        let ctx = egui::Context::default();
        let frame =
            |editor: &mut SketchEditor, session: &mut Session, feed: &mut SceneFeed, events| {
                feed.tick(session.document(), session.revision());
                editor.camera = camera;
                ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(1360., 960.),
                        )),
                        events,
                        ..Default::default()
                    },
                    |ui| editor.show_project(ui, session, false, feed, &resources),
                )
            };
        frame(&mut editor, &mut session, &mut feed, vec![]).drop_without_applying_deltas();
        let rect = editor
            .viewport_rect
            .expect("the first frame laid out the viewport");
        // The pointer is several millimeters off the sketch point and would
        // round to different coordinates if the sketch acquired no snap.
        let [x, y, _] = camera.project([175.5, 85.25, 0.], rect);
        let pointer = egui::pos2(x, y);
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            let output = frame(
                &mut editor,
                &mut session,
                &mut feed,
                vec![egui::Event::PointerMoved(pointer)],
            );
            let reference = crate::localization::text("Sketch reference");
            let snapped = output.shapes.iter().any(|shape| {
                matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text().contains(reference))
            });
            output.drop_without_applying_deltas();
            if snapped {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "the current sketch reference never snapped"
            );
            std::thread::sleep(Duration::from_millis(1));
        }

        let before = session.document().clone();
        let revision = session.revision();
        for pressed in [true, false] {
            frame(
                &mut editor,
                &mut session,
                &mut feed,
                vec![egui::Event::PointerButton {
                    pos: pointer,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                }],
            )
            .drop_without_applying_deltas();
        }
        assert_eq!(session.document(), &before);
        editor
            .preview_model(&session, &resources, Channel::Ui)
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(8);
        while !editor.model_can_apply(&session, &resources) {
            editor.poll_model(&session, &resources);
            assert!(
                Instant::now() < deadline,
                "native machining preview never became ready"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
        editor.apply_model(&mut session, &resources).unwrap();
        assert_eq!(session.revision(), revision + 1);
        let features = model::machinings_of(session.document(), panel);
        let [operation] = features.as_slice() else {
            panic!("expected one operation on the receiving panel");
        };
        let machining = model::read_machining(session.document(), *operation).unwrap();
        let cut =
            model::resolve_machining(session.document(), session.parameters(), &machining, panel)
                .unwrap();
        (cut, endpoint)
    }

    #[test]
    fn wood_drill_snaps_to_a_visible_solved_sketch_reference() {
        let (cut, endpoint) = apply_at_visible_sketch_reference(Preset::Drill);
        assert_eq!(cut.face, MachiningFace::Bottom);
        assert_eq!(cut.holes.len(), 1);
        assert_eq!(cut.holes[0].at, endpoint);
        assert_eq!(
            cut.frame.point(cut.holes[0].at),
            [endpoint[0], endpoint[1], 0.]
        );
    }

    #[test]
    fn wood_pocket_snaps_to_a_visible_solved_sketch_reference() {
        let (cut, endpoint) = apply_at_visible_sketch_reference(Preset::Pocket);
        assert_eq!(cut.face, MachiningFace::Bottom);
        let [recess] = cut.recesses.as_slice() else {
            panic!("expected one recess");
        };
        assert_eq!(recess.size_mm, [40., 30.]);
        assert_eq!(recess.depth_mm, 8.);
        let [a, _, c, _] = recess.outline.as_slice() else {
            panic!("expected a sharp rectangular pocket");
        };
        let center = std::array::from_fn(|i| (a[i] + c[i]) * 0.5);
        assert_eq!(center, endpoint);
        assert_eq!(cut.frame.point(center), [endpoint[0], endpoint[1], 0.]);
    }
}
