use super::*;
use crate::viewport::{Instance, PickFilter, PickOptions, SceneStamp, Transform};
use multicad_core::document::Placement;
use multicad_kernel::{MeshOptions, Solid};
use std::{
    future::Future,
    task::{Context, Poll, Wake, Waker},
    time::Duration,
};

impl Renderer {
    fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene: &Arc<Scene>,
        view: View,
    ) {
        self.prepare_pane(device, queue, scene, view, 0, 0);
    }
}

fn wait<T>(future: impl Future<Output = T>) -> T {
    struct Thread(std::thread::Thread);
    impl Wake for Thread {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = Waker::from(Arc::new(Thread(std::thread::current())));
    let mut context = Context::from_waker(&waker);
    let mut future = Box::pin(future);
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    loop {
        if let Poll::Ready(value) = future.as_mut().poll(&mut context) {
            return value;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "GPU request timed out"
        );
        std::thread::park_timeout(Duration::from_millis(20));
    }
}

const CUT: f64 = 40.;
const DETAIL: [f32; 3] = [40., 0.23431458, 39.765686];

fn closeup_scene() -> (Arc<Scene>, EntityId) {
    use multicad_core::references::{AnalyticGeometry, Origin};
    use multicad_kernel::{EdgeTreatment, TreatmentEdge};

    let small = EntityId::new();
    let round = EntityId::new();
    let large = EntityId::new();
    let stock = Solid::box_named([80., 60., 40.], small, Default::default()).unwrap();
    let topology = stock.topology_snapshot(small, 0).unwrap();
    let edge = topology
        .elements
        .iter()
        .find(|edge| {
            edge.key.kind == TopologyKind::Edge
                && matches!(
                    edge.geometry,
                    Some(AnalyticGeometry::Line { a_mm, b_mm })
                        if (a_mm[0] - b_mm[0]).abs() > 70.
                            && a_mm[1..] == [0., 40.] && b_mm[1..] == [0., 40.]
                )
        })
        .unwrap();
    let filleted = stock
        .treat_edges_named(
            &[TreatmentEdge {
                key: edge.key,
                origin: Origin {
                    source: round,
                    role: "closeup-edge".into(),
                },
            }],
            EdgeTreatment::Fillet { radius_mm: 0.8 },
            round,
            Default::default(),
        )
        .unwrap();
    let distant = Solid::box_named([3600., 2400., 4000.], large, Default::default()).unwrap();
    let display = |id, source: Solid| {
        let mesh = source
            .mesh(MeshOptions {
                linear_deflection_mm: 0.002,
                angular_deflection_rad: 0.08,
                ..Default::default()
            })
            .unwrap();
        Arc::new(
            Geometry::new(
                id,
                mesh.vertices.as_chunks::<3>().0.to_vec(),
                mesh.indices,
                mesh.face_indices,
                source.topology_snapshot(id, 0).unwrap().elements,
            )
            .unwrap(),
        )
    };
    let scene = Scene::new(
        SceneStamp {
            document: EntityId::new(),
            revision: 0,
            generation: 1,
        },
        vec![display(round, filleted), display(large, distant)],
        vec![
            Instance {
                id: small,
                geometry: round,
                transform: Default::default(),
                color: [210, 170, 35, 255],
            },
            Instance {
                id: large,
                geometry: large,
                transform: Transform::from_placement(Placement {
                    translation_mm: [1600., -600., -5000.],
                    ..Default::default()
                })
                .unwrap(),
                color: [100, 170, 235, 255],
            },
        ],
    )
    .unwrap();
    (Arc::new(scene), small)
}

fn closeup_projection(rect: egui::Rect, camera: Camera, point: [f32; 3]) -> egui::Pos2 {
    let [x, y, _] = camera.project(point, rect);
    egui::pos2(x, y)
}

fn closeup_camera(
    scene: &Scene,
    rect: egui::Rect,
    perspective: bool,
    section: Option<SectionPlane>,
) -> Camera {
    let mut camera = Camera {
        yaw: Camera::PLAN_YAW,
        pitch: std::f32::consts::FRAC_PI_2,
        perspective,
        ..Default::default()
    };
    let bounds = scene.world_bounds().unwrap();
    camera.fit(
        &bounds.map(|corner| corner.map(|coordinate| coordinate as f32)),
        rect,
    );
    let pointer = closeup_projection(rect, camera, DETAIL);
    assert!(rect.contains(pointer));
    let ctx = egui::Context::default();
    for frame in 0..6 {
        let mut events = vec![egui::Event::PointerMoved(pointer)];
        match frame {
            1..=3 => events.push(egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                delta: egui::vec2(0., 30.),
                modifiers: egui::Modifiers::NONE,
                phase: egui::TouchPhase::Move,
            }),
            4 => events.push(egui::Event::Zoom(4.)),
            _ => {}
        }
        ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(rect),
                events,
                ..Default::default()
            },
            |ui| {
                let response = ui.interact(
                    rect,
                    egui::Id::new("closeup-wheel"),
                    egui::Sense::click_and_drag(),
                );
                crate::camera_gestures::navigate_view(
                    ui,
                    &response,
                    &mut camera,
                    crate::camera_gestures::Navigation::Model,
                    Some((scene, section)),
                );
            },
        )
        .drop_without_applying_deltas();
    }
    assert_eq!(camera.scale, 100.);
    assert!(pointer.distance(closeup_projection(rect, camera, DETAIL)) < 3.);
    camera
}

fn closeup_hit(
    scene: &Scene,
    camera: Camera,
    rect: egui::Rect,
    x: f32,
    section: Option<SectionPlane>,
) -> Option<crate::viewport::Hit> {
    scene.pick_screen_with(
        camera,
        rect,
        closeup_projection(rect, camera, [x, DETAIL[1], DETAIL[2]]),
        PickOptions {
            filter: PickFilter::Faces,
            include_hidden: false,
            section,
        },
    )
}

#[test]
fn closeup_wheel_keeps_the_native_fillet_pickable_with_explicit_section() {
    let (scene, small) = closeup_scene();
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(256., 256.));
    let section = SectionPlane::new([1., 0., 0.], CUT).unwrap();
    let active_while_zooming = SectionPlane::new([1., 0., 0.], CUT - 0.5).unwrap();
    for perspective in [true, false] {
        let camera = closeup_camera(&scene, rect, perspective, Some(active_while_zooming));
        let picked = closeup_hit(&scene, camera, rect, 40., None).unwrap();
        assert_eq!(picked.instance, small);
        assert!((picked.point_mm[2] - f64::from(DETAIL[2])).abs() < 0.02);
        assert_eq!(
            closeup_hit(&scene, camera, rect, 40.15, Some(section))
                .unwrap()
                .instance,
            small
        );
        assert!(closeup_hit(&scene, camera, rect, 39.85, Some(section)).is_none());
        if !perspective {
            let mut in_front_of_nominal_eye = camera;
            in_front_of_nominal_eye.target[2] = 20.;
            assert!(in_front_of_nominal_eye.project(DETAIL, rect)[2] < 0.);
            assert_eq!(
                closeup_hit(&scene, in_front_of_nominal_eye, rect, 40., None)
                    .unwrap()
                    .instance,
                small
            );
        }
    }
}

#[test]
#[ignore = "Requires an available GPU; run explicitly on physical hardware"]
fn gpu_closeup_retains_the_fillet_and_section_with_much_larger_geometry() {
    let (scene, _) = closeup_scene();
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(256., 256.));
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter =
        wait(instance.request_adapter(&Default::default())).expect("GPU adapter required");
    let (device, queue) = wait(adapter.request_device(&Default::default())).unwrap();
    let mut renderer = Renderer::new(&device, wgpu::TextureFormat::Rgba8Unorm);
    let (color, depth, readback) = targets(&device);
    let section = SectionPlane::new([1., 0., 0.], CUT).unwrap();
    for perspective in [true, false] {
        let mut camera = closeup_camera(&scene, rect, perspective, None);
        if !perspective {
            camera.target[2] = 20.;
        }
        let pixel = |x| {
            let point = closeup_projection(rect, camera, [x, DETAIL[1], DETAIL[2]]);
            (point.y as usize * 256 + point.x as usize) * 4
        };
        for cut in [None, Some(section)] {
            renderer.prepare(
                &device,
                &queue,
                &scene,
                View {
                    camera,
                    size: rect.size(),
                    selection: None,
                    section: cut,
                    style: DisplayStyle::Filled,
                    references: Arc::default(),
                    origin_axes: false,
                },
            );
            let pixels = capture(
                &device,
                &queue,
                &renderer,
                &color,
                &depth,
                &readback,
                DisplayStyle::Filled,
            );
            assert!(
                pixels[pixel(40.15)] > 50,
                "visible fillet, perspective={perspective}, section={cut:?}"
            );
            assert_eq!(
                pixels[pixel(39.85)] > 50,
                cut.is_none(),
                "clipped side, perspective={perspective}, section={cut:?}"
            );
        }
    }
}

#[test]
fn solid_shader_validates_without_a_gpu() {
    let module = naga::front::wgsl::parse_str(SOLID_SHADER).expect("WGSL must parse in CI");
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::empty(),
    )
    .validate(&module)
    .expect("WGSL must validate with baseline GPU capabilities");
}

#[test]
#[ignore = "Requires an available GPU; run explicitly on physical hardware"]
fn gpu_keeps_four_prepared_views_independent_while_sharing_geometry() {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter =
        wait(instance.request_adapter(&Default::default())).expect("GPU adapter required");
    let (device, queue) = wait(adapter.request_device(&Default::default())).unwrap();
    let mut renderer = Renderer::new(&device, wgpu::TextureFormat::Rgba8Unorm);
    let id = EntityId::new();
    let solid = Solid::box_named([110., 62., 32.], id, Default::default()).unwrap();
    let mesh = solid.mesh(MeshOptions::default()).unwrap();
    let geometry = Arc::new(
        Geometry::new(
            id,
            mesh.vertices.as_chunks::<3>().0.to_vec(),
            mesh.indices,
            mesh.face_indices,
            solid.topology_snapshot(id, 0).unwrap().elements,
        )
        .unwrap(),
    );
    let stamp = SceneStamp {
        document: EntityId::new(),
        revision: 0,
        generation: 0,
    };
    let scene = Arc::new(
        Scene::new(
            stamp,
            vec![geometry],
            vec![Instance {
                id,
                geometry: id,
                transform: Transform::default(),
                color: [72, 152, 236, 255],
            }],
        )
        .unwrap(),
    );
    let views = [
        (-0.64, 0.62, true, None, true),
        (0., 0., false, None, false),
        (
            std::f32::consts::FRAC_PI_2,
            0.,
            false,
            Some(SectionPlane::new([1., 0., 0.], 55.).unwrap()),
            true,
        ),
        (0., std::f32::consts::FRAC_PI_2, false, None, false),
    ]
    .map(|(yaw, pitch, perspective, section, origin_axes)| View {
        camera: Camera {
            target: [55., 31., 16.],
            scale: 1.6,
            yaw,
            pitch,
            perspective,
            roll: 0.,
        },
        size: egui::vec2(256., 256.),
        selection: None,
        style: DisplayStyle::Filled,
        section,
        references: Arc::default(),
        origin_axes,
    });
    let (color, depth, readback) = targets(&device);
    let render = |renderer: &Renderer, slot| {
        capture_pane(
            &device,
            &queue,
            renderer,
            &color,
            &depth,
            &readback,
            (DisplayStyle::Filled, slot),
        )
    };

    let isolated = views.each_ref().map(|view| {
        renderer.prepare(&device, &queue, &scene, view.clone());
        render(&renderer, 0)
    });
    for (i, image) in isolated.iter().enumerate() {
        assert!(
            image
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|pixel| pixel[2] > 70 && pixel[2] > pixel[1])
                .count()
                > 500,
            "pane {i} must contain the projected solid"
        );
        assert!(isolated[..i].iter().all(|other| other != image));
    }

    // egui finishes every prepare before painting any callback.
    for (slot, view) in views.iter().enumerate() {
        renderer.prepare_pane(&device, &queue, &scene, view.clone(), slot, 1);
    }
    renderer.finish_prepare(1);
    for (slot, expected) in isolated.iter().enumerate() {
        assert_eq!(&render(&renderer, slot), expected, "pane {slot}");
        assert!(Arc::ptr_eq(
            renderer.panes[0].scene.as_ref().unwrap(),
            renderer.panes[slot].scene.as_ref().unwrap(),
        ));
    }
    assert_eq!(renderer.meshes.len(), 1);

    let highlighted = View {
        selection: Some(Selection::Part(id)),
        ..views[3].clone()
    };
    renderer.prepare_pane(&device, &queue, &scene, highlighted, 3, 1);
    assert!(Arc::ptr_eq(
        &renderer.draws(0)[0].mesh,
        &renderer.draws(3)[0].mesh,
    ));
    assert_ne!(render(&renderer, 3), isolated[3]);
    assert_eq!(render(&renderer, 0), isolated[0]);

    // A flat shelf face only has corner vertices. Its midspan must still
    // show the computed peak, without tinting another pane's shared mesh.
    let mut shelf = scene.as_ref().clone();
    shelf.false_color = true;
    shelf.contours.insert(
        id,
        crate::viewport::ForceContour {
            axis: 0,
            start: 0.,
            end: 110.,
            values: vec![-1., 2., -1.],
            stops: [
                [0, 0, 255, 255],
                [64, 0, 191, 255],
                [128, 0, 128, 255],
                [191, 0, 64, 255],
                [255, 0, 0, 255],
            ],
        },
    );
    renderer.prepare_pane(&device, &queue, &Arc::new(shelf), views[1].clone(), 1, 1);
    let span = render(&renderer, 1);
    let pixel = |x: usize| &span[(128 * 256 + x) * 4..(128 * 256 + x) * 4 + 3];
    assert!(pixel(128)[0] > 245 && pixel(128)[2] < 10);
    for x in [44, 212] {
        assert!(pixel(x)[2] > 230 && pixel(x)[0] < 25);
    }
    assert!(pixel(84)[0].abs_diff(pixel(84)[2]) < 13);
    assert_eq!(pixel(65), [0, 0, 255]);
    assert_eq!(pixel(105), [255, 0, 0]);
    assert_eq!(render(&renderer, 0), isolated[0]);

    renderer.prepare_pane(&device, &queue, &scene, views[0].clone(), 0, 2);
    renderer.finish_prepare(2);
    assert!(renderer.panes[1..].iter().all(|pane| pane.scene.is_none()));
}

#[test]
#[ignore = "Requires an available GPU; run explicitly on physical hardware"]
fn gpu_renders_native_solids_with_depth_projection_highlight_and_cached_meshes() {
    render_native_gpu(false);
}
#[test]
#[ignore = "Requires an available GPU; run explicitly on physical hardware"]
fn gpu_renders_source_face_materials_with_selection_and_edges() {
    render_native_gpu(true);
}
fn render_native_gpu(material_palette: bool) {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter =
        wait(instance.request_adapter(&Default::default())).expect("GPU adapter required");
    println!("Physical GPU check: {:?}", adapter.get_info());
    let (device, queue) = wait(adapter.request_device(&Default::default())).unwrap();
    let mut renderer = Renderer::new(&device, wgpu::TextureFormat::Rgba8Unorm);
    let id = EntityId::new();
    let solid = Solid::box_named([100., 60., 18.], id, Default::default()).unwrap();
    let mesh = solid.mesh(MeshOptions::default()).unwrap();
    let cap = solid
        .topology_snapshot(id, 0)
        .unwrap()
        .elements
        .into_iter()
        .find(|e| {
            e.key.kind == multicad_core::references::TopologyKind::Face
                && e.origins.iter().any(|o| o.role == "cap.end")
        })
        .unwrap()
        .key
        .ordinal;
    let geometry = Arc::new(
        Geometry::new(
            id,
            mesh.vertices.as_chunks::<3>().0.to_vec(),
            mesh.indices,
            mesh.face_indices,
            solid.topology_snapshot(id, 0).unwrap().elements,
        )
        .unwrap()
        .with_face_colors(if material_palette {
            BTreeMap::from([(cap, [20, 240, 20, 255])])
        } else {
            BTreeMap::new()
        })
        .unwrap()
        .with_topology_display(
            solid
                .display_edges(0.1)
                .unwrap()
                .into_iter()
                .map(|e| crate::viewport::DisplayEdge {
                    index: e.index,
                    points_mm: e.points_mm,
                })
                .collect(),
            solid
                .display_vertices()
                .unwrap()
                .into_iter()
                .map(|v| crate::viewport::DisplayPoint {
                    index: v.index,
                    position_mm: v.position_mm,
                })
                .collect(),
            0.1,
        )
        .unwrap(),
    );
    let far = Instance {
        id: EntityId::new(),
        geometry: id,
        transform: Transform::default(),
        color: [20, 20, 240, 255],
    };
    let near = Instance {
        id: EntityId::new(),
        geometry: id,
        transform: Transform::from_placement(Placement {
            translation_mm: [0., 0., 30.],
            ..Default::default()
        })
        .unwrap(),
        color: [240, 20, 20, 255],
    };
    let stamp = SceneStamp {
        document: EntityId::new(),
        revision: 0,
        generation: 0,
    };
    let (color, depth, readback) = targets(&device);
    let mut first_buffer = None;
    // CAD-152: a second face of the same instance comes from a highlight-only
    // overlay record; listing a side face first proves the overlay path.
    let side = solid
        .topology_snapshot(id, 0)
        .unwrap()
        .elements
        .into_iter()
        .find(|e| {
            e.key.kind == multicad_core::references::TopologyKind::Face && e.key.ordinal != cap
        })
        .unwrap()
        .key
        .ordinal;
    let edge = geometry
        .edges()
        .iter()
        .find(|edge| edge.points_mm.iter().all(|p| p[2] == 18.))
        .unwrap()
        .index;
    let mut images = vec![];
    for ((perspective, reverse, selection, oblique, style), section) in [
        (false, false, None, false, DisplayStyle::Filled),
        (true, true, None, false, DisplayStyle::Filled),
        (
            false,
            true,
            Some(Selection::Part(near.id)),
            false,
            DisplayStyle::Filled,
        ),
        (
            true,
            false,
            Some(Selection::Face {
                instance: near.id,
                ordinal: cap,
            }),
            false,
            DisplayStyle::Filled,
        ),
        (
            false,
            false,
            Some(Selection::Parts(Arc::new(BTreeSet::from([
                near.id, far.id,
            ])))),
            false,
            DisplayStyle::Filled,
        ),
        (
            true,
            false,
            Some(Selection::Faces(Arc::new(vec![
                (near.id, side),
                (near.id, cap),
            ]))),
            false,
            DisplayStyle::Filled,
        ),
        (
            false,
            false,
            Some(Selection::Edge {
                instance: near.id,
                ordinal: edge,
            }),
            false,
            DisplayStyle::Filled,
        ),
        (
            false,
            false,
            Some(Selection::Face {
                instance: near.id,
                ordinal: cap,
            }),
            false,
            DisplayStyle::Wire,
        ),
        (true, false, None, true, DisplayStyle::Filled),
        (true, false, None, true, DisplayStyle::AllEdges),
        (true, false, None, true, DisplayStyle::VisibleEdges),
        (true, false, None, true, DisplayStyle::Wire),
    ]
    .into_iter()
    .map(|case| (case, None))
    .chain([(
        (false, false, None, false, DisplayStyle::Filled),
        Some(SectionPlane::new([0., 0., -1.], -20.).unwrap()),
    )])
    .chain([(
        (
            false,
            false,
            Some(Selection::Parts(Arc::new(BTreeSet::from([
                near.id, far.id,
            ])))),
            false,
            DisplayStyle::Filled,
        ),
        Some(SectionPlane::new([0., 0., -1.], -20.).unwrap()),
    )])
    .chain(DisplayStyle::ALL.into_iter().map(|style| {
        (
            (false, false, None, false, style),
            Some(SectionPlane::new([1., 0., 0.], 60.).unwrap()),
        )
    })) {
        let parts = if reverse {
            vec![near.clone(), far.clone()]
        } else {
            vec![far.clone(), near.clone()]
        };
        let scene = Arc::new(Scene::new(stamp, vec![geometry.clone()], parts).unwrap());
        let camera = Camera {
            roll: 0.0,
            target: [50., 30., 48.],
            yaw: if oblique { -0.6 } else { Camera::PLAN_YAW },
            pitch: if oblique {
                0.6
            } else {
                std::f32::consts::FRAC_PI_2
            },
            scale: 2.,
            perspective,
        };
        renderer.prepare(
            &device,
            &queue,
            &scene,
            View {
                camera,
                size: egui::vec2(256., 256.),
                selection: selection.clone(),
                style,
                section,
                references: Arc::default(),
                origin_axes: false,
            },
        );
        assert_eq!(renderer.meshes.len(), 1);
        assert_eq!(renderer.draws(0).len(), 1);
        // Two instances plus one overlay record per extra face of an instance.
        let overlays = match &selection {
            Some(Selection::Faces(faces)) => faces.len() as u32 - 1,
            _ => 0,
        };
        assert_eq!(renderer.draws(0)[0].count, 2 + overlays);
        if let Some(buffer) = &first_buffer {
            assert_eq!(
                buffer, &renderer.meshes[&id].vertices,
                "Camera/instance edits reuploaded a cached mesh"
            );
        }
        first_buffer = Some(renderer.meshes[&id].vertices.clone());
        let pixels = capture(&device, &queue, &renderer, &color, &depth, &readback, style);
        let center = &pixels[(128 * 256 + 128) * 4..(128 * 256 + 128) * 4 + 4];
        let is_highlight = |pixel: &[u8]| pixel[0] > 210 && pixel[1] > 130 && pixel[2] < 80;
        let coverage = pixels
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[..3].iter().any(|v| *v > 40))
            .count();
        if section.is_some_and(|s| !s.contains([0.; 3])) {
            assert_eq!(
                &center[..3],
                &[0, 0, 0],
                "Section failed to remove the center"
            );
            for row in pixels.as_chunks::<1024>().0 {
                assert!(
                    row[..140 * 4]
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .all(|p| p[..3] == [0, 0, 0]),
                    "Clipped lines or faces remained visible"
                );
            }
            assert!(coverage > 50, "Section removed both sides");
        } else if section.is_some() {
            if selection.is_some() {
                assert!(
                    center[1] > 80,
                    "Rear selected instance lost its multi-selection highlight: {center:?}"
                );
            } else {
                assert!(
                    if material_palette {
                        u16::from(center[1]) > u16::from(center[0]) * 2
                    } else {
                        u16::from(center[2]) > u16::from(center[0]) * 2
                    },
                    "Section did not reveal the blue solid behind the red one: {center:?}"
                );
            }
        } else if style == DisplayStyle::Wire {
            if matches!(selection, Some(Selection::Face { .. })) {
                assert!(
                    is_highlight(center),
                    "Selected wireframe face is not visible: {center:?}"
                );
            } else {
                assert!(
                    (200..5000).contains(&coverage),
                    "Wireframe coverage is invalid: {coverage}"
                );
            }
        } else {
            assert!(
                if material_palette
                    && (selection.is_none() || matches!(selection, Some(Selection::Edge { .. })))
                {
                    u16::from(center[1]) > u16::from(center[0]) * 2
                } else {
                    u16::from(center[0]) > u16::from(center[2]) * 2
                },
                "Front red solid disappeared: {center:?}"
            );
            if matches!(selection, Some(Selection::Edge { .. })) {
                assert!(
                    pixels
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .any(|pixel| is_highlight(pixel)),
                    "Selected edge is not visible in filled mode"
                );
                assert!(!is_highlight(center), "Edge selection colored the face");
            } else if selection.is_some() {
                assert!(center[1] > 80, "Selection highlight missing: {center:?}");
            }
            assert!(coverage > 5000, "Viewport is mostly empty");
        }
        if oblique {
            images.push((style, pixels.to_vec()));
        }
        println!(
            "projection perspective={perspective}, reverse={reverse}, selection={selection:?}, oblique={oblique}, style={style:?}, center RGBA={center:?}"
        );
    }
    let image = |style| &images.iter().find(|(s, _)| *s == style).unwrap().1;
    let differences = |a: DisplayStyle, b: DisplayStyle| {
        image(a)
            .as_chunks::<4>()
            .0
            .iter()
            .zip(image(b).as_chunks::<4>().0)
            .filter(|(a, b)| a != b)
            .count()
    };
    assert!(
        differences(DisplayStyle::AllEdges, DisplayStyle::VisibleEdges) > 20,
        "Hidden edges did not change"
    );
    assert!(
        differences(DisplayStyle::Filled, DisplayStyle::VisibleEdges) > 20,
        "Visible edges did not render"
    );
}

const IMAGE_SIZE: wgpu::Extent3d = wgpu::Extent3d {
    width: 256,
    height: 256,
    depth_or_array_layers: 1,
};

fn targets(device: &wgpu::Device) -> (wgpu::Texture, wgpu::Texture, wgpu::Buffer) {
    let texture = |format, usage| {
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some("CAD physical render check"),
            size: IMAGE_SIZE,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
        })
    };
    let color = texture(
        wgpu::TextureFormat::Rgba8Unorm,
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
    );
    let depth = texture(
        wgpu::TextureFormat::Depth32Float,
        wgpu::TextureUsages::RENDER_ATTACHMENT,
    );
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("CAD pixel readback"),
        size: 256 * 256 * 4,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    (color, depth, readback)
}

fn capture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    renderer: &Renderer,
    color: &wgpu::Texture,
    depth: &wgpu::Texture,
    readback: &wgpu::Buffer,
    style: DisplayStyle,
) -> Vec<u8> {
    capture_pane(device, queue, renderer, color, depth, readback, (style, 0))
}

fn capture_pane(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    renderer: &Renderer,
    color: &wgpu::Texture,
    depth: &wgpu::Texture,
    readback: &wgpu::Buffer,
    (style, slot): (DisplayStyle, usize),
) -> Vec<u8> {
    let mut encoder = device.create_command_encoder(&Default::default());
    let view = color.create_view(&Default::default());
    let depth_view = depth.create_view(&Default::default());
    {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("CAD depth and projection test"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &depth_view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        renderer.paint(&mut pass, style, slot);
    }
    encoder.copy_texture_to_buffer(
        color.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: readback,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(256 * 4),
                rows_per_image: Some(256),
            },
        },
        IMAGE_SIZE,
    );
    queue.submit([encoder.finish()]);
    let (send, receive) = std::sync::mpsc::channel();
    readback
        .slice(..)
        .map_async(wgpu::MapMode::Read, move |result| {
            let _ = send.send(result);
        });
    device
        .poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: Some(Duration::from_secs(10)),
        })
        .unwrap();
    receive
        .recv_timeout(Duration::from_secs(5))
        .unwrap()
        .unwrap();
    let pixels = readback.slice(..).get_mapped_range().unwrap().to_vec();
    readback.unmap();
    pixels
}

fn save_capture(directory: &std::ffi::OsStr, name: &str, pixels: &[u8]) {
    let path = std::path::Path::new(directory).join(name);
    let mut encoder = png::Encoder::new(
        std::fs::File::create(path).unwrap(),
        IMAGE_SIZE.width,
        IMAGE_SIZE.height,
    );
    encoder.set_color(png::ColorType::Rgba);
    encoder
        .write_header()
        .unwrap()
        .write_image_data(pixels)
        .unwrap();
}

#[test]
#[ignore = "Requires an available GPU; run explicitly on physical hardware"]
fn gpu_preserves_osb_instance_tint_and_distinguishes_faces_from_cut_edges() {
    use crate::viewport::{StockSurface, StockSurfaces};
    use multicad_core::materials::StockFrame;

    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter =
        wait(instance.request_adapter(&Default::default())).expect("GPU adapter required");
    println!("Physical GPU check: {:?}", adapter.get_info());
    let (device, queue) = wait(adapter.request_device(&Default::default())).unwrap();
    let mut renderer = Renderer::new(&device, wgpu::TextureFormat::Rgba8Unorm);
    let (color, depth, readback) = targets(&device);
    let id = EntityId::new();
    let solid = Solid::box_named([100., 60., 18.], id, Default::default()).unwrap();
    let mesh = solid.mesh(MeshOptions::default()).unwrap();
    let geometry = Arc::new(
        Geometry::new(
            id,
            mesh.vertices.as_chunks::<3>().0.to_vec(),
            mesh.indices,
            mesh.face_indices,
            solid.topology_snapshot(id, 0).unwrap().elements,
        )
        .unwrap()
        .with_stock_surfaces(StockSurfaces::Whole(StockSurface {
            pattern: StockPattern::Osb,
            frame: StockFrame {
                origin_mm: [0.; 3],
                axes: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
                thickness_mm: 18.,
            },
        })),
    );
    let stamp = SceneStamp {
        document: EntityId::new(),
        revision: 0,
        generation: 0,
    };
    let instance_id = EntityId::new();
    let size = egui::vec2(IMAGE_SIZE.width as f32, IMAGE_SIZE.height as f32);
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
    let output_dir = std::env::var_os("MULTICAD_OSB_TEST_CAPTURE_DIR");
    let scenes = [
        ("neutral", [150, 170, 190, 255]),
        ("cool", [55, 170, 250, 255]),
    ]
    .map(|(name, color)| {
        let scene = Scene::new(
            stamp,
            vec![geometry.clone()],
            vec![Instance {
                id: instance_id,
                geometry: id,
                transform: Transform::default(),
                color,
            }],
        )
        .unwrap();
        (name, Arc::new(scene))
    });
    let mut sample = |face, pitch, [a, b]: [[f32; 3]; 2]| {
        let camera = Camera {
            target: [50., 30., 9.],
            yaw: Camera::PLAN_YAW,
            pitch,
            scale: 2.,
            perspective: false,
            roll: 0.,
        };
        let [ax, ay, _] = camera.project(a, rect);
        let [bx, by, _] = camera.project(b, rect);
        scenes.each_ref().map(|(name, scene)| {
            renderer.prepare(
                &device,
                &queue,
                scene,
                View {
                    camera,
                    size,
                    selection: None,
                    style: DisplayStyle::Filled,
                    section: None,
                    references: Arc::default(),
                    origin_axes: false,
                },
            );
            let pixels = capture(
                &device,
                &queue,
                &renderer,
                &color,
                &depth,
                &readback,
                DisplayStyle::Filled,
            );
            if let Some(dir) = &output_dir {
                save_capture(dir, &format!("osb-{face}-{name}.png"), &pixels);
            }
            let mut rgb_total = [0.; 3];
            let (mut count, mut luminance, mut squared_luminance) = (0., 0., 0.);
            for y in ay.min(by) as usize..ay.max(by) as usize {
                for x in ax.min(bx) as usize..ax.max(bx) as usize {
                    let start = (y * IMAGE_SIZE.width as usize + x) * 4;
                    let rgb = &pixels[start..start + 3];
                    assert_ne!(rgb, &[0; 3], "background in {face} sample at {x},{y}");
                    for (total, channel) in rgb_total.iter_mut().zip(rgb) {
                        *total += f64::from(*channel);
                    }
                    let value = 0.2126 * f64::from(rgb[0])
                        + 0.7152 * f64::from(rgb[1])
                        + 0.0722 * f64::from(rgb[2]);
                    luminance += value;
                    squared_luminance += value * value;
                    count += 1.;
                }
            }
            let mean = luminance / count;
            let variation = (squared_luminance / count - mean * mean).sqrt();
            (rgb_total.map(|total| total / count), mean, variation)
        })
    };

    // Sample the central areas of the +Z broad face and -Y cut edge head on.
    let broad = sample(
        "face",
        std::f32::consts::FRAC_PI_2,
        [[9., 8., 18.], [91., 52., 18.]],
    );
    let edge = sample("edge", 0., [[9., 0., 3.], [91., 0., 15.]]);
    println!("OSB RGB, luminance, variation: face={broad:?}, edge={edge:?}");
    for [(neutral, _, _), (cool, _, _)] in [&broad, &edge] {
        assert!(neutral[0] - cool[0] > 30., "red tint difference too small");
        assert!(cool[2] - neutral[2] > 10., "blue tint difference too small");
    }
    for ((_, face_light, face_variation), (_, edge_light, edge_variation)) in
        broad.into_iter().zip(edge)
    {
        assert!(edge_light > face_light + 4., "cut edge must be paler");
        assert!(edge_variation > 1., "cut edge lost its fine texture");
        assert!(
            face_variation > 2. * edge_variation,
            "face lost strand contrast"
        );
    }
}

#[test]
#[ignore = "Requires an available GPU; run explicitly on physical hardware"]
fn gpu_renders_a_panel_band_without_hiding_adjacent_osb_texture() {
    use crate::viewport::{StockSurface, StockSurfaces};
    use multicad_core::{
        materials::StockFrame,
        references::{Origin, TopologyKind},
    };
    use multicad_kernel::{CurvedEdge2d, CurvedProfile, PlaneFrame};

    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter =
        wait(instance.request_adapter(&Default::default())).expect("GPU adapter required");
    println!("Physical GPU check: {:?}", adapter.get_info());
    let (device, queue) = wait(adapter.request_device(&Default::default())).unwrap();
    let mut renderer = Renderer::new(&device, wgpu::TextureFormat::Rgba8Unorm);
    let (color, depth, readback) = targets(&device);

    let panel = EntityId::new();
    let corners = [[0., 0.], [100., 0.], [100., 60.], [0., 60.]];
    let profile = CurvedProfile {
        frame: PlaneFrame {
            origin: [0.; 3],
            u: [1., 0., 0.],
            v: [0., 1., 0.],
        },
        outer: (0..corners.len())
            .map(|index| CurvedEdge2d::Line {
                a: corners[index],
                b: corners[(index + 1) % corners.len()],
            })
            .collect(),
        holes: vec![],
    };
    let origins = multicad_model::PANEL_EDGE_ROLES.map(|role| Origin {
        source: panel,
        role: role.to_owned(),
    });
    let solid = Solid::extrude_panel_profile_vector_named(
        &profile,
        [0., 0., 18.],
        panel,
        &origins,
        Default::default(),
    )
    .unwrap();
    let topology = solid.topology_snapshot(panel, 0).unwrap().elements;
    let mesh = solid.mesh(MeshOptions::default()).unwrap();
    let band = topology
        .iter()
        .filter(|face| face.key.kind == TopologyKind::Face)
        .find(|face| {
            face.origins
                .iter()
                .any(|origin| origin.source == panel && origin.role == "panel.u_start")
        })
        .expect("native panel start face")
        .key
        .ordinal;
    let surface = StockSurface {
        pattern: StockPattern::Osb,
        frame: StockFrame {
            origin_mm: [0.; 3],
            axes: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
            thickness_mm: 18.,
        },
    };
    let stamp = SceneStamp {
        document: EntityId::new(),
        revision: 0,
        generation: 0,
    };
    let part = EntityId::new();
    let scene = |banded| {
        let (colors, stock) = if banded {
            (
                BTreeMap::from([(band, [111, 109, 110, 255])]),
                StockSurfaces::Faces(
                    topology
                        .iter()
                        .filter(|face| {
                            face.key.kind == TopologyKind::Face && face.key.ordinal != band
                        })
                        .map(|face| (face.key.ordinal, surface))
                        .collect(),
                ),
            )
        } else {
            (BTreeMap::new(), StockSurfaces::Whole(surface))
        };
        let geometry = Geometry::new(
            panel,
            mesh.vertices.as_chunks::<3>().0.to_vec(),
            mesh.indices.clone(),
            mesh.face_indices.clone(),
            topology.clone(),
        )
        .unwrap()
        .with_face_colors(colors)
        .unwrap()
        .with_stock_surfaces(stock);
        Arc::new(
            Scene::new(
                stamp,
                vec![Arc::new(geometry)],
                vec![Instance {
                    id: part,
                    geometry: panel,
                    transform: Transform::default(),
                    color: [150, 170, 190, 255],
                }],
            )
            .unwrap(),
        )
    };

    let view = View {
        camera: Camera {
            yaw: -3. * std::f32::consts::FRAC_PI_4,
            pitch: 0.6,
            target: [50., 30., 9.],
            scale: 2.,
            perspective: false,
            roll: 0.,
        },
        size: egui::vec2(IMAGE_SIZE.width as f32, IMAGE_SIZE.height as f32),
        selection: None,
        style: DisplayStyle::Filled,
        section: None,
        references: Arc::default(),
        origin_axes: false,
    };
    let mut render = |scene: &Arc<Scene>, selection| {
        renderer.prepare(
            &device,
            &queue,
            scene,
            View {
                selection,
                ..view.clone()
            },
        );
        capture(
            &device, &queue, &renderer, &color, &depth, &readback, view.style,
        )
    };
    let untreated = render(&scene(false), None);
    let banded_scene = scene(true);
    let finished = render(&banded_scene, None);
    let selected = render(
        &banded_scene,
        Some(Selection::Face {
            instance: part,
            ordinal: band,
        }),
    );
    if let Some(dir) = std::env::var_os("MULTICAD_PANEL_BAND_TEST_CAPTURE_DIR") {
        save_capture(&dir, "osb-panel-edge-band.png", &finished);
    }

    let sample = |pixels: &[u8], points: &[[f32; 3]]| -> Vec<[u8; 3]> {
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, view.size);
        points
            .iter()
            .map(|&point| {
                let [x, y, _] = view.camera.project(point, rect);
                let offset = (y as usize * IMAGE_SIZE.width as usize + x as usize) * 4;
                let rgb = pixels[offset..offset + 3].try_into().unwrap();
                assert_ne!(rgb, [0; 3], "background at panel point {point:?}");
                rgb
            })
            .collect()
    };
    let luminance_range = |colors: &[[u8; 3]]| {
        let (low, high) =
            colors
                .iter()
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), color| {
                    let [r, g, b] = color.map(f64::from);
                    let luminance = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                    (low.min(luminance), high.max(luminance))
                });
        high - low
    };

    // Sample all three visible faces away from the silhouettes and the joints.
    let band_points: Vec<_> = (6..55)
        .step_by(2)
        .flat_map(|y| (4..15).map(move |z| [0., y as f32, z as f32]))
        .collect();
    let cut_points: Vec<_> = (8..92)
        .step_by(2)
        .flat_map(|x| (4..15).map(move |z| [x as f32, 0., z as f32]))
        .collect();
    let broad_points: Vec<_> = (8..92)
        .step_by(2)
        .flat_map(|x| (8..52).step_by(2).map(move |y| [x as f32, y as f32, 18.]))
        .collect();
    let banded = sample(&finished, &band_points);
    let raw_edge = sample(&untreated, &band_points);
    assert!(
        banded
            .iter()
            .zip(&raw_edge)
            .all(|(banded, raw)| i16::from(raw[0]) - i16::from(banded[0]) > 25)
    );
    assert!(
        luminance_range(&banded) < 2.,
        "a finish must not show OSB strands"
    );
    assert!(
        luminance_range(&raw_edge) > 3.,
        "the unbanded control has visible cut strands"
    );

    for (name, points, minimum_range) in [
        ("cut edge", cut_points, 3.),
        ("broad face", broad_points, 20.),
    ] {
        let before = sample(&untreated, &points);
        let after = sample(&finished, &points);
        assert!(
            luminance_range(&after) > minimum_range,
            "{name} lost its OSB texture"
        );
        assert!(after == before, "applying the band changed the {name}");
        assert!(
            sample(&selected, &points) == after,
            "band selection changed the {name}"
        );
    }
    let highlighted = sample(&selected, &band_points);
    assert!(
        highlighted
            .iter()
            .all(|&[r, g, b]| i16::from(r) - i16::from(g) > 25 && i16::from(g) - i16::from(b) > 35)
    );
}

#[test]
#[ignore = "Requires an available GPU; run explicitly on physical hardware"]
fn visible_edges_omit_a_flat_face_subdivision_and_keep_its_boundary() {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter =
        wait(instance.request_adapter(&Default::default())).expect("GPU adapter required");
    let (device, queue) = wait(adapter.request_device(&Default::default())).unwrap();
    let mut renderer = Renderer::new(&device, wgpu::TextureFormat::Rgba8Unorm);
    let id = EntityId::new();
    let corners = [
        [-45., -45., 0.],
        [45., -45., 0.],
        [45., 45., 0.],
        [-45., 45., 0.],
    ];
    let geometry = Geometry::new(
        id,
        corners.to_vec(),
        vec![0, 1, 2, 0, 2, 3],
        vec![0, 1],
        Default::default(),
    )
    .unwrap()
    .with_topology_display(
        vec![
            crate::viewport::DisplayEdge {
                index: 0,
                points_mm: vec![corners[0], corners[1]],
            },
            crate::viewport::DisplayEdge {
                index: 1,
                points_mm: vec![corners[0], corners[2]],
            },
        ],
        vec![],
        0.1,
    )
    .unwrap()
    .with_coplanar_edges(Arc::new(BTreeSet::from([1])))
    .unwrap();
    let stamp = SceneStamp {
        document: EntityId::new(),
        revision: 0,
        generation: 0,
    };
    let scene = Arc::new(
        Scene::new(
            stamp,
            vec![Arc::new(geometry)],
            vec![Instance {
                id,
                geometry: id,
                transform: Transform::default(),
                color: [240, 150, 40, 255],
            }],
        )
        .unwrap(),
    );
    let (color, depth, readback) = targets(&device);
    let camera = Camera {
        target: [0.; 3],
        yaw: 0.,
        pitch: std::f32::consts::FRAC_PI_2,
        scale: 2.,
        perspective: false,
        ..Default::default()
    };
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(256., 256.));
    assert_eq!(
        scene
            .pick_screen(camera, rect, rect.center(), PickFilter::Auto, false)
            .unwrap()
            .key
            .kind,
        TopologyKind::Face
    );
    let explicit = scene
        .pick_screen(camera, rect, rect.center(), PickFilter::Edges, false)
        .unwrap();
    assert_eq!(
        (explicit.key.kind, explicit.key.ordinal),
        (TopologyKind::Edge, 1)
    );
    let mut render = |style| {
        renderer.prepare(
            &device,
            &queue,
            &scene,
            View {
                camera,
                size: egui::vec2(256., 256.),
                selection: None,
                style,
                section: None,
                references: Arc::default(),
                origin_axes: false,
            },
        );
        capture(&device, &queue, &renderer, &color, &depth, &readback, style)
    };
    let filled = render(DisplayStyle::Filled);
    let visible = render(DisplayStyle::VisibleEdges);
    let all = render(DisplayStyle::AllEdges);
    assert_ne!(
        visible, filled,
        "Visible Edges must still draw the outside boundary"
    );
    let middle = |image: &[u8]| {
        (112..144)
            .flat_map(|row| {
                image[(row * 256 + 112) * 4..(row * 256 + 144) * 4]
                    .iter()
                    .copied()
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        middle(&visible),
        middle(&filled),
        "The coplanar line crosses the center only in All Edges"
    );
    assert_ne!(
        middle(&all),
        middle(&filled),
        "All Edges retains the source subdivision"
    );
}

#[test]
#[ignore = "Requires an available GPU; run explicitly on physical hardware"]
fn distant_visible_edges_hide_the_rear_plate_in_both_projections() {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter =
        wait(instance.request_adapter(&Default::default())).expect("GPU adapter required");
    let (device, queue) = wait(adapter.request_device(&Default::default())).unwrap();
    let mut renderer = Renderer::new(&device, wgpu::TextureFormat::Rgba8Unorm);
    let front = EntityId::new();
    let rear = EntityId::new();
    let plates = [(front, [180., 140., 4.]), (rear, [100., 60., 4.])];
    let geometry: Vec<_> = plates
        .into_iter()
        .map(|(id, dimensions)| {
            let solid = Solid::box_named(dimensions, id, Default::default()).unwrap();
            let mesh = solid.mesh(MeshOptions::default()).unwrap();
            Arc::new(
                Geometry::new(
                    id,
                    mesh.vertices.as_chunks::<3>().0.to_vec(),
                    mesh.indices,
                    mesh.face_indices,
                    solid.topology_snapshot(id, 0).unwrap().elements,
                )
                .unwrap()
                .with_topology_display(
                    solid
                        .display_edges(0.1)
                        .unwrap()
                        .into_iter()
                        .map(|edge| crate::viewport::DisplayEdge {
                            index: edge.index,
                            points_mm: edge.points_mm,
                        })
                        .collect(),
                    vec![],
                    0.1,
                )
                .unwrap(),
            )
        })
        .collect();
    let plate = |geometry, translation_mm| Instance {
        id: EntityId::new(),
        geometry,
        transform: Transform::from_placement(Placement {
            translation_mm,
            ..Default::default()
        })
        .unwrap(),
        color: [240, 40, 40, 255],
    };
    // A remote instance puts the eye inside the scene bounds. The two
    // nearby plates still need distinct depths when viewed from afar.
    let remote = plate(front, [1_000_000., 0., 1_000_000.]);
    let front = plate(front, [0., 0., 4.1]);
    let mut rear = plate(rear, [40., 40., 0.]);
    rear.color = [40, 40, 240, 255];
    let stamp = SceneStamp {
        document: EntityId::new(),
        revision: 0,
        generation: 0,
    };
    let combined = Arc::new(
        Scene::new(
            stamp,
            geometry.clone(),
            vec![front.clone(), rear, remote.clone()],
        )
        .unwrap(),
    );
    let front_only = Arc::new(Scene::new(stamp, geometry, vec![front, remote]).unwrap());
    let (color, depth, readback) = targets(&device);
    for perspective in [false, true] {
        for scale in [0.1, 0.2, 0.8] {
            let camera = Camera {
                roll: 0.0,
                target: [90., 70., 8.1],
                yaw: 0.,
                pitch: std::f32::consts::FRAC_PI_2,
                scale,
                perspective,
            };
            let mut render = |scene: &Arc<Scene>, style| {
                renderer.prepare(
                    &device,
                    &queue,
                    scene,
                    View {
                        camera,
                        size: egui::vec2(256., 256.),
                        selection: None,
                        style,
                        section: None,
                        references: Arc::default(),
                        origin_axes: false,
                    },
                );
                capture(&device, &queue, &renderer, &color, &depth, &readback, style)
            };
            let visible = render(&combined, DisplayStyle::VisibleEdges);
            let control = render(&front_only, DisplayStyle::VisibleEdges);
            let filled = render(&combined, DisplayStyle::Filled);
            let all = render(&combined, DisplayStyle::AllEdges);
            let difference = |a: &[u8], b: &[u8]| {
                a.as_chunks::<4>()
                    .0
                    .iter()
                    .zip(b.as_chunks::<4>().0)
                    .filter(|(a, b)| a != b)
                    .count()
            };
            assert_eq!(
                difference(&visible, &control),
                0,
                "rear edges appeared in VisibleEdges, {camera:?}"
            );
            assert!(
                difference(&filled, &visible) > 20,
                "front edges disappeared, {camera:?}"
            );
            assert!(
                difference(&all, &visible) > 20,
                "rear plate must be detectable in AllEdges, {camera:?}"
            );
        }
    }
}

#[test]
#[ignore = "Requires an available GPU; run explicitly on physical hardware"]
fn world_origin_axes_respect_solid_depth_in_both_projections() {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter =
        wait(instance.request_adapter(&Default::default())).expect("GPU adapter required");
    let (device, queue) = wait(adapter.request_device(&Default::default())).unwrap();
    let mut renderer = Renderer::new(&device, wgpu::TextureFormat::Rgba8Unorm);
    let (color, depth, readback) = targets(&device);
    let id = EntityId::new();
    let solid = Solid::box_named([30., 24., 4.], id, Default::default()).unwrap();
    let mesh = solid.mesh(MeshOptions::default()).unwrap();
    let geometry = Arc::new(
        Geometry::new(
            id,
            mesh.vertices.as_chunks::<3>().0.to_vec(),
            mesh.indices,
            mesh.face_indices,
            solid.topology_snapshot(id, 0).unwrap().elements,
        )
        .unwrap(),
    );
    let style = DisplayStyle::Filled;
    let stamp = SceneStamp {
        document: EntityId::new(),
        revision: 0,
        generation: 0,
    };
    let camera = Camera {
        roll: 0.0,
        target: [35., 0., 10.],
        // The pixel ranges below expect the positive X axis to run right.
        yaw: Camera::PLAN_YAW,
        pitch: std::f32::consts::FRAC_PI_2,
        scale: 2.,
        perspective: false,
    };
    let axis_color = ORIGIN_AXES[0].1;
    let contains_x_axis = |pixels: &[u8], first_x: usize, last_x: usize| {
        (125..131).any(|y| {
            (first_x..last_x)
                .any(|x| pixels[(y * 256 + x) * 4..(y * 256 + x) * 4 + 3] == axis_color)
        })
    };
    for perspective in [false, true] {
        let camera = Camera {
            perspective,
            ..camera
        };
        for (plate_z, origin_axes) in [(-12., true), (8., true), (-12., false)] {
            let scene = Arc::new(
                Scene::new(
                    stamp,
                    vec![geometry.clone()],
                    vec![Instance {
                        id: EntityId::new(),
                        geometry: id,
                        transform: Transform::from_placement(Placement {
                            translation_mm: [25., -12., plate_z],
                            ..Default::default()
                        })
                        .unwrap(),
                        color: [200, 200, 200, 255],
                    }],
                )
                .unwrap(),
            );
            renderer.prepare(
                &device,
                &queue,
                &scene,
                View {
                    camera,
                    size: egui::vec2(256., 256.),
                    selection: None,
                    style,
                    section: None,
                    references: Arc::default(),
                    origin_axes,
                },
            );
            let pixels = capture(&device, &queue, &renderer, &color, &depth, &readback, style);
            let adjacent_to_axis = (122 * 256 + 128) * 4;
            assert!(
                pixels[adjacent_to_axis] > 70,
                "Plate must cover the axis region"
            );
            assert_eq!(
                contains_x_axis(&pixels, 124, 132),
                plate_z < 0. && origin_axes,
                "Axis at the plate must follow depth and visibility; perspective={perspective}, plate_z={plate_z}"
            );
            assert_eq!(
                contains_x_axis(&pixels, 84, 94),
                origin_axes,
                "Uncovered axis remains visible beyond the scene bounds; perspective={perspective}, plate_z={plate_z}"
            );
            assert!(
                !contains_x_axis(&pixels, 20, 40),
                "Axis must start at world origin"
            );
        }
    }
}

#[test]
#[ignore = "Requires an available GPU; run explicitly on physical hardware"]
fn gpu_uploads_only_drawn_geometry_and_reuses_buffers_through_visibility_and_resize() {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter =
        wait(instance.request_adapter(&Default::default())).expect("GPU adapter required");
    println!("Physical GPU check: {:?}", adapter.get_info());
    let (device, queue) = wait(adapter.request_device(&Default::default())).unwrap();
    let mut renderer = Renderer::new(&device, wgpu::TextureFormat::Rgba8Unorm);
    let [shared, hidden, history] = std::array::from_fn(|_| EntityId::new());
    let triangle = |id, size: f64| {
        Arc::new(
            Geometry::new(
                id,
                vec![[-size, -size, 0.], [size, -size, 0.], [0., size, 0.]],
                vec![0, 1, 2],
                vec![0],
                vec![].into(),
            )
            .unwrap(),
        )
    };
    let [shared_geometry, hidden_geometry, history_geometry] =
        [shared, hidden, history].map(|id| triangle(id, 16.0));
    let placed = |geometry, translation_mm, color| Instance {
        id: EntityId::new(),
        geometry,
        transform: Transform::from_placement(Placement {
            translation_mm,
            ..Default::default()
        })
        .unwrap(),
        color,
    };
    let instances = vec![
        placed(shared, [-45., 0., 0.], [240, 30, 30, 255]),
        placed(shared, [0., 0., 0.], [240, 30, 30, 255]),
        placed(hidden, [45., 0., 0.], [30, 240, 30, 255]),
    ];
    let visible = BTreeSet::from([instances[0].id, instances[1].id]);
    let stamp = SceneStamp {
        document: EntityId::new(),
        revision: 0,
        generation: 0,
    };
    let scene = |second: Arc<Geometry>| {
        Arc::new(
            Scene::new(
                stamp,
                vec![shared_geometry.clone(), second, history_geometry.clone()],
                instances.clone(),
            )
            .unwrap(),
        )
    };
    let full = scene(hidden_geometry.clone());
    let subset = full.visible_subset(&visible).unwrap();
    assert_eq!(subset.geometries().len(), 3);
    let view = View {
        camera: Camera {
            roll: 0.0,
            target: [0.; 3],
            yaw: 0.,
            pitch: std::f32::consts::FRAC_PI_2,
            scale: 2.,
            perspective: false,
        },
        size: egui::vec2(256., 256.),
        selection: None,
        style: DisplayStyle::Filled,
        section: None,
        references: Arc::default(),
        origin_axes: false,
    };
    let (color, depth, readback) = targets(&device);
    let prepare =
        |renderer: &mut Renderer, scene, view| renderer.prepare(&device, &queue, scene, view);
    let pixels = |renderer: &Renderer| {
        capture(
            &device,
            &queue,
            renderer,
            &color,
            &depth,
            &readback,
            DisplayStyle::Filled,
        )
    };

    prepare(&mut renderer, &subset, view.clone());
    assert_eq!(
        renderer.meshes.keys().copied().collect::<Vec<_>>(),
        [shared]
    );
    assert_eq!(renderer.draws(0).len(), 1);
    assert_eq!(renderer.draws(0)[0].count, 2);
    let shared_buffer = renderer.meshes[&shared].vertices.clone();
    let hidden_pixels = pixels(&renderer);
    assert!(
        hidden_pixels
            .as_chunks::<4>()
            .0
            .iter()
            .any(|pixel| pixel[0] > 70)
    );

    prepare(&mut renderer, &full, view.clone());
    assert_eq!(renderer.meshes.len(), 2);
    assert!(!renderer.meshes.contains_key(&history));
    let hidden_buffer = renderer.meshes[&hidden].vertices.clone();
    let shown_pixels = pixels(&renderer);
    assert!(
        shown_pixels
            .as_chunks::<4>()
            .0
            .iter()
            .any(|pixel| pixel[1] > 70)
    );
    assert_ne!(shown_pixels, hidden_pixels);
    prepare(&mut renderer, &subset, view.clone());
    assert_eq!(renderer.meshes[&hidden].vertices, hidden_buffer);
    assert_eq!(pixels(&renderer), hidden_pixels);
    prepare(&mut renderer, &full, view.clone());
    assert_eq!(renderer.meshes[&hidden].vertices, hidden_buffer);
    assert_eq!(pixels(&renderer), shown_pixels);

    let selected = View {
        selection: Some(Selection::Part(instances[0].id)),
        ..view.clone()
    };
    prepare(&mut renderer, &full, selected.clone());
    let selected_pixels = pixels(&renderer);
    assert_ne!(selected_pixels, shown_pixels);
    let placements: Vec<_> = renderer
        .draws(0)
        .iter()
        .map(|draw| draw.instances.clone())
        .collect();
    prepare(
        &mut renderer,
        &full,
        View {
            size: egui::vec2(192., 224.),
            ..selected
        },
    );
    assert_ne!(pixels(&renderer), selected_pixels);
    assert_eq!(renderer.meshes[&shared].vertices, shared_buffer);
    assert_eq!(renderer.meshes[&hidden].vertices, hidden_buffer);
    assert!(
        renderer
            .draws(0)
            .iter()
            .zip(placements)
            .all(|(draw, previous)| draw.instances == previous)
    );

    let changed_geometry = triangle(hidden, 12.0);
    let changed = scene(changed_geometry.clone());
    let changed_subset = changed.visible_subset(&visible).unwrap();
    prepare(&mut renderer, &changed_subset, view.clone());
    assert!(!renderer.meshes.contains_key(&hidden));
    prepare(&mut renderer, &changed, view);
    assert!(Arc::ptr_eq(
        &renderer.meshes[&hidden].source,
        &changed_geometry
    ));
    assert_ne!(renderer.meshes[&hidden].vertices, hidden_buffer);
    assert_eq!(renderer.meshes[&shared].vertices, shared_buffer);
    assert!(!renderer.meshes.contains_key(&history));
}

#[test]
#[ignore = "Requires an available GPU; run explicitly on physical hardware"]
fn gpu_selective_plan_retains_both_material_hatches_with_a_selected_wall() {
    let (session, source, [walls, _, ceiling, _]) = crate::viewport::scene::cut::tests::room();
    let section = source
        .sectioned(
            session.document(),
            SectionPlane::new([0., 0., -1.], -1200.).unwrap(),
            Some(&[walls, ceiling].into()),
        )
        .unwrap();
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = wait(instance.request_adapter(&Default::default())).unwrap();
    let (device, queue) = wait(adapter.request_device(&Default::default())).unwrap();
    let mut renderer = Renderer::new(&device, wgpu::TextureFormat::Rgba8Unorm);
    let (color, depth, readback) = targets(&device);
    for (name, target, scale) in [
        ("plan.png", [2000., 1500., 1200.], 0.054),
        ("detail.png", [2000., 0., 1200.], 0.8),
    ] {
        let camera = Camera {
            roll: 0.,
            target,
            yaw: Camera::PLAN_YAW,
            pitch: std::f32::consts::FRAC_PI_2,
            scale,
            perspective: false,
        };
        renderer.prepare(
            &device,
            &queue,
            &section,
            View {
                camera,
                size: egui::vec2(256., 256.),
                selection: Some(Selection::Part(walls)),
                style: DisplayStyle::Filled,
                section: None,
                references: Arc::default(),
                origin_axes: false,
            },
        );
        let pixels = capture(
            &device,
            &queue,
            &renderer,
            &color,
            &depth,
            &readback,
            DisplayStyle::Filled,
        );
        if let Some(dir) = std::env::var_os("MULTICAD_SECTION_CAPTURE") {
            save_capture(&dir, name, &pixels);
        }
        if name == "plan.png" {
            let oak = pixels
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|[r, g, b, _]| *r > 150 && *g > 110 && *b < 90)
                .count();
            assert!(oak > 500, "Missing bookcase ({oak} pixels)");
        }
        for (ink, other) in [(0, 2), (2, 0)] {
            let count = pixels
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|p| p[ink] > p[other].saturating_mul(2) && p[ink] > 70)
                .count();
            assert!(count > 5, "Missing channel {ink} on {name}: {count}");
        }
    }
}

#[test]
#[ignore = "Requires an available GPU; run explicitly on physical hardware"]
fn reference_image_depth_tests_partially_occluded_sheet_in_both_projections() {
    use multicad_core::{
        model::imports::raster, project_file::ContentHash, references::ReferenceFrame,
    };
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter =
        wait(instance.request_adapter(&Default::default())).expect("GPU adapter required");
    let (device, queue) = wait(adapter.request_device(&Default::default())).unwrap();
    let mut renderer = Renderer::new(&device, wgpu::TextureFormat::Rgba8Unorm);
    let (color, depth, readback) = targets(&device);
    let id = EntityId::new();
    let solid = Solid::box_named([24., 24., 4.], id, Default::default()).unwrap();
    let mesh = solid.mesh(MeshOptions::default()).unwrap();
    let geometry = Arc::new(
        Geometry::new(
            id,
            mesh.vertices.as_chunks::<3>().0.to_vec(),
            mesh.indices,
            mesh.face_indices,
            solid.topology_snapshot(id, 0).unwrap().elements,
        )
        .unwrap(),
    );
    let scene = Arc::new(
        Scene::new(
            SceneStamp {
                document: EntityId::new(),
                revision: 0,
                generation: 0,
            },
            vec![geometry],
            [-1., 1.]
                .map(|s| Instance {
                    id: EntityId::new(),
                    geometry: id,
                    transform: Transform::from_placement(Placement {
                        translation_mm: [s * 24. - 12., -12., s * 10.],
                        ..Default::default()
                    })
                    .unwrap(),
                    color: [200, 200, 200, 255],
                })
                .into(),
        )
        .unwrap(),
    );
    let style = DisplayStyle::Filled;
    for perspective in [false, true] {
        let camera = Camera {
            roll: 0.,
            target: [0.; 3],
            yaw: Camera::PLAN_YAW,
            pitch: std::f32::consts::FRAC_PI_2,
            scale: 2.,
            perspective,
        };
        for (mode, expected) in [
            (Depth::Behind, [false, true, false]),
            (Depth::Model, [true, true, false]),
            (Depth::Front, [true, true, true]),
        ] {
            let rgba = [255, 0, 255, 255];
            let image = ReferencePlane {
                placement: raster::Placement {
                    frame: ReferenceFrame {
                        origin_mm: [0.; 3],
                        u: [1., 0., 0.],
                        v: [0., 1., 0.],
                    },
                    width_mm: 100.,
                    depth: mode,
                    opacity: 1.,
                },
                hash: ContentHash::of(&rgba),
                size: [1, 1],
                rgba: Arc::from(rgba),
            };
            renderer.prepare(
                &device,
                &queue,
                &scene,
                View {
                    camera,
                    size: egui::vec2(256., 256.),
                    selection: None,
                    style,
                    section: None,
                    origin_axes: false,
                    references: Arc::from([image]),
                },
            );
            let pixels = capture(&device, &queue, &renderer, &color, &depth, &readback, style);
            assert_eq!(
                [80, 128, 176].map(|x| {
                    let i = (128 * 256 + x) * 4;
                    pixels[i..i + 3] == [255, 0, 255]
                }),
                expected,
                "{mode:?} perspective={perspective}"
            );
        }
    }
}
