//! Viewer edge and face picking for sheet-metal authoring.
use super::*;
use crate::{modeling::sheet_bend::BendReferencePlane, viewport::Scene};
use multicad_core::model::FlangeReference;
impl ModelToolController {
    pub fn sheet_flange_availability(document: &Document, target: EntityId) -> Result<(), String> {
        super::super::sheet::SheetPanel::flange_source(document, target).map(|_| ())
    }

    pub(crate) fn begin_sheet_marks(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        target: EntityId,
        channel: Channel,
    ) -> Result<(), String> {
        let (feature, panel) =
            super::super::sheet::SheetPanel::for_marks(session.document(), target)?;
        self.begin_form(
            session,
            resources,
            channel,
            ModelForm::Sheet(Box::new(panel)),
        )?;
        self.scope.as_mut().expect("opened scope").execution = Execution::Edit { feature };
        Ok(())
    }

    pub fn begin_sheet_flange(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        target: EntityId,
        channel: Channel,
    ) -> Result<(), String> {
        let (feature, panel) =
            super::super::sheet::SheetPanel::for_flange(session.document(), target)?;
        self.begin_form(
            session,
            resources,
            channel,
            ModelForm::Sheet(Box::new(panel)),
        )?;
        self.scope.as_mut().expect("opened scope").execution = Execution::Edit { feature };
        Ok(())
    }

    pub(crate) fn command_flange(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        n: usize,
        flip: bool,
    ) -> Result<(), String> {
        self.current(session, resources, true)?;
        if !self.sheet_edge_picking() {
            return Err("Open a rectangular sheet flange first".into());
        }
        let Some(ModelForm::Sheet(panel)) = &mut self.form else {
            return Err("Open Sheet first".into());
        };
        if panel.command_flange(session.document(), n, flip)? {
            self.invalidate();
        }
        Ok(())
    }
    /// Whether viewer clicks choose sheet edges: the Sheet part form is
    /// open on a rectangle base.
    pub fn sheet_edge_picking(&self) -> bool {
        self.stock_editor.is_none()
            && matches!(&self.form, Some(ModelForm::Sheet(panel)) if panel.edge_picking())
    }
    /// Hover, click and draw sheet edges and flange guides. A click that
    /// adds a flange or flips its direction edits the same rows as the
    /// Inspector and invalidates the preview.
    pub fn sheet_viewport(
        &mut self,
        session: &Session,
        view: super::super::TerminationViewport<'_>,
    ) -> bool {
        if self.stock_editor.is_some() {
            return false;
        }
        let changed = match self.form.as_mut() {
            Some(ModelForm::Sheet(panel)) => panel.viewport(session.document(), view),
            _ => false,
        };
        if changed {
            self.invalidate();
        }
        changed
    }

    pub(crate) fn sheet_sketch_reference_picking(&self) -> bool {
        self.stock_editor.is_none()
            && matches!(&self.form, Some(ModelForm::Sheet(panel)) if panel.sketch_reference_picking())
    }

    pub(crate) fn cancel_sheet_sketch_reference_pick(&mut self) -> bool {
        if let Some(ModelForm::Sheet(panel)) = &mut self.form {
            return panel.cancel_sketch_reference_pick();
        }
        false
    }

    pub(crate) fn sheet_reference_line(&self) -> Option<(EntityId, EntityId)> {
        let Some(ModelForm::Sheet(panel)) = &self.form else {
            return None;
        };
        match panel.selected_bend_reference()? {
            FlangeReference::SketchLine { sketch, curve, .. } => Some((sketch, curve)),
            FlangeReference::Edge => None,
        }
    }

    pub(crate) fn set_sheet_reference_segment(&mut self, segment: Option<[[f64; 3]; 2]>) -> bool {
        let Some(ModelForm::Sheet(panel)) = &mut self.form else {
            return false;
        };
        panel.set_sketch_reference_segment(segment)
    }

    pub(crate) fn sheet_reference_plane(
        &self,
        session: &Session,
        resources: &ProjectResources,
        scene: Option<&Scene>,
    ) -> Option<BendReferencePlane> {
        if !self.sheet_sketch_reference_picking()
            || self.current(session, resources, false).is_err()
        {
            return None;
        }
        let Some(ModelForm::Sheet(panel)) = &self.form else {
            return None;
        };
        panel.viewport_reference_plane(session.document(), scene)
    }

    pub(crate) fn pick_sheet_sketch_reference(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        reference: FlangeReference,
        segment: [[f64; 3]; 2],
    ) -> Result<bool, String> {
        self.current(session, resources, true)?;
        if !self.sheet_sketch_reference_picking() {
            return Err("Start the flange sketch-line selection first.".into());
        }
        let Some(ModelForm::Sheet(panel)) = &mut self.form else {
            unreachable!("sheet sketch-line picking is active");
        };
        let changed = panel.pick_sketch_reference(reference)?;
        panel.set_sketch_reference_segment(Some(segment));
        if changed {
            self.preview(session, resources, Channel::Ui)?;
        }
        Ok(changed)
    }

    pub(crate) fn seed_flange_sketch_line(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        sketch: EntityId,
        curve: EntityId,
        segment: Option<[[f64; 3]; 2]>,
    ) -> Result<(), String> {
        let Some(ModelForm::Sheet(panel)) = &mut self.form else {
            return Err("Start Add flange before choosing a bend sketch".into());
        };
        panel.pick_sketch_reference(FlangeReference::SketchLine {
            sketch,
            curve,
            side: multicad_core::model::FlangeFoldSide::Right,
        })?;
        panel.set_sketch_reference_segment(segment);
        panel.check_seeded_bend(session.document())?;
        self.preview(session, resources, Channel::Ui)
    }

    pub(crate) fn sheet_flange_viewport_active(&self) -> bool {
        self.sheet_edge_picking() || self.sheet_reference_line().is_some()
    }

    pub(crate) fn sheet_bend_viewport(
        &mut self,
        ui: &egui::Ui,
        session: &Session,
        resources: &ProjectResources,
        view: super::super::PlacementViewport<'_>,
    ) -> bool {
        if self.stock_editor.is_some()
            || !self.sheet_flange_viewport_active()
            || self.sheet_sketch_reference_picking()
            || self.current(session, resources, false).is_err()
        {
            self.sheet_bend_interaction = Default::default();
            return false;
        }
        let candidate = self.display_scene(session, resources);
        let Some(ModelForm::Sheet(panel)) = &mut self.form else {
            return false;
        };
        let bend = panel.viewport_bend(session.document(), view.scene, candidate.as_deref());
        let result = self.sheet_bend_interaction.show(ui, &view, bend);
        if let Some(angle) = result.angle
            && panel.set_viewport_bend_angle_degrees(angle)
        {
            // Each actual drag step goes through the same authoritative
            // native preview as a typed angle change.
            let _ = self.preview(session, resources, Channel::Ui);
            ui.ctx().request_repaint();
        }
        result.owned
    }

    pub(crate) fn sheet_placement_viewport(
        &mut self,
        ui: &mut crate::egui::Ui,
        session: &Session,
        resources: &ProjectResources,
        mut view: super::super::PlacementViewport<'_>,
    ) -> bool {
        if self.stock_editor.is_some()
            || !matches!(&self.form, Some(ModelForm::Sheet(_)))
            || self.current(session, resources, false).is_err()
        {
            return false;
        }
        view.start_allowed &= ui.is_enabled();
        view.snap = self.drag_grid_mm.map_or(
            super::super::TransformSnap::OFF,
            super::super::TransformSnap::grid,
        );
        let guide = !self.preview_visible(session, resources);
        let Some(ModelForm::Sheet(panel)) = &mut self.form else {
            return false;
        };
        let result = panel.draft_placement_viewport(ui, session, view, guide);
        if result.changed {
            self.schedule_auto_preview(ui, self.stamp().expect("active sheet form"));
        }
        if result.changed || result.released {
            self.tick_auto_preview(ui, session, resources, result.released);
        }
        result.input_owned
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modeling::native_fixture;
    use multicad_core::{
        document::{Document, Entity, EntityData},
        materials::{LibraryDefinition, Stock, StockKind, prepare_library},
        model::{CutoutFace, HardwarePreset, HardwareSide, MountingPattern, Thread},
    };
    use multicad_model::Compiler;
    use std::time::{Duration, Instant};

    fn session() -> Session {
        let mut s = Session::new(Document::new("Front panel").unwrap()).unwrap();
        let steel = Entity::new(
            "DC01",
            EntityData::Material {
                density_kg_m3: None,
                color_rgba: [180, 184, 190, 255],
                section_hatch: None,
            },
        );
        let stock = LibraryDefinition::Stock(Stock {
            material: steel.id,
            paneling: None,
            specification: StockKind::Sheet {
                thickness_mm: 1.,
                length_mm: 2000.,
                width_mm: 1000.,
                inside_bend_radius_mm: 1.,
                k_factor: 0.4,
            },
        })
        .entity(EntityId::new(), "DC01 1.0")
        .unwrap();
        s.commit(prepare_library(&s, 0, Actor::local(Channel::Ui), &[steel, stock]).unwrap())
            .unwrap();
        s
    }
    fn click(
        controller: &mut ModelToolController,
        session: &Session,
        point: [f64; 3],
        clicked: bool,
    ) -> bool {
        let camera = crate::camera::Camera {
            roll: 0.0,
            yaw: 0.5,
            pitch: 0.6,
            scale: 2.5,
            target: [100., 50., 0.],
            perspective: false,
        };
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800., 600.));
        let p = camera.project(point.map(|v| v as f32), rect);
        let ctx = egui::Context::default();
        let mut changed = false;
        let mut output = ctx.run_ui(Default::default(), |ui| {
            changed = controller.sheet_viewport(
                session,
                super::super::super::TerminationViewport {
                    scene: None,
                    report: None,
                    camera,
                    rect,
                    pointer: Some(egui::pos2(p[0], p[1])),
                    clicked,
                    painter: ui.painter(),
                    section: None,
                },
            );
        });
        output.textures_delta.clear();
        changed
    }
    fn settle(controller: &mut ModelToolController, session: &Session, r: &ProjectResources) {
        let until = Instant::now() + Duration::from_secs(10);
        while controller.pending() {
            controller.poll(session, r);
            assert!(Instant::now() < until, "native sheet preview timed out");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn select_sheet_edge(controller: &mut ModelToolController) {
        assert!(controller.sheet_sketch_reference_picking());
        let Some(ModelForm::Sheet(panel)) = &mut controller.form else {
            panic!("expected the sheet form");
        };
        panel.use_sheet_edge_reference();
    }

    /// The 200 × 100 × 1 mm front panel: edge 1 is chosen in the viewer,
    /// previewed natively, applied, and reopened with its flange selected.
    #[test]
    fn viewer_chosen_flange_previews_applies_and_reopens() {
        let mut session = session();
        let resources = ProjectResources::default();
        let mut controller = ModelToolController::default();
        controller.set_backend(Box::new(native_fixture::NativeBackend::new()));
        controller
            .begin_sheet(&session, &resources, Channel::Ui)
            .unwrap();
        assert!(!controller.sheet_edge_picking());
        assert!(!click(&mut controller, &session, [100., 0., 0.], true));
        controller
            .preview(&session, &resources, Channel::Ui)
            .unwrap();
        settle(&mut controller, &session, &resources);
        let flat = controller.apply(&mut session, &resources).unwrap();
        assert_eq!(flat.len(), 1);
        assert!(
            model::read_sheet(session.document(), flat[0].feature)
                .unwrap()
                .flanges
                .is_empty()
        );

        controller
            .begin_sheet_flange(&session, &resources, flat[0].body, Channel::Ui)
            .unwrap();
        select_sheet_edge(&mut controller);
        assert!(controller.sheet_edge_picking());
        assert!(!click(&mut controller, &session, [100., 0., 0.], false));
        assert!(click(&mut controller, &session, [100., 0., 0.], true));
        controller
            .preview(&session, &resources, Channel::Ui)
            .unwrap();
        settle(&mut controller, &session, &resources);
        assert_eq!(controller.error(), None);
        assert!(controller.can_apply(&session, &resources));
        let created = controller.apply(&mut session, &resources).unwrap();
        assert_eq!(created, flat);
        let records = Compiler::default()
            .compile(session.document(), session.revision())
            .unwrap()
            .sheet_metal(session.document())
            .unwrap();
        assert_eq!(records[0].bends.len(), 1);
        assert_eq!(records[0].bends[0].edge, 0);
        assert_eq!(records[0].bends[0].angle_deg, 90.);
        assert_eq!(records[0].bends[0].inside_radius_mm, 1.);
        let feature = records[0].feature;

        controller.cancel();
        controller
            .begin_existing(&session, &resources, feature, Channel::Ui)
            .unwrap();
        assert!(controller.sheet_edge_picking());
        let Some(ModelForm::Sheet(panel)) = &controller.form else {
            panic!("the sheet form reopens");
        };
        let review = panel.review(session.document()).unwrap();
        assert_eq!(review.guides.len(), 1);
        assert_eq!(review.guides[0].edge, 0);
        assert_eq!(review.guides[0].leg_mm, 20.);
        // A neighboring flange chosen in the viewer is diagnosed, and the
        // native preview refuses the same corner.
        assert!(click(&mut controller, &session, [200., 50., 0.], true));
        controller
            .preview(&session, &resources, Channel::Ui)
            .unwrap();
        settle(&mut controller, &session, &resources);
        let error = controller.error().unwrap_or_default().to_owned();
        assert!(error.contains("Flanges 1 and 2"), "{error}");
        assert!(!controller.can_apply(&session, &resources));
    }

    #[test]
    fn add_flange_previews_an_in_place_edit_and_preserves_attached_hardware() {
        let mut session = session();
        let resources = ProjectResources::default();
        let mut controller = ModelToolController::default();
        controller.set_backend(Box::new(native_fixture::NativeBackend::new()));
        controller
            .begin_sheet(&session, &resources, Channel::Ui)
            .unwrap();
        assert_eq!(controller.label(), "Create sheet part");
        controller
            .preview(&session, &resources, Channel::Ui)
            .unwrap();
        settle(&mut controller, &session, &resources);
        let sheet = controller.apply(&mut session, &resources).unwrap()[0].clone();

        controller
            .begin_sheet_flange(&session, &resources, sheet.body, Channel::Ui)
            .unwrap();
        select_sheet_edge(&mut controller);
        assert!(click(&mut controller, &session, [100., 100., 0.], true));
        controller
            .preview(&session, &resources, Channel::Ui)
            .unwrap();
        settle(&mut controller, &session, &resources);
        assert_eq!(
            controller.apply(&mut session, &resources).unwrap(),
            std::slice::from_ref(&sheet)
        );

        let fastener = MountingPattern {
            preset: HardwarePreset::Screw {
                thread: Thread::M3,
                length: length(10.),
                washers: false,
                nut: false,
            },
            face: CutoutFace::Flange { index: 0 },
            side: HardwareSide::Material,
            points: vec![[length(100.), length(10.)]],
        };
        let prepared = model::prepare_sheet_fasteners(
            &session,
            session.revision(),
            Actor::local(Channel::Ui),
            sheet.feature,
            &[fastener],
        )
        .unwrap();
        session.commit(prepared.model.prepared).unwrap();
        let original = model::read_sheet(session.document(), sheet.feature).unwrap();
        let hardware = model::sheet_hardware(session.document(), sheet.feature).unwrap();

        controller
            .begin_sheet_flange(&session, &resources, sheet.body, Channel::Ui)
            .unwrap();
        select_sheet_edge(&mut controller);
        assert_eq!(controller.label(), "Add flange");
        assert!(controller.preview_waits_for_input());
        assert!(!controller.can_apply(&session, &resources));
        assert!(!click(&mut controller, &session, [100., 100., 0.], true));
        assert!(click(&mut controller, &session, [100., 0., 0.], true));
        assert!(!controller.preview_waits_for_input());

        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(Default::default(), |ui| {
            controller.tick_auto_preview(ui, &session, &resources, true);
        });
        output.textures_delta.clear();
        settle(&mut controller, &session, &resources);
        assert_eq!(controller.error(), None);
        assert!(controller.can_apply(&session, &resources));
        assert_eq!(
            controller.apply(&mut session, &resources).unwrap(),
            vec![sheet.clone()]
        );
        let after = model::read_sheet(session.document(), sheet.feature).unwrap();
        assert_eq!(
            after.flanges.iter().map(|f| f.edge).collect::<Vec<_>>(),
            [2, 0]
        );
        let mut expected = original;
        expected.flanges.push(after.flanges[1].clone());
        assert_eq!(after, expected);
        assert_eq!(
            model::sheet_hardware(session.document(), sheet.feature).unwrap(),
            hardware
        );
    }
}
