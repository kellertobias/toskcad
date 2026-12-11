use super::*;
use multicad_core::{model::BodyInput, references::GeometryIntent};
impl ModelToolController {
    pub fn begin_edge_treatment(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        scene: &Scene,
        body: EntityId,
        edges: Vec<GeometryIntent>,
        channel: Channel,
    ) -> Result<(), String> {
        let panel = super::super::edge_treatment::EdgeTreatmentPanel::new(
            session.document(),
            session.revision(),
            scene,
            body,
            edges,
        )?;
        self.begin_form(
            session,
            resources,
            channel,
            ModelForm::EdgeTreatment(Box::new(panel)),
        )?;
        let result = self.verify_context(session, resources, scene);
        self.context_result(scene.stamp(), &result);
        if let Err(error) = result {
            self.cancel();
            return Err(error);
        }
        Ok(())
    }
    pub fn edge_treatment_active(&self) -> bool {
        matches!(self.form, Some(ModelForm::EdgeTreatment(_)))
    }
    pub fn edge_treatment_input(&self) -> Option<&BodyInput> {
        match &self.form {
            Some(ModelForm::EdgeTreatment(panel)) => Some(panel.input()),
            _ => None,
        }
    }
    pub fn edge_treatment_edges(&self) -> Option<&[GeometryIntent]> {
        match &self.form {
            Some(ModelForm::EdgeTreatment(panel)) => Some(panel.edges()),
            _ => None,
        }
    }
    pub fn edge_treatment_picking(&self) -> bool {
        matches!(&self.form,Some(ModelForm::EdgeTreatment(panel))if panel.picking())
    }
    pub fn edge_treatment_pick_kind(&self) -> Option<multicad_core::references::TopologyKind> {
        match &self.form {
            Some(ModelForm::EdgeTreatment(p)) => p.pick_kind(),
            _ => None,
        }
    }
    pub fn edge_treatment_pick_captures(&self) -> Option<&[GeometryIntent]> {
        match &self.form {
            Some(ModelForm::EdgeTreatment(p)) => Some(p.pick_captures()),
            _ => None,
        }
    }
    pub fn set_edge_treatment_pick_captures(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        scene: &Scene,
        captures: Vec<GeometryIntent>,
    ) -> Result<(), String> {
        self.verify_context(session, resources, scene)?;
        if !scene.is_full_model() {
            return Err("Chamfer captures require the complete current canonical model".into());
        }
        let Some(ModelForm::EdgeTreatment(panel)) = &mut self.form else {
            return Err("Open Fillet / Chamfer before selecting native geometry".into());
        };
        if panel.set_pick_captures(scene, &captures)? {
            self.invalidate();
        }
        Ok(())
    }
    pub fn set_edge_treatment_edges(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        scene: &Scene,
        edges: Vec<GeometryIntent>,
    ) -> Result<(), String> {
        self.verify_context(session, resources, scene)?;
        if !scene.is_full_model() {
            return Err("Edge captures require the complete current canonical model".into());
        }
        let Some(ModelForm::EdgeTreatment(panel)) = &mut self.form else {
            return Err("Open Fillet / Chamfer before selecting edges".into());
        };
        if panel.set_edges(scene, &edges)? {
            self.invalidate();
        }
        Ok(())
    }
    /// Move a new treatment to another body whose edge was picked (CAD-409).
    /// Returns the body's name for the status line.
    pub fn retarget_edge_treatment(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        scene: &Scene,
        body: EntityId,
        edges: Vec<GeometryIntent>,
    ) -> Result<String, String> {
        self.verify_context(session, resources, scene)?;
        if !scene.is_full_model() {
            return Err("Edge captures require the complete current canonical model".into());
        }
        let Some(ModelForm::EdgeTreatment(panel)) = &mut self.form else {
            return Err("Open Fillet / Chamfer before selecting edges".into());
        };
        panel.retarget(session.document(), session.revision(), scene, body, &edges)?;
        let name = panel.name().to_owned();
        self.invalidate();
        Ok(name)
    }
    pub(super) fn stop_edge_treatment_picking(&mut self) {
        if let Some(ModelForm::EdgeTreatment(panel)) = &mut self.form {
            panel.stop_picking();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{inspector_actions, modeling::native_fixture, registry::Mode};
    use multicad_core::{document::Document, model, references::TopologyKind};
    use multicad_model::Compiler;
    use std::time::{Duration, Instant};

    #[test]
    fn failed_native_fillet_receipt_is_visible_repairable_and_cannot_commit() {
        let actor = Actor::local(Channel::Ui);
        let mut seed = Session::new(Document::new("Tiny fillet stock").unwrap()).unwrap();
        let stock = model::PrimitiveRequest::new(
            "Tiny stock",
            model::PrimitiveParameters::Box {
                size: std::array::from_fn(|_| model::length(1.)),
                frame: Default::default(),
            },
        );
        seed.commit(
            model::prepare_primitive(&seed, seed.revision(), actor, &stock)
                .unwrap()
                .prepared,
        )
        .unwrap();
        // A reopened source has no existing Undo entries to hide a failed commit.
        let mut session = Session::new(seed.document().clone()).unwrap();
        session.mark_saved(0).unwrap();
        let original = session.document().clone();
        let native = Compiler::default().compile(&original, 0).unwrap();
        let scene = native_fixture::scene(&original, native.snapshot(), 0).unwrap();
        let topology = scene.geometry_snapshot(stock.feature).unwrap();
        let edge = topology
            .elements
            .iter()
            .find(|e| e.key.kind == TopologyKind::Edge)
            .unwrap();
        let capture = GeometryIntent::capture(&topology, edge.key).unwrap();
        let resources = ProjectResources::default();
        let mut controller = ModelToolController::default();
        controller.set_backend(Box::new(native_fixture::NativeBackend::new()));
        controller
            .begin_edge_treatment(
                &session,
                &resources,
                &scene,
                stock.body,
                vec![capture.clone()],
                Channel::Ui,
            )
            .unwrap();
        // The default 2 mm radius is structurally valid but impossible on 1 mm stock.
        controller
            .preview(&session, &resources, Channel::Ui)
            .unwrap();
        let until = Instant::now() + Duration::from_secs(5);
        while controller.pending() {
            controller.poll(&session, &resources);
            assert!(Instant::now() < until, "native fillet receipt timed out");
            std::thread::sleep(Duration::from_millis(1));
        }
        let native_error = controller
            .error()
            .expect("native geometry must reject this radius")
            .to_owned();
        assert!(
            native_error
                .to_lowercase()
                .contains("edge treatment failed"),
            "{native_error}"
        );
        assert!(!controller.can_apply(&session, &resources));
        assert!(controller.edge_treatment_active());
        assert_eq!(
            controller.edge_treatment_edges(),
            Some(std::slice::from_ref(&capture))
        );
        // CAD-410: picking stays on, so other edges can repair the failure.
        assert!(controller.edge_treatment_picking());

        // Exercise the production Inspector, including its visible native error,
        // enabled repair controls, and disabled pinned Apply action.
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        for _ in 0..2 {
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(360., 650.),
                    )),
                    ..Default::default()
                },
                |ui| {
                    inspector_actions::scope(
                        ui,
                        Some(inspector_actions::Owner::Model),
                        Mode::Model.color(),
                        |ui| {
                            assert!(
                                controller
                                    .show(ui, &mut session, &resources)
                                    .unwrap()
                                    .is_none()
                            );
                        },
                    );
                },
            );
            let nodes = &output
                .platform_output
                .accesskit_update
                .as_ref()
                .unwrap()
                .nodes;
            let find = |label: &str| {
                nodes
                    .iter()
                    .find(|(_, n)| n.label() == Some(label))
                    .map(|(_, n)| n)
                    .unwrap_or_else(|| panic!("Missing Inspector control: {label}"))
            };
            assert!(!find("Fillet").is_disabled());
            assert!(!find("Chamfer").is_disabled());
            for label in ["Select / reselect edges", "Finish picking edges"] {
                assert!(
                    nodes.iter().all(|(_, n)| n.label() != Some(label)),
                    "CAD-410: no separate picking control ({label})"
                );
            }
            assert!(find("Apply").is_disabled());
            let error_visible = output.shapes.iter().any(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text().contains(&native_error) => shape
                    .clip_rect
                    .intersects(egui::Rect::from_min_size(text.pos, text.galley.size())),
                _ => false,
            });
            output.drop_without_applying_deltas();
            assert!(
                error_visible,
                "Native failure is not painted in the Inspector clip"
            );
        }
        assert!(controller.apply(&mut session, &resources).is_err());
        assert_eq!(session.document(), &original);
        assert_eq!(session.revision(), 0);
        assert!(!session.dirty());
        assert!(!session.can_undo());
        assert!(!session.can_redo());
        assert_eq!(session.activity().count(), 0);
        controller.cancel();
        assert!(!controller.active());
        assert_eq!(session.document(), &original);
    }

    /// CAD-411: a box face sketch with a circle around the face corner,
    /// clipped to two straight edges and an arc, extruded `height` as a new
    /// body. Returns the session and the new body's top cap edges.
    fn corner_segment(height: f64) -> (Session, model::BodyInput, Vec<GeometryIntent>) {
        use multicad_core::references::AnalyticGeometry;
        let (session, _, body) = native_fixture::corner_segment_session(height);
        let compiled = Compiler::default()
            .compile(session.document(), session.revision())
            .unwrap();
        let scene = native_fixture::scene(session.document(), compiled.snapshot(), 0).unwrap();
        let topology = scene.geometry_snapshot(body.producer).unwrap();
        let z = 10. + height;
        let edges: Vec<_> = topology
            .elements
            .iter()
            .filter(|e| {
                e.key.kind == TopologyKind::Edge
                    && match e.geometry {
                        Some(AnalyticGeometry::Line { a_mm, b_mm }) => {
                            (a_mm[2] - z).abs() < 1e-9 && (b_mm[2] - z).abs() < 1e-9
                        }
                        Some(AnalyticGeometry::CircularArc { frame, .. }) => {
                            (frame.origin_mm[2] - z).abs() < 1e-9
                        }
                        _ => false,
                    }
            })
            .map(|e| GeometryIntent::capture(&topology, e.key).unwrap())
            .collect();
        assert_eq!(edges.len(), 3, "the arc and both straight top edges");
        (session, body, edges)
    }

    fn previewed(
        session: &Session,
        body: &model::BodyInput,
        edges: &[GeometryIntent],
    ) -> ModelToolController {
        let resources = ProjectResources::default();
        let native = Compiler::default()
            .compile(session.document(), session.revision())
            .unwrap();
        let scene = native_fixture::scene(session.document(), native.snapshot(), 0).unwrap();
        let mut controller = ModelToolController::default();
        controller.set_backend(Box::new(native_fixture::NativeBackend::new()));
        controller
            .begin_edge_treatment(
                session,
                &resources,
                &scene,
                body.body,
                edges.to_vec(),
                Channel::Ui,
            )
            .unwrap();
        controller
            .preview(session, &resources, Channel::Ui)
            .unwrap();
        let until = Instant::now() + Duration::from_secs(30);
        while controller.pending() {
            controller.poll(session, &resources);
            assert!(Instant::now() < until, "fillet preview timed out");
            std::thread::sleep(Duration::from_millis(1));
        }
        controller
    }

    fn enter_fillet_radius(
        controller: &mut ModelToolController,
        session: &mut Session,
        resources: &ProjectResources,
        radius: &str,
    ) {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut frame = |events| {
            ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(360., 650.),
                    )),
                    events,
                    focused: true,
                    ..Default::default()
                },
                |ui| {
                    inspector_actions::scope(
                        ui,
                        Some(inspector_actions::Owner::Model),
                        Mode::Model.color(),
                        |ui| assert!(controller.show(ui, session, resources).unwrap().is_none()),
                    );
                },
            )
        };
        frame(vec![]).drop_without_applying_deltas();
        let output = frame(vec![]);
        let bounds = output
            .platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .find(|(_, node)| node.role() == egui::accesskit::Role::TextInput)
            .and_then(|(_, node)| node.bounds())
            .expect("Radius field");
        let pos = egui::pos2(
            ((bounds.x0 + bounds.x1) * 0.5) as f32,
            ((bounds.y0 + bounds.y1) * 0.5) as f32,
        );
        output.drop_without_applying_deltas();
        for pressed in [true, false] {
            frame(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ])
            .drop_without_applying_deltas();
        }
        assert!(ctx.text_edit_focused());
        frame(vec![
            egui::Event::Key {
                key: egui::Key::A,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::COMMAND,
            },
            egui::Event::Text(radius.into()),
        ])
        .drop_without_applying_deltas();
    }

    fn choose_fillet_termination(
        controller: &mut ModelToolController,
        session: &mut Session,
        resources: &ProjectResources,
        label: &str,
    ) {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut frame = |events| {
            ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(360., 650.),
                    )),
                    focused: true,
                    events,
                    ..Default::default()
                },
                |ui| {
                    inspector_actions::scope(
                        ui,
                        Some(inspector_actions::Owner::Model),
                        Mode::Model.color(),
                        |ui| assert!(controller.show(ui, session, resources).unwrap().is_none()),
                    );
                },
            )
        };
        frame(vec![]).drop_without_applying_deltas();
        let output = frame(vec![]);
        let bounds = output
            .platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some(label))
            .and_then(|(_, node)| node.bounds())
            .expect("Fillet termination radio");
        let pos = egui::pos2(
            ((bounds.x0 + bounds.x1) * 0.5) as f32,
            ((bounds.y0 + bounds.y1) * 0.5) as f32,
        );
        output.drop_without_applying_deltas();
        for pressed in [true, false] {
            frame(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ])
            .drop_without_applying_deltas();
        }
    }

    #[test]
    fn fillet_termination_inspector_applies_both_choices_and_retries_without_repicking() {
        use multicad_core::{model::FilletTermination, project_file, references::AnalyticGeometry};
        use std::f64::consts::FRAC_PI_4;

        let mut session = Session::new(Document::new("Fillet ends").unwrap()).unwrap();
        let stock = model::PrimitiveRequest::new(
            "Stock",
            model::PrimitiveParameters::Box {
                size: [30., 20., 10.].map(model::length),
                frame: Default::default(),
            },
        );
        let actor = Actor::local(Channel::Ui);
        session
            .commit(
                model::prepare_primitive(&session, 0, actor.clone(), &stock)
                    .unwrap()
                    .prepared,
            )
            .unwrap();
        let before = session.document().clone();
        let resources = ProjectResources::default();
        let build_scene = |session: &Session| {
            let native = Compiler::default()
                .compile(session.document(), session.revision())
                .unwrap();
            native_fixture::scene(session.document(), native.snapshot(), 0).unwrap()
        };
        let preview = |controller: &mut ModelToolController, session: &Session| {
            controller
                .preview(session, &resources, Channel::Ui)
                .unwrap();
            let until = Instant::now() + Duration::from_secs(30);
            while controller.pending() {
                controller.poll(session, &resources);
                assert!(Instant::now() < until, "fillet preview timed out");
                std::thread::sleep(Duration::from_millis(1));
            }
        };
        for (termination, label, expected) in [
            (
                FilletTermination::Smooth,
                "Smooth",
                6000. - (30. - 8. + 8. * 181. / 462.) * 4. * (1. - FRAC_PI_4),
            ),
            (
                FilletTermination::Cut,
                "Cut termination",
                6000. - 30. * 4. * (1. - FRAC_PI_4),
            ),
        ] {
            let scene = build_scene(&session);
            let topology = scene.geometry_snapshot(stock.feature).unwrap();
            let edge = |y: f64| {
                let element = topology.elements.iter().find(|e| matches!(e.geometry,
                    Some(AnalyticGeometry::Line { a_mm, b_mm })
                    if [a_mm, b_mm].iter().all(|p| (p[1] - y).abs() < 1e-8 && (p[2] - 10.).abs() < 1e-8)
                )).unwrap();
                GeometryIntent::capture(&topology, element.key).unwrap()
            };
            let straight = edge(0.);
            let edges = [straight.clone(), edge(20.)];
            let mut controller = ModelToolController::default();
            controller.set_backend(Box::new(native_fixture::NativeBackend::new()));
            controller
                .begin_edge_treatment(
                    &session,
                    &resources,
                    &scene,
                    stock.body,
                    edges.to_vec(),
                    Channel::Ui,
                )
                .unwrap();
            choose_fillet_termination(&mut controller, &mut session, &resources, "Smooth");
            preview(&mut controller, &session);
            let error = controller
                .error()
                .expect("two disparate edges cannot share one runout");
            assert!(
                error.contains("start near") && error.contains("Choose Cut"),
                "{error}"
            );
            assert_eq!(controller.edge_treatment_edges(), Some(edges.as_slice()));
            assert!(!controller.can_apply(&session, &resources));
            assert_eq!(session.document(), &before);
            choose_fillet_termination(&mut controller, &mut session, &resources, "Cut termination");
            preview(&mut controller, &session);
            assert_eq!(controller.error(), None);
            assert!(controller.can_apply(&session, &resources));
            assert_eq!(controller.edge_treatment_edges(), Some(edges.as_slice()));
            controller
                .set_edge_treatment_edges(&session, &resources, &scene, vec![straight.clone()])
                .unwrap();
            if termination == FilletTermination::Smooth {
                choose_fillet_termination(&mut controller, &mut session, &resources, label);
            }
            assert_eq!(
                controller.edge_treatment_edges(),
                Some([straight].as_slice())
            );
            preview(&mut controller, &session);
            assert_eq!(controller.error(), None);
            assert!(controller.can_apply(&session, &resources));
            assert_eq!(session.document(), &before);
            let revision = session.revision();
            let outputs = controller.apply(&mut session, &resources).unwrap();
            assert_eq!(session.revision(), revision + 1);
            let feature = outputs[0].feature;
            let project = project_file::ProjectFile::new(session.document().clone()).unwrap();
            let mut bytes = vec![];
            project_file::write(&project, &mut bytes, Default::default()).unwrap();
            let reopened = project_file::read(
                &mut bytes.as_slice(),
                Default::default(),
                &project_file::supported_capabilities(),
            )
            .unwrap();
            let document = &reopened.project.document;
            let (source, _) = model::read_edge_treatment(document, feature).unwrap();
            assert_eq!(source.termination, Some(termination));
            let native = Compiler::default().compile(document, 0).unwrap();
            let shape = &native.snapshot().shapes[&feature];
            assert_eq!(shape.solid_count, 1);
            assert!(
                (shape.volume_mm3 - expected).abs() < 1e-6,
                "{} != {expected}",
                shape.volume_mm3
            );
            session.undo(session.revision(), actor.clone()).unwrap();
            assert_eq!(session.document(), &before);
        }
    }

    #[test]
    fn rounded_box_top_rim_fillets_preview_apply_and_reopen() {
        use multicad_core::{project_file, references::AnalyticGeometry};
        use std::f64::consts::PI;

        let mut session = Session::new(Document::new("Rounded box rim").unwrap()).unwrap();
        let stock = model::PrimitiveRequest::new(
            "Stock",
            model::PrimitiveParameters::Box {
                size: [30., 20., 10.].map(model::length),
                frame: Default::default(),
            },
        );
        let actor = Actor::local(Channel::Ui);
        let prepared = model::prepare_primitive(&session, 0, actor.clone(), &stock).unwrap();
        session.commit(prepared.prepared).unwrap();
        let resources = ProjectResources::default();
        let apply = |session: &mut Session,
                     producer: EntityId,
                     capture_edge: &dyn Fn(AnalyticGeometry) -> bool,
                     count: usize,
                     radius: &str| {
            let revision = session.revision();
            let original = session.document().clone();
            let compiled = Compiler::default().compile(&original, revision).unwrap();
            let scene = native_fixture::scene(&original, compiled.snapshot(), 0).unwrap();
            let topology = scene.geometry_snapshot(producer).unwrap();
            let edges: Vec<_> = topology
                .elements
                .iter()
                .filter(|edge| {
                    edge.key.kind == TopologyKind::Edge && edge.geometry.is_some_and(capture_edge)
                })
                .map(|edge| GeometryIntent::capture(&topology, edge.key).unwrap())
                .collect();
            assert_eq!(edges.len(), count);
            let mut controller = ModelToolController::default();
            controller.set_backend(Box::new(native_fixture::NativeBackend::new()));
            controller
                .begin_edge_treatment(session, &resources, &scene, stock.body, vec![], Channel::Ui)
                .unwrap();
            controller
                .set_edge_treatment_edges(session, &resources, &scene, edges)
                .unwrap();
            enter_fillet_radius(&mut controller, session, &resources, radius);
            controller
                .preview(session, &resources, Channel::Ui)
                .unwrap();
            let until = Instant::now() + Duration::from_secs(30);
            while controller.pending() {
                controller.poll(session, &resources);
                assert!(Instant::now() < until, "fillet preview timed out");
                std::thread::sleep(Duration::from_millis(1));
            }
            assert_eq!(controller.error(), None);
            assert!(controller.can_apply(session, &resources));
            assert_eq!(session.document(), &original, "preview must not commit");
            assert_eq!(session.revision(), revision);
            let outputs = controller.apply(session, &resources).unwrap();
            assert_eq!(session.revision(), revision + 1);
            assert_eq!(outputs.len(), 1);
            assert_eq!(outputs[0].body, stock.body);
            outputs[0].feature
        };

        let vertical = |edge| {
            matches!(edge, AnalyticGeometry::Line { a_mm, b_mm }
                if (a_mm[0] - b_mm[0]).abs() < 1e-8
                && (a_mm[1] - b_mm[1]).abs() < 1e-8
                && (a_mm[2] - b_mm[2]).abs() > 1.)
        };
        let rounded = apply(&mut session, stock.feature, &vertical, 4, "3 mm");
        let rounded_document = session.document().clone();
        let top_z = |z: f64| (z - 10.).abs() < 1e-8;
        let top_rim = |edge| match edge {
            AnalyticGeometry::Line { a_mm, b_mm } => top_z(a_mm[2]) && top_z(b_mm[2]),
            AnalyticGeometry::CircularArc { frame, .. } => top_z(frame.origin_mm[2]),
            _ => false,
        };
        let straight = |edge| {
            matches!(edge, AnalyticGeometry::Line { a_mm, b_mm }
            if [a_mm, b_mm].iter().all(|p| top_z(p[2]) && p[1].abs() < 1e-8))
        };
        let straight_and_corner = |edge| {
            straight(edge)
                || matches!(edge, AnalyticGeometry::CircularArc { frame, .. }
                if top_z(frame.origin_mm[2])
                    && (frame.origin_mm[0] - 27.).abs() < 1e-8
                    && (frame.origin_mm[1] - 3.).abs() < 1e-8)
        };

        // The vertical blends produce a constant rounded rectangle in section.
        // For the R1 rim, the inward section offset grows from 0 to 1 mm
        // along a quarter circle. Integrate A - P*d + pi*d^2 over the rim.
        let area = 30. * 20. - (4. - PI) * 3_f64.powi(2);
        let perimeter = 2. * (30. + 20.) - 2. * (4. - PI) * 3.;
        let rounded_volume = area * 10.;
        let inset = 1. - PI / 4.;
        let inset_squared = 5. / 3. - PI / 2.;
        let assert_solid = |document: &Document, revision, feature, expected: f64| {
            let compiled = Compiler::default().compile(document, revision).unwrap();
            let snapshot = compiled.snapshot();
            assert_eq!(snapshot.bodies.len(), 1);
            assert_eq!(snapshot.bodies[&stock.body], feature);
            let shape = &snapshot.shapes[&feature];
            assert_eq!(shape.solid_count, 1);
            assert!(
                (shape.volume_mm3 - expected).abs() < 1e-6,
                "actual {}, expected {expected}",
                shape.volume_mm3
            );
            for (bound, expected) in [
                (shape.bounds.min, [0.; 3]),
                (shape.bounds.max, [30., 20., 10.]),
            ] {
                for (value, expected) in bound.into_iter().zip(expected) {
                    assert!((value - expected).abs() < 1e-6);
                }
            }
        };
        for (selection, count, removed) in [
            (
                &top_rim as &dyn Fn(AnalyticGeometry) -> bool,
                8,
                perimeter * inset - PI * inset_squared,
            ),
            (&straight, 1, 24. * inset),
            (
                &straight_and_corner,
                2,
                (24. + 3. * PI / 2.) * inset - PI / 4. * inset_squared,
            ),
        ] {
            let filleted = apply(&mut session, rounded, selection, count, "1 mm");
            let applied = session.document().clone();
            let expected = rounded_volume - removed;
            assert_solid(&applied, session.revision(), filleted, expected);
            session.undo(session.revision(), actor.clone()).unwrap();
            assert_eq!(session.document(), &rounded_document);
            assert_solid(
                session.document(),
                session.revision(),
                rounded,
                rounded_volume,
            );

            let mut bytes = vec![];
            project_file::write(
                &project_file::ProjectFile::new(applied.clone()).unwrap(),
                &mut bytes,
                Default::default(),
            )
            .unwrap();
            let reopened = project_file::read(
                &mut bytes.as_slice(),
                Default::default(),
                &project_file::supported_capabilities(),
            )
            .unwrap();
            let document = &reopened.project.document;
            assert_eq!(document, &applied);
            assert_solid(document, 0, filleted, expected);
        }

        // The second fillet can use the same radius as the first. Its curved
        // segment tapers into the untouched straight edge on the right.
        let filleted = apply(&mut session, rounded, &straight_and_corner, 2, "3 mm");
        let applied = session.document().clone();
        let assert_runout = |document: &Document| {
            let native = Compiler::default().compile(document, 0).unwrap();
            let solid = native.solid(stock.body).unwrap();
            assert_eq!(solid.solid_count().unwrap(), 1);
            assert!(solid.volume_mm3().unwrap() < rounded_volume - 24. * 9. * inset);
            let topology = solid.topology_snapshot(filleted, 0).unwrap();
            assert!(topology.elements.iter().any(|edge| {
                matches!(edge.geometry, Some(AnalyticGeometry::Line { a_mm, b_mm })
                    if [a_mm, b_mm].iter().all(|p| top_z(p[2]) && (p[0] - 30.).abs() < 1e-8)
                        && ((a_mm[1] - b_mm[1]).abs() - 14.).abs() < 1e-8)
            }));
        };
        assert_runout(&applied);
        session.undo(session.revision(), actor).unwrap();
        assert_eq!(session.document(), &rounded_document);
        let mut bytes = vec![];
        project_file::write(
            &project_file::ProjectFile::new(applied).unwrap(),
            &mut bytes,
            Default::default(),
        )
        .unwrap();
        let reopened = project_file::read(
            &mut bytes.as_slice(),
            Default::default(),
            &project_file::supported_capabilities(),
        )
        .unwrap();
        assert_runout(&reopened.project.document);
    }

    #[test]
    fn corner_segment_top_edges_fillet_previews_and_applies() {
        let (mut session, body, edges) = corner_segment(5.);
        let resources = ProjectResources::default();
        // The Inspector's default 2 mm fillet on the arc and both straight edges.
        let mut controller = previewed(&session, &body, &edges);
        assert_eq!(controller.error(), None);
        assert!(controller.can_apply(&session, &resources));
        let before = session.revision();
        controller.apply(&mut session, &resources).unwrap();
        assert_eq!(session.revision(), before + 1);
        let compiled = Compiler::default()
            .compile(session.document(), session.revision())
            .unwrap();
        let treated = compiled
            .snapshot()
            .shapes
            .values()
            .filter(|shape| shape.volume_mm3 > 0.)
            .count();
        assert!(treated >= 2, "box and filleted segment both compile");
    }

    #[test]
    fn corner_segment_fillet_refusal_is_plain_and_keeps_the_edges() {
        // A 2 mm fillet cannot fit a 1.5 mm tall body.
        let (session, body, edges) = corner_segment(1.5);
        let resources = ProjectResources::default();
        let controller = previewed(&session, &body, &edges);
        let error = controller
            .error()
            .expect("the fillet must refuse")
            .to_owned();
        assert!(
            error.contains("too large for the height of the body"),
            "{error}"
        );
        assert!(!error.contains("rectangular box"), "{error}");
        assert!(!controller.can_apply(&session, &resources));
        assert!(controller.edge_treatment_active());
        assert_eq!(controller.edge_treatment_edges(), Some(edges.as_slice()));
    }

    /// The top cap line edges of `body` from `a` to `b` in either direction.
    fn top_line(
        session: &Session,
        body: &model::BodyInput,
        z: f64,
        a: [f64; 2],
        b: [f64; 2],
    ) -> GeometryIntent {
        use multicad_core::references::AnalyticGeometry;
        let compiled = Compiler::default()
            .compile(session.document(), session.revision())
            .unwrap();
        let scene = native_fixture::scene(session.document(), compiled.snapshot(), 0).unwrap();
        let topology = scene.geometry_snapshot(body.producer).unwrap();
        let at = |p: [f64; 3], q: [f64; 2]| {
            (p[0] - q[0]).abs() < 1e-9 && (p[1] - q[1]).abs() < 1e-9 && (p[2] - z).abs() < 1e-9
        };
        let edge = topology
            .elements
            .iter()
            .find(|e| {
                e.key.kind == TopologyKind::Edge
                    && matches!(e.geometry, Some(AnalyticGeometry::Line { a_mm, b_mm })
                        if (at(a_mm, a) && at(b_mm, b)) || (at(a_mm, b) && at(b_mm, a)))
            })
            .expect("top line edge");
        GeometryIntent::capture(&topology, edge.key).unwrap()
    }

    fn body_volume(session: &Session, body: &model::BodyInput) -> f64 {
        Compiler::default()
            .compile(session.document(), session.revision())
            .unwrap()
            .snapshot()
            .shapes[&body.producer]
            .volume_mm3
    }

    /// CAD-421: one straight edge of a tangent chain previews, applies as
    /// one Undo step and undoes back to the sharp body.
    fn partial_chain_applies_as_one_undo_step(
        loops: &[native_fixture::SketchLoop],
        edge: ([f64; 2], [f64; 2]),
    ) {
        let height = 5.;
        let (mut session, body) =
            native_fixture::extruded_loops_session("Partial chain", loops, height);
        let resources = ProjectResources::default();
        let edges = vec![top_line(&session, &body, height, edge.0, edge.1)];
        let sharp = body_volume(&session, &body);
        let mut controller = previewed(&session, &body, &edges);
        assert_eq!(controller.error(), None);
        assert!(controller.can_apply(&session, &resources));
        let before = session.revision();
        controller.apply(&mut session, &resources).unwrap();
        assert_eq!(session.revision(), before + 1, "one Undo step");
        let compiled = Compiler::default()
            .compile(session.document(), session.revision())
            .unwrap();
        let treated: Vec<f64> = compiled
            .snapshot()
            .shapes
            .values()
            .map(|shape| shape.volume_mm3)
            .filter(|&volume| volume > 0. && volume < sharp)
            .collect();
        assert_eq!(treated.len(), 1, "the filleted body compiles");
        session
            .undo(session.revision(), Actor::local(Channel::Ui))
            .unwrap();
        assert_eq!(body_volume(&session, &body), sharp);
        let compiled = Compiler::default()
            .compile(session.document(), session.revision())
            .unwrap();
        assert!(
            compiled
                .snapshot()
                .shapes
                .values()
                .all(|shape| shape.volume_mm3 >= sharp),
            "Undo removes the whole fillet"
        );
    }

    #[test]
    fn rounded_l_single_inner_edge_fillet_previews_and_applies_as_one_undo_step() {
        partial_chain_applies_as_one_undo_step(
            &native_fixture::rounded_l_loops(),
            ([20., 8.], [11., 8.]),
        );
    }

    #[test]
    fn pocket_single_inner_side_fillet_previews_and_applies_as_one_undo_step() {
        partial_chain_applies_as_one_undo_step(
            &native_fixture::pocket_plate_loops(),
            ([12., 6.], [18., 6.]),
        );
    }

    /// CAD-458: a 30 × `depth` plate with a round hole of radius 4 at its
    /// center, extruded 5 mm; the four straight top edges and the top hole
    /// rim, last.
    fn round_hole_plate(depth: f64) -> (Session, model::BodyInput, Vec<GeometryIntent>) {
        use multicad_core::references::AnalyticGeometry;
        let (session, body) = native_fixture::extruded_loops_with_circles_session(
            "Round hole",
            &[(
                vec![[0., 0.], [30., 0.], [30., depth], [0., depth]],
                vec![None; 4],
            )],
            &[([15., depth / 2.], 4.)],
            5.,
        );
        let compiled = Compiler::default()
            .compile(session.document(), session.revision())
            .unwrap();
        let scene = native_fixture::scene(session.document(), compiled.snapshot(), 0).unwrap();
        let topology = scene.geometry_snapshot(body.producer).unwrap();
        let top = |e: &&multicad_core::references::TopologyElement| {
            e.key.kind == TopologyKind::Edge
                && matches!(e.geometry, Some(AnalyticGeometry::Line { a_mm, b_mm })
                    if (a_mm[2] - 5.).abs() < 1e-9 && (b_mm[2] - 5.).abs() < 1e-9)
        };
        let rim = |e: &&multicad_core::references::TopologyElement| {
            e.key.kind == TopologyKind::Edge
                && matches!(e.geometry, Some(AnalyticGeometry::CircularArc { frame, .. })
                    if (frame.origin_mm[2] - 5.).abs() < 1e-9)
        };
        let edges: Vec<_> = topology
            .elements
            .iter()
            .filter(top)
            .chain(topology.elements.iter().filter(rim))
            .map(|e| GeometryIntent::capture(&topology, e.key).unwrap())
            .collect();
        assert_eq!(edges.len(), 5, "four straight top edges and the hole rim");
        (session, body, edges)
    }

    #[test]
    fn round_hole_plate_top_edges_and_rim_fillet_previews_and_applies_as_one_undo_step() {
        let (mut session, body, edges) = round_hole_plate(20.);
        let resources = ProjectResources::default();
        let sharp = body_volume(&session, &body);
        // The Inspector's default 2 mm fillet.
        let mut controller = previewed(&session, &body, &edges);
        assert_eq!(controller.error(), None);
        assert!(controller.can_apply(&session, &resources));
        let before = session.revision();
        controller.apply(&mut session, &resources).unwrap();
        assert_eq!(session.revision(), before + 1, "one Undo step");
        let compiled = Compiler::default()
            .compile(session.document(), session.revision())
            .unwrap();
        let treated: Vec<f64> = compiled
            .snapshot()
            .shapes
            .values()
            .map(|shape| shape.volume_mm3)
            .filter(|&volume| volume > 0. && volume < sharp)
            .collect();
        assert_eq!(treated.len(), 1, "the filleted plate compiles");
        session
            .undo(session.revision(), Actor::local(Channel::Ui))
            .unwrap();
        assert_eq!(body_volume(&session, &body), sharp);
    }

    #[test]
    fn round_hole_rim_fillet_reaching_the_side_refuses_and_keeps_the_edges() {
        // In an 11 mm deep plate the 4 mm hole is 1.5 mm from the long
        // sides, so the default 2 mm rim fillet would open it into them.
        let (session, body, edges) = round_hole_plate(11.);
        let rim = edges[4..].to_vec();
        let resources = ProjectResources::default();
        let controller = previewed(&session, &body, &rim);
        let error = controller
            .error()
            .expect("the rim fillet must refuse")
            .to_owned();
        assert!(error.contains("round hole too close"), "{error}");
        assert!(!controller.can_apply(&session, &resources));
        assert!(controller.edge_treatment_active());
        assert_eq!(controller.edge_treatment_edges(), Some(rim.as_slice()));
    }
}
