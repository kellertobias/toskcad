use super::*;
use crate::application::ui_harness::Harness;
use multicad_core::{
    model::{PrimitiveFrame, PrimitiveParameters, PrimitiveRequest, length},
    project_file,
};

fn block() -> (Session, EntityId) {
    let mut session = Session::new(Document::new("Studio").unwrap()).unwrap();
    let part = PrimitiveRequest::new(
        "Housing",
        PrimitiveParameters::Box {
            size: [90., 80., 65.].map(length),
            frame: PrimitiveFrame::default(),
        },
    );
    let edit = model::prepare_primitive(&session, 0, Actor::local(Channel::Ui), &part).unwrap();
    session.commit(edit.prepared).unwrap();
    (session, part.body)
}

fn ready(h: &mut Harness) {
    h.until_with_timeout(
        "current camera preview",
        std::time::Duration::from_secs(60),
        |app| {
            let p = app.current();
            let s = &p.studio;
            assert!(s.error.is_none(), "{:?}", s.error);
            app.render_ready()
        },
    );
}

#[test]
fn studio_places_lights_switches_cameras_and_reopens_a_surface() {
    let (session, body) = block();
    let mut h = Harness::new(session.document().clone());
    h.click_label("Render");
    assert_eq!(h.app.mode, Mode::Render);
    ready(&mut h);
    let center = h.app.current().studio.rect.unwrap().center();
    h.click_label("Save camera");
    let id = h.app.current().studio.selected.unwrap();
    let original = h.app.current().studio.config.clone();
    ready(&mut h);
    h.click_label("Lights");
    h.click_label("Add point light");
    let before = h.app.current().studio.config.lights[1].clone();
    h.click_label("Place light");
    h.click_at(center);
    ready(&mut h);
    assert_ne!(before, h.app.current().studio.config.lights[1]);
    h.click_label("Cameras");
    h.click_label("Aim camera");
    h.click_at(center);
    assert_ne!(
        h.app.current().studio.config.camera.target_mm,
        original.camera.target_mm
    );
    h.click_label("Orthographic");
    h.click_label("Save as new");
    let other = h.app.current().studio.selected.unwrap();
    assert_ne!(id, other);
    ready(&mut h);
    let edited = h.app.current().studio.config.clone();
    assert!(matches!(
        edited.camera.projection,
        Projection::Orthographic { .. }
    ));
    h.click_at(center);
    assert_eq!(h.app.current().studio.part, Some(body));
    h.app.current_mut().studio.face = None;
    let appearance = Appearance {
        color_rgba: [200, 30, 40, 255],
        roughness: 0.2,
        metallic: 0.9,
    };
    h.app.current_mut().studio.draft = Some((body, appearance.clone()));
    h.click_label("Apply");
    ready(&mut h);
    h.click_label("Camera 2");
    h.click_label("Camera 1");
    assert_eq!(h.app.current().studio.selected, Some(id));
    assert_eq!(h.app.current().studio.config, original);
    let project = ProjectFile::new(h.app.current().session.document().clone()).unwrap();
    let mut bytes = Vec::new();
    project_file::write(&project, &mut bytes, Default::default()).unwrap();
    let opened = project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project
    .document;
    assert_eq!(model::read_render_scene(&opened, other).unwrap(), edited);
    assert_eq!(model::read_render_scene(&opened, id).unwrap(), original);
    assert_eq!(
        materials::resolve(&opened, body).unwrap().appearance,
        appearance
    );
}

#[test]
fn saved_camera_preserves_custom_fov_empty_rig_scope_and_undo() {
    let (mut session, body) = block();
    let saved = RenderScene {
        camera: RenderCamera {
            eye_mm: [200., -200., 150.],
            target_mm: [45., 40., 32.5],
            projection: Projection::Perspective { fov_deg: 51. },
        },
        lights: vec![],
        parts: vec![body],
        ..Default::default()
    };
    let (id, edit) = model::prepare_render_scene(
        &session,
        session.revision(),
        Actor::local(Channel::Ui),
        None,
        "Legacy view",
        &saved,
    )
    .unwrap();
    session.commit(edit).unwrap();
    let mut h = Harness::with_size(session.document().clone(), egui::vec2(1024., 600.));
    h.click_label("Render");
    ready(&mut h);
    assert_eq!(h.app.current().studio.selected, Some(id));
    assert_eq!(h.app.current().studio.config, saved);
    h.click_label("Lights");
    h.click_label("Add sun");
    h.click_label("Save camera");
    assert_eq!(h.app.current().studio.config.lights.len(), 1);
    h.app.invoke(Command::Undo, &[], Channel::Ui).unwrap();
    assert_eq!(h.app.current().studio.config, saved);
    h.app.invoke(Command::Redo, &[], Channel::Ui).unwrap();
    assert_eq!(h.app.current().studio.config.lights.len(), 1);
}

#[test]
fn studio_keeps_named_viewpoints_focus_and_face_finishes_in_one_scene() {
    let (session, body) = block();
    let mut h = Harness::new(session.document().clone());
    h.click_label("Render");
    ready(&mut h);
    let center = h.app.current().studio.rect.unwrap().center();
    let original = h.app.current().studio.config.camera;
    h.click_label("Add camera");
    h.click_label("Depth of field");
    h.click_label("Aim camera");
    h.click_at(center);
    ready(&mut h);
    let second = h.app.current().studio.config.camera;
    assert_ne!(original, second);
    h.click_label("Main camera");
    assert_eq!(h.app.current().studio.config.camera, original);
    assert!(h.app.current().studio.config.studio.focus.is_none());
    h.click_label("View 1");
    assert!(h.app.current().studio.config.studio.focus.is_some());
    h.click_label("Background");
    h.click_label("Gradient");
    ready(&mut h);
    h.click_at(center);
    assert!(h.app.current().studio.face.is_some());
    h.click_label("Satin blue");
    h.click_label("Apply");
    h.click_label("Save scene");
    let p = h.app.current();
    let mut bytes = Vec::new();
    project_file::write(
        &ProjectFile::new(p.session.document().clone()).unwrap(),
        &mut bytes,
        Default::default(),
    )
    .unwrap();
    let file = project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project;
    let saved = model::read_render_scene(&file.document, p.studio.selected.unwrap()).unwrap();
    let mut reopened = Harness::new(file.document);
    reopened.click_label("Render");
    ready(&mut reopened);
    let p2 = reopened.app.current();
    let scene = super::super::render::current_source(p2).unwrap();
    let finish = &saved.studio.finishes[0];
    let snapshot = scene.topology_snapshot(finish.owner).unwrap();
    use multicad_core::references::{self, Resolution};
    assert!(matches!(
        references::resolve(&finish.intent, &snapshot, snapshot.revision),
        Resolution::Resolved { .. }
    ));
    assert_eq!(saved.studio.other_cameras[0].camera, original);
    assert_eq!(saved.camera, second);
    assert!(saved.studio.focus.is_some());
    assert!(matches!(
        saved.studio.background,
        model::RenderBackground::Gradient { .. }
    ));
    assert_eq!(
        saved.studio.finishes[0].appearance.color_rgba,
        [34, 112, 185, 255]
    );
    assert_eq!(
        materials::resolve(session.document(), body)
            .unwrap()
            .appearance,
        materials::resolve(p.session.document(), body)
            .unwrap()
            .appearance
    );
}

#[test]
fn studio_preview_settles_and_optical_settings_change_pixels() {
    let (session, _) = block();
    let mut h = Harness::new(session.document().clone());
    h.click_label("Render");
    ready(&mut h);
    let p = h.app.current_mut();
    let scene = super::super::render::current_source(p).unwrap();
    let mut settings = p.studio.config.clone();
    let image = |settings: &RenderScene| {
        raster::render(
            scene,
            settings,
            &Looks::new(),
            &BTreeSet::new(),
            RenderArea::full([160, 90]),
        )
        .unwrap()
    };
    let solid = image(&settings);
    settings.studio.background = model::RenderBackground::Studio {
        floor_rgb: [155, 161, 170],
    };
    let room = image(&settings);
    assert_ne!(solid.pixels[89 * 160], room.pixels[89 * 160]);
    settings.studio.focus = Some(model::RenderFocus {
        distance_mm: 140.,
        aperture_mm: 12.,
    });
    let blurred = image(&settings);
    assert!(
        room.pixels
            .iter()
            .zip(&blurred.pixels)
            .filter(|(a, b)| a != b)
            .count()
            > 60
    );
    settings.studio.focus = None;
    assert_eq!(room.pixels, image(&settings).pixels);
    let before = p.studio.config.camera;
    tools::orbit(&mut p.studio.config.camera, egui::vec2(60., 10.), 0.);
    p.studio.settling = Some(std::time::Instant::now() + std::time::Duration::from_secs(5));
    h.until_with_timeout(
        "interactive frame",
        std::time::Duration::from_secs(10),
        |app| {
            app.current()
                .studio
                .shown
                .as_ref()
                .is_some_and(|f| f.area.interactive)
        },
    );
    assert!(!h.app.render_ready());
    let p = h.app.current_mut();
    assert_ne!(p.studio.config.camera, before);
    p.studio.settling = None;
    ready(&mut h);
    assert!(h.app.render_ready());
    assert_eq!(
        h.app.current().studio.texture.as_ref().unwrap().size(),
        RenderArea::preview(h.app.current().studio.rect.unwrap(), false).size
    );
}

#[test]
fn preview_keeps_the_saved_composition_and_gradient_in_both_lenses() {
    let (session, _) = block();
    let h = Harness::new(session.document().clone());
    let scene = super::super::render::current_source(h.app.current()).unwrap();
    let mut scene_config = RenderScene::default();
    scene_config.studio.background = model::RenderBackground::Gradient {
        bottom_rgb: [40, 95, 115],
    };
    for projection in [
        Projection::Perspective { fov_deg: 45. },
        Projection::Orthographic { height_mm: 115. },
    ] {
        scene_config.camera = RenderCamera {
            eye_mm: [45., -150., 32.5],
            target_mm: [45., 40., 32.5],
            projection,
        };
        let draw = |area| {
            raster::render(scene, &scene_config, &Looks::new(), &BTreeSet::new(), area).unwrap()
        };
        let still = draw(RenderArea::full([160, 90]));
        let wide = draw(RenderArea {
            size: [230, 150],
            frame: [160., 90.],
            interactive: false,
        });
        assert_ne!(still[(0, 0)], still[(0, 89)]);
        assert_ne!(still[(0, 45)], still[(80, 45)]);
        for y in 0..90 {
            for x in 0..160 {
                assert_eq!(
                    still[(x, y)],
                    wide[(x + 35, y + 30)],
                    "pixel {x},{y} {projection:?}"
                );
            }
        }
    }
}

#[test]
fn picking_above_the_frame_and_resizing_use_the_same_camera() {
    let (session, _) = block();
    let mut h = Harness::new(session.document().clone());
    h.click_label("Render");
    ready(&mut h);
    let camera = RenderCamera {
        eye_mm: [45., -150., 32.5],
        target_mm: [45., 40., 32.5],
        projection: Projection::Orthographic { height_mm: 42. },
    };
    h.app.current_mut().studio.config.camera = camera;
    for size in [egui::vec2(1024., 900.), egui::vec2(1760., 640.)] {
        h.resize(size);
        ready(&mut h);
        let studio = &h.app.current().studio;
        assert_eq!(camera, studio.config.camera);
        let pane = studio.rect.unwrap();
        let frame = canvas::camera_frame(pane);
        assert!(pane.shrink(5.).contains_rect(frame));
        assert!((frame.aspect_ratio() - 16. / 9.).abs() < 0.0001);
        let area = studio.shown.as_ref().unwrap().area;
        assert!(area.size[0] * area.size[1] <= PREVIEW_PIXELS);
        for (i, length) in [pane.width(), pane.height()].into_iter().enumerate() {
            let displayed = area.size[i] as f64 * f64::from(frame.height()) / area.frame[1];
            assert!(displayed + 0.001 >= f64::from(length));
        }
        let click = frame.center() - egui::vec2(0., frame.height() * 0.54);
        assert!(pane.contains(click) && !frame.contains(click));
        h.app.current_mut().studio.pick = Pick::Target;
        h.click_at(click);
        let [x, y, z] = h.app.current().studio.config.camera.target_mm;
        assert!(
            (x - 45.).abs() < 0.01 && y.abs() < 0.01 && (z - 55.18).abs() < 0.01,
            "{x} {y} {z}"
        );
        h.app.current_mut().studio.config.camera = camera;
    }
}

#[test]
fn saved_camera_png_uses_studio_lighting_and_rejects_stale_geometry() {
    fn evaluate(session: &Session) -> Arc<Scene> {
        let doc = session.document();
        let model = multicad_model::Compiler::default()
            .compile(doc, session.revision())
            .unwrap();
        crate::modeling::native_fixture::scene(doc, model.snapshot(), 1).unwrap()
    }
    fn pixels(bytes: &[u8]) -> Vec<u8> {
        let mut reader = png::Decoder::new(std::io::Cursor::new(bytes))
            .read_info()
            .unwrap();
        let mut rgb = vec![0; reader.output_buffer_size().unwrap()];
        let frame = reader.next_frame(&mut rgb).unwrap();
        assert_eq!([frame.width, frame.height], [160, 96]);
        assert_eq!(frame.color_type, png::ColorType::Rgb);
        rgb
    }

    let (mut session, body) = block();
    let mut studio = Studio {
        name: "Front".into(),
        config: RenderScene {
            camera: RenderCamera {
                eye_mm: [45., -300., 32.5],
                target_mm: [45., 40., 32.5],
                projection: Projection::Orthographic { height_mm: 120. },
            },
            background_rgb: [13, 31, 57],
            parts: vec![body],
            ..Default::default()
        },
        ..Default::default()
    };
    studio.save(&mut session).unwrap();
    let camera = studio.selected.unwrap();
    let source = evaluate(&session);
    let render = |session: &Session, scene: &Arc<Scene>| {
        render_scene_png(session.document(), scene, camera, 160, 96)
    };
    let lit = pixels(&render(&session, &source).unwrap());
    assert_eq!(&lit[..3], &[13, 31, 57]);
    let center = 3 * (48 * 160 + 80);
    assert_ne!(&lit[center..center + 3], &lit[..3]);
    assert!(render_scene_png(session.document(), &source, body, 160, 96).is_err());

    studio.config.lights.clear();
    studio.save(&mut session).unwrap();
    assert!(
        render(&session, &source)
            .unwrap_err()
            .contains("current document")
    );
    let unlit = pixels(&render(&session, &evaluate(&session)).unwrap());
    assert_eq!(&lit[..3], &unlit[..3]);
    assert!(lit[center] > unlit[center]);
}

#[test]
fn render_resolution_is_bounded_before_allocating_buffers() {
    for [width, height] in [[4096, 2160], [2160, 4096], [8192, 1]] {
        assert!(validate_render_size(width, height).is_ok());
    }
    for [width, height] in [[0, 1], [1, 0], [8193, 1], [4096, 2161], [u32::MAX; 2]] {
        assert!(validate_render_size(width, height).is_err());
    }
}

#[test]
fn place_cutaway_in_drawing_and_keep_the_original_scene() {
    use multicad_core::drawings;
    let (session, _) = block();
    let mut h = Harness::with_size(session.document().clone(), egui::vec2(1360., 960.));
    h.ctx.all_styles_mut(|s| s.animation_time = 0.);
    h.click_label("Render");
    ready(&mut h);
    h.click_label("Save camera");
    ready(&mut h);
    let original = h.app.current().studio.selected.unwrap();
    h.click_label("Place on sheet");
    h.click_label("Cutaway");
    ready(&mut h);
    h.click_label("Reverse side");
    ready(&mut h);
    let cut = h.app.current().studio.config.studio.section.unwrap();
    assert!(cut.keep_positive);
    h.click_label("Save new scene and place");
    h.until_with_timeout(
        "placed snapshot",
        std::time::Duration::from_secs(90),
        |app| {
            assert!(
                app.current().studio.error.is_none(),
                "{:?}",
                app.current().studio.error
            );
            app.mode == Mode::Drawings
        },
    );
    h.frame(vec![]);
    let p = h.app.current();
    assert!(!p.studio.pending());
    let doc = p.session.document();
    let saved = p.studio.selected.unwrap();
    assert_ne!(saved, original);
    assert_eq!(
        model::read_render_scene(doc, saved).unwrap().studio.section,
        Some(cut)
    );
    assert!(
        model::read_render_scene(doc, original)
            .unwrap()
            .studio
            .section
            .is_none()
    );
    let book = drawings::books(doc).next().unwrap();
    let pages = drawings::read(doc, book).unwrap().pages;
    let image = &pages[0].renders[0].image;
    assert_eq!(image.size, [1920, 1080]);
    assert!(
        image
            .rgba()
            .unwrap()
            .as_chunks::<4>()
            .0
            .windows(2)
            .any(|p| p[0] != p[1])
    );
    let mut bytes = Vec::new();
    project_file::write(
        &ProjectFile::new(doc.clone()).unwrap(),
        &mut bytes,
        Default::default(),
    )
    .unwrap();
    let reopened = project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project
    .document;
    assert_eq!(
        drawings::read(&reopened, book).unwrap().pages[0].renders[0]
            .image
            .hash,
        image.hash
    );
    let session = &mut h.app.current_mut().session;
    session
        .undo(session.revision(), Actor::local(Channel::Ui))
        .unwrap();
    assert!(session.document().get(book).is_none());
    assert!(session.document().get(saved).is_none());
    assert!(session.document().get(original).is_some());
}
