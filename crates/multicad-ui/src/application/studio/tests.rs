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
        raster::render(scene, settings, &Looks::new(), &BTreeSet::new(), [160, 90]).unwrap()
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
                .is_some_and(|f| f.interactive)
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
        PREVIEW
    );
}
