//! Cached instanced solid rendering in eframe's depth-enabled WGPU pass.
mod elevation;
mod reference_image;
use super::{Geometry, Scene, SectionPlane};
use crate::{
    camera::{Camera, PERSPECTIVE_NEAR_MM, VIEW_DEPTH_MARGIN_MM},
    navigation::DisplayStyle,
};
use eframe::{
    egui,
    egui_wgpu::{self, CallbackResources, CallbackTrait},
    wgpu::{self, util::DeviceExt},
};
pub(crate) use elevation::elevation_backdrop;
use multicad_core::model::imports::raster::Depth;
use multicad_core::{
    document::EntityId, materials::StockPattern, references::TopologyKind, response_trace as trace,
};
pub(crate) use reference_image::ReferencePlane;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReferenceSelection {
    pub instance: EntityId,
    pub key: multicad_core::references::TopologyKey,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Selection {
    References([Option<ReferenceSelection>; 2]),
    Part(EntityId),
    Parts(Arc<BTreeSet<EntityId>>),
    Face {
        instance: EntityId,
        ordinal: u32,
    },
    /// Several faces (CAD-152 Command/Control-click set), any instances.
    Faces(Arc<Vec<(EntityId, u32)>>),
    PartsAndFaces {
        parts: Arc<BTreeSet<EntityId>>,
        faces: Arc<Vec<(EntityId, u32)>>,
    },
    Edge {
        instance: EntityId,
        ordinal: u32,
    },
    Vertex {
        instance: EntityId,
        ordinal: u32,
    },
}
impl Selection {
    fn highlights(&self, kind: TopologyKind) -> bool {
        match self {
            Self::Face { .. } | Self::Faces(_) => kind == TopologyKind::Face,
            Self::Edge { .. } => kind == TopologyKind::Edge,
            Self::References(references) => references.iter().flatten().any(|r| r.key.kind == kind),
            _ => false,
        }
    }
}
fn reference_code(reference: Option<ReferenceSelection>, instance: EntityId) -> u32 {
    reference
        .filter(|r| r.instance == instance)
        .map_or(u32::MAX, |r| {
            use multicad_core::references::TopologyKind;
            match r.key.kind {
                TopologyKind::Face => r.key.ordinal,
                TopologyKind::Edge => 0x1000_0000 + r.key.ordinal,
                TopologyKind::Vertex => 0x2000_0000 + r.key.ordinal,
            }
        })
}
struct Mesh {
    source: Arc<Geometry>,
    vertices: wgpu::Buffer,
    count: u32,
    edges: Option<wgpu::Buffer>,
    edge_count: u32,
    feature_edge_count: u32,
}
const DISPLAY_VERTEX_BYTES: usize = 32;
const STOCK_VERTEX_BYTES: usize = 48;
const SOLID_SHADER: &str = concat!(include_str!("solid.wgsl"), include_str!("stock.wgsl"));
const CAMERA_BYTES: usize = 112;
const PANE_COUNT: usize = 4;
struct Draw {
    mesh: Arc<Mesh>,
    instances: wgpu::Buffer,
    count: u32,
}
// Span samples belong to the occurrence, not the shared display mesh.
// 16,384 leaves × (123 samples + 5 stops) fit within a 1024 × 2048 texture.
fn contour_group(
    device: &wgpu::Device,
    queue: Option<&wgpu::Queue>,
    layout: &wgpu::BindGroupLayout,
    mut pixels: Vec<u8>,
) -> wgpu::BindGroup {
    let count = pixels.len() as u32 / 16;
    let width = count.clamp(1, 1024);
    let height = count.div_ceil(width).max(1);
    let descriptor = wgpu::TextureDescriptor {
        label: Some("Displacement samples"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba32Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    };
    let texture = if let Some(queue) = queue {
        pixels.resize((width * height * 16) as usize, 0);
        device.create_texture_with_data(
            queue,
            &descriptor,
            wgpu::util::TextureDataOrder::LayerMajor,
            &pixels,
        )
    } else {
        device.create_texture(&descriptor)
    };
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("CAD displacement contours"),
        layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::TextureView(&texture.create_view(&Default::default())),
        }],
    })
}

struct PreparedScene {
    contours: Option<wgpu::BindGroup>,
    scene: Arc<Scene>,
    selection: Option<Selection>,
    draws: Vec<Draw>,
}
struct Pane {
    references: Vec<reference_image::Quad>,
    uniform: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    origin_axes: bool,
    pass: Option<u64>,
    scene: Option<Arc<PreparedScene>>,
}
pub(crate) const ORIGIN_AXES: [([f64; 3], [u8; 3]); 3] = [
    ([100., 0., 0.], [233, 91, 102]),
    ([0., 100., 0.], [92, 199, 132]),
    ([0., 0., 100.], [96, 157, 245]),
];

struct Renderer {
    images: reference_image::Images,
    contour_layout: wgpu::BindGroupLayout,
    no_contours: wgpu::BindGroup,
    format: wgpu::TextureFormat,
    pipelines: [wgpu::RenderPipeline; 3],
    stock_pipeline: wgpu::RenderPipeline,
    highlight_faces: [wgpu::RenderPipeline; 2],
    highlight_edges: wgpu::RenderPipeline,
    depth_reset: wgpu::RenderPipeline,
    axes_pipeline: wgpu::RenderPipeline,
    axes_vertices: wgpu::Buffer,
    panes: [Pane; PANE_COUNT],
    meshes: BTreeMap<EntityId, Arc<Mesh>>,
}
fn floats(bytes: &mut Vec<u8>, values: impl IntoIterator<Item = f32>) {
    for value in values {
        bytes.extend_from_slice(&value.to_ne_bytes());
    }
}
fn words(bytes: &mut Vec<u8>, values: impl IntoIterator<Item = u32>) {
    for value in values {
        bytes.extend_from_slice(&value.to_ne_bytes());
    }
}

fn stock_vertices(surface: Option<super::StockSurface>, points: [[f64; 3]; 3]) -> [[f32; 4]; 3] {
    let Some(surface) = surface else {
        return [[0.; 4]; 3];
    };
    let code = match surface.pattern {
        StockPattern::MaterialColor => 0,
        StockPattern::SolidWood => 1,
        StockPattern::Osb => 2,
        StockPattern::Esb => 3,
        StockPattern::Mdf => 4,
        StockPattern::Plywood => 5,
        StockPattern::MetalMesh => 6,
        StockPattern::DiamondPlate => 7,
    };
    let local = points.map(|point| surface.frame.local_mm(point));
    let skin = [0., surface.frame.thickness_mm]
        .iter()
        .any(|height| local.iter().all(|point| (point[2] - height).abs() <= 1e-4));
    let encoded = (code | if skin { 8 } else { 0 }) as f32;
    local.map(|[x, y, z]| [x as f32, y as f32, z as f32, encoded])
}
impl Renderer {
    fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ToskCAD solids"),
            source: wgpu::ShaderSource::Wgsl(SOLID_SHADER.into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("CAD camera layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        // All callbacks prepare before any paint. A dedicated binding keeps
        // later camera uploads from changing panes already prepared.
        let panes = std::array::from_fn(|_| {
            let uniform = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("CAD pane camera"),
                size: CAMERA_BYTES as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("CAD pane camera"),
                layout: &layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform.as_entire_binding(),
                }],
            });
            Pane {
                references: vec![],
                uniform,
                bind_group,
                origin_axes: false,
                pass: None,
                scene: None,
            }
        });
        let contour_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("CAD contour layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
        let no_contours = contour_group(device, None, &contour_layout, Vec::new());
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("CAD solids layout"),
            bind_group_layouts: &[Some(&layout), Some(&contour_layout)],
            immediate_size: 0,
        });
        let pipeline = |topology, entry, compare, write, bias, stock| {
            let mesh_layout = if stock {
                wgpu::VertexBufferLayout {
                    array_stride: STOCK_VERTEX_BYTES as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0=>Float32x3,1=>Uint32,7=>Float32x4,8=>Float32x4],
                }
            } else {
                wgpu::VertexBufferLayout {
                    array_stride: DISPLAY_VERTEX_BYTES as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0=>Float32x3,1=>Uint32,7=>Float32x4],
                }
            };
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label:Some("CAD instanced geometry"),layout:Some(&pipeline_layout),
            vertex:wgpu::VertexState {module:&shader,entry_point:Some(if stock { "stock_vertex" } else { "vertex" }),compilation_options:Default::default(),buffers:&[
                Some(mesh_layout),
                Some(wgpu::VertexBufferLayout {array_stride:80,step_mode:wgpu::VertexStepMode::Instance,attributes:&wgpu::vertex_attr_array![2=>Float32x4,3=>Float32x4,4=>Float32x4,5=>Float32x4,6=>Uint32x4]})]},
            primitive:wgpu::PrimitiveState {topology,..Default::default()},depth_stencil:Some(wgpu::DepthStencilState {format:wgpu::TextureFormat::Depth32Float,depth_write_enabled:Some(write),depth_compare:Some(compare),stencil:Default::default(),bias}),
            multisample:Default::default(),fragment:Some(wgpu::FragmentState {module:&shader,entry_point:Some(entry),compilation_options:Default::default(),targets:&[Some(wgpu::ColorTargetState {format,blend:None,write_mask:wgpu::ColorWrites::ALL})]}),multiview_mask:None,cache:None,
        })
        };
        let pipelines = [
            pipeline(
                wgpu::PrimitiveTopology::TriangleList,
                "fragment",
                wgpu::CompareFunction::GreaterEqual,
                true,
                Default::default(),
                false,
            ),
            pipeline(
                wgpu::PrimitiveTopology::LineList,
                "line_fragment",
                wgpu::CompareFunction::GreaterEqual,
                false,
                Default::default(),
                false,
            ),
            pipeline(
                wgpu::PrimitiveTopology::LineList,
                "line_fragment",
                wgpu::CompareFunction::Always,
                false,
                Default::default(),
                false,
            ),
        ];
        let stock_pipeline = pipeline(
            wgpu::PrimitiveTopology::TriangleList,
            "fragment",
            wgpu::CompareFunction::GreaterEqual,
            true,
            Default::default(),
            true,
        );
        let highlight_faces = [false, true].map(|stock| {
            pipeline(
                wgpu::PrimitiveTopology::TriangleList,
                "highlight_fragment",
                wgpu::CompareFunction::GreaterEqual,
                true,
                Default::default(),
                stock,
            )
        });
        let highlight_edges = pipeline(
            wgpu::PrimitiveTopology::LineList,
            "highlight_fragment",
            wgpu::CompareFunction::GreaterEqual,
            false,
            Default::default(),
            false,
        );
        let depth_reset = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("CAD pane depth reset"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("depth_reset_vertex"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("depth_reset_fragment"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::empty(),
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let axes_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("CAD world origin axes"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("axis_vertex"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: 24,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3],
                })],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::LineList,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("axis_fragment"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let mut axes = Vec::with_capacity(ORIGIN_AXES.len() * 2 * 24);
        for (end, color) in ORIGIN_AXES {
            for point in [[0.; 3], end] {
                floats(&mut axes, point.map(|v| v as f32));
                floats(&mut axes, color.map(|v| f32::from(v) / 255.));
            }
        }
        let axes_vertices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("CAD world origin axes"),
            contents: &axes,
            usage: wgpu::BufferUsages::VERTEX,
        });
        Self {
            images: reference_image::Images::new(device, format, &shader, &layout),
            format,
            pipelines,
            stock_pipeline,
            highlight_faces,
            highlight_edges,
            depth_reset,
            axes_pipeline,
            axes_vertices,
            contour_layout,
            no_contours,
            panes,
            meshes: BTreeMap::new(),
        }
    }
    fn prepare_pane(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene: &Arc<Scene>,
        view: View,
        slot: usize,
        pass: u64,
    ) {
        let View {
            references,
            camera,
            size,
            selection,
            style,
            section,
            origin_axes,
        } = view;
        let shared = self
            .panes
            .iter()
            .filter_map(|pane| pane.scene.as_ref())
            .find(|prepared| Arc::ptr_eq(&prepared.scene, scene) && prepared.selection == selection)
            .cloned();
        let prepared = if let Some(prepared) = shared {
            prepared
        } else {
            // Display-only elements (doors, windows) draw like instances at
            // their host's placement; their identity is their mesh identity.
            let element_meshes: BTreeMap<EntityId, &Arc<super::Geometry>> = scene
                .display_elements()
                .map(|element| (element.id, &element.geometry))
                .chain(scene.cut_meshes().map(|mesh| (mesh.id(), mesh)))
                .collect();
            let elements: Vec<super::Instance> = scene
                .display_elements()
                .filter_map(|element| {
                    let host = scene.instances().iter().find(|i| i.id == element.host)?;
                    Some(super::Instance {
                        id: element.id,
                        geometry: element.id,
                        transform: host.transform,
                        color: element.color,
                    })
                })
                .collect();
            let source = |id: &EntityId| {
                scene
                    .geometries()
                    .get(id)
                    .or_else(|| element_meshes.get(id).copied())
            };
            let mut groups: BTreeMap<EntityId, Vec<_>> = BTreeMap::new();
            for instance in scene.instances() {
                groups
                    .entry(scene.display_geometry(instance).id())
                    .or_default()
                    .push(instance);
            }
            for instance in &elements {
                groups.entry(instance.geometry).or_default().push(instance);
            }
            // Retain unchanged meshes for parts already drawn, even when
            // hidden. Reference and history geometry stays on the CPU until
            // a draw instance actually needs it.
            self.meshes.retain(|id, mesh| {
                source(id).is_some_and(|geometry| Arc::ptr_eq(&mesh.source, geometry))
            });
            for id in groups.keys() {
                if self.meshes.contains_key(id) {
                    continue;
                }
                let Some(geometry) = source(id) else {
                    continue;
                };
                let patterned = geometry.has_stock_surfaces();
                let stride = if patterned {
                    STOCK_VERTEX_BYTES
                } else {
                    DISPLAY_VERTEX_BYTES
                };
                let mut bytes = Vec::with_capacity(geometry.indices().len() * stride);
                for (triangle, face) in geometry
                    .indices()
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .zip(geometry.triangle_faces())
                {
                    let points = triangle.map(|index| geometry.vertices()[index as usize]);
                    let stock =
                        patterned.then(|| stock_vertices(geometry.stock_surface(*face), points));
                    for (i, point) in points.into_iter().enumerate() {
                        floats(&mut bytes, point.map(|v| v as f32));
                        words(&mut bytes, [*face]);
                        floats(
                            &mut bytes,
                            geometry
                                .face_color(*face)
                                .map_or([0., 0., 0., -1.], |c| c.map(|v| v as f32 / 255.)),
                        );
                        if let Some(stock) = stock {
                            floats(&mut bytes, stock[i]);
                        }
                    }
                }
                let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("Cached CAD mesh"),
                    contents: &bytes,
                    usage: wgpu::BufferUsages::VERTEX,
                });
                let mut edge_bytes = vec![];
                let mut feature_edge_count = 0;
                for feature in [true, false] {
                    for edge in geometry
                        .edges()
                        .iter()
                        .filter(|edge| geometry.is_feature_edge(edge.index) == feature)
                    {
                        for segment in edge.points_mm.windows(2) {
                            for p in segment {
                                floats(&mut edge_bytes, p.map(|v| v as f32));
                                words(&mut edge_bytes, [0x1000_0000 + edge.index]);
                                floats(&mut edge_bytes, [0., 0., 0., -1.]);
                            }
                        }
                    }
                    if feature {
                        feature_edge_count = (edge_bytes.len() / DISPLAY_VERTEX_BYTES) as u32;
                    }
                }
                let edge_count = (edge_bytes.len() / DISPLAY_VERTEX_BYTES) as u32;
                let edges = (!edge_bytes.is_empty()).then(|| {
                    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some("Cached B-rep edges"),
                        contents: &edge_bytes,
                        usage: wgpu::BufferUsages::VERTEX,
                    })
                });
                self.meshes.insert(
                    *id,
                    Arc::new(Mesh {
                        source: geometry.clone(),
                        vertices: buffer,
                        count: geometry.indices().len() as u32,
                        edges,
                        edge_count,
                        feature_edge_count,
                    }),
                );
            }
            let mut samples = Vec::new();
            let mut draws = Vec::with_capacity(groups.len());
            for (id, instances) in groups {
                let mesh = self.meshes[&id].clone();
                let mut bytes = Vec::with_capacity(instances.len() * 80);
                let mut records = 0;
                for instance in &instances {
                    records += 1;
                    for row in instance.transform.rows() {
                        floats(&mut bytes, row);
                    }
                    if let Some(span) = scene.contours.get(&instance.id) {
                        // False color overrides material and selection. Reuse those
                        // instance slots so ordinary draws need no extra vertex data.
                        floats(
                            &mut bytes,
                            [span.start as f32, span.end as f32, span.axis as f32, 1.],
                        );
                        words(
                            &mut bytes,
                            [(samples.len() / 16) as u32, 4, span.values.len() as u32, 0],
                        );
                        for stop in span.stops {
                            floats(&mut samples, stop.map(|v| f32::from(v) / 255.));
                        }
                        for value in &span.values {
                            floats(&mut samples, [*value, 0., 0., 0.]);
                        }
                        continue;
                    }
                    floats(&mut bytes, instance.color.map(|v| v as f32 / 255.));
                    let (face, part) = match &selection {
                        Some(Selection::Part(id)) if *id == instance.id => (u32::MAX, 1),
                        Some(Selection::Parts(ids)) if ids.contains(&instance.id) => (u32::MAX, 1),
                        Some(Selection::PartsAndFaces { parts, .. })
                            if parts.contains(&instance.id) =>
                        {
                            (u32::MAX, 1)
                        }
                        Some(Selection::Face {
                            instance: id,
                            ordinal,
                        }) if *id == instance.id => (*ordinal, 0),
                        Some(Selection::Edge {
                            instance: id,
                            ordinal,
                        }) if *id == instance.id => (0x1000_0000 + ordinal, 0),
                        Some(Selection::Vertex {
                            instance: id,
                            ordinal,
                        }) if *id == instance.id => (0x2000_0000 + ordinal, 0),
                        _ => (u32::MAX, 0),
                    };
                    let mut emphasis = [face, part, u32::MAX, 0];
                    if let Some(Selection::References(references)) = &selection {
                        emphasis = [
                            reference_code(references[0], instance.id),
                            0,
                            reference_code(references[1], instance.id),
                            0,
                        ];
                    }
                    let mut extra = vec![];
                    if let Some(Selection::Faces(faces) | Selection::PartsAndFaces { faces, .. }) =
                        &selection
                    {
                        let mut own = faces
                            .iter()
                            .filter(|(id, _)| *id == instance.id)
                            .map(|(_, ordinal)| *ordinal);
                        emphasis[0] = own.next().unwrap_or(u32::MAX);
                        extra.extend(own);
                    }
                    // The pending solid's color overrides STEP face colors.
                    if scene.is_import_preview_instance(instance.id) {
                        emphasis = [u32::MAX, 2, u32::MAX, 0];
                        extra.clear();
                    } else if scene.false_color {
                        // Identical values must agree with the legend even
                        // across STEP face materials and patterned stock.
                        emphasis = [u32::MAX, 3, u32::MAX, 0];
                        extra.clear();
                    }
                    words(&mut bytes, emphasis);
                    // Further faces of one instance are highlight-only overlay
                    // records (w = 1): identical placement at GreaterEqual depth,
                    // every other triangle and edge is discarded in the shader.
                    for ordinal in extra {
                        for row in instance.transform.rows() {
                            floats(&mut bytes, row);
                        }
                        floats(&mut bytes, instance.color.map(|v| v as f32 / 255.));
                        words(&mut bytes, [ordinal, 0, u32::MAX, 1]);
                        records += 1;
                    }
                }
                draws.push(Draw {
                    mesh,
                    count: records,
                    instances: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some("CAD instance placements"),
                        contents: &bytes,
                        usage: wgpu::BufferUsages::VERTEX,
                    }),
                });
            }
            Arc::new(PreparedScene {
                contours: (!samples.is_empty())
                    .then(|| contour_group(device, Some(queue), &self.contour_layout, samples)),
                scene: scene.clone(),
                selection,
                draws,
            })
        };
        let pane = &mut self.panes[slot];
        pane.references = self.images.prepare(device, queue, pass, &references);
        pane.scene = Some(prepared);
        pane.pass = Some(pass);
        pane.origin_axes = origin_axes;
        let [right, up, forward] = camera.basis();
        let distance = camera.eye_distance(size.y);
        let mut near = PERSPECTIVE_NEAR_MM;
        let mut far = distance + 1.;
        if !camera.perspective {
            let mut nearest = f32::INFINITY;
            let mut farthest = f32::NEG_INFINITY;
            let mut include_depth = |depth: f32| {
                nearest = nearest.min(depth);
                farthest = farthest.max(depth);
            };
            let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
            for corner in references.iter().flat_map(ReferencePlane::corners) {
                include_depth(camera.project(corner.map(|x| x as f32), viewport)[2]);
            }
            if let Some(bounds) = scene.world_bounds() {
                let [front, back] = camera.bounds_depths(bounds, size.y);
                include_depth(front as f32);
                include_depth(back as f32);
            }
            if origin_axes {
                let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
                for (end, _) in ORIGIN_AXES {
                    if let Some(segment) = camera.clip_segment([0.; 3], end, rect) {
                        let [a, b] = segment.map(|p| camera.project(p.map(|v| v as f32), rect));
                        // An offscreen guide must not reduce solid depth precision.
                        if egui::Rect::from_two_pos(egui::pos2(a[0], a[1]), egui::pos2(b[0], b[1]))
                            .intersects(rect)
                        {
                            include_depth(a[2]);
                            include_depth(b[2]);
                        }
                    }
                }
            }
            if nearest.is_finite() && farthest.is_finite() {
                let extent = distance.max(nearest.abs()).max(farthest.abs());
                let margin = (VIEW_DEPTH_MARGIN_MM as f32).max(8. * f32::EPSILON * extent);
                // Orthographic XY projection has no eye plane. Geometry in
                // front of the nominal eye still belongs to the same image.
                near = near.min(nearest - margin);
                far = far.max(farthest + margin);
            }
        }
        let mut bytes = Vec::with_capacity(CAMERA_BYTES);
        floats(&mut bytes, camera.target.into_iter().chain([0.]));
        floats(&mut bytes, right.into_iter().chain([0.]));
        floats(&mut bytes, up.into_iter().chain([0.]));
        floats(&mut bytes, forward.into_iter().chain([0.]));
        floats(
            &mut bytes,
            [size.x.max(1.), size.y.max(1.), camera.scale, distance],
        );
        floats(
            &mut bytes,
            [
                near,
                far,
                f32::from(camera.perspective),
                f32::from(style == DisplayStyle::Wire),
            ],
        );
        floats(&mut bytes, section.map_or([0.; 4], SectionPlane::uniform));
        queue.write_buffer(&pane.uniform, 0, &bytes);
    }
    fn finish_prepare(&mut self, pass: u64) {
        self.images.retain(pass);
        // Release draw buffers of panes closed since the previous pass.
        for pane in &mut self.panes {
            if pane.pass != Some(pass) {
                pane.references.clear();
                pane.scene = None;
            }
        }
    }
    fn draws(&self, slot: usize) -> &[Draw] {
        self.panes[slot]
            .scene
            .as_ref()
            .map_or(&[], |scene| scene.draws.as_slice())
    }
    fn paint(&self, pass: &mut wgpu::RenderPass<'_>, style: DisplayStyle, slot: usize) {
        let pane = &self.panes[slot];
        pass.set_pipeline(&self.depth_reset);
        pass.draw(0..3, 0..1);
        pass.set_bind_group(0, &pane.bind_group, &[]);
        let contours = pane
            .scene
            .as_ref()
            .and_then(|s| s.contours.as_ref())
            .unwrap_or(&self.no_contours);
        self.images.paint(pass, &pane.references, Depth::Behind);
        pass.set_bind_group(1, contours, &[]);
        let selection = pane
            .scene
            .as_ref()
            .and_then(|scene| scene.selection.as_ref());
        let face_highlight = style == DisplayStyle::Wire
            && selection.is_some_and(|selection| selection.highlights(TopologyKind::Face));
        let mut surface_pipeline = None;
        for draw in self.draws(slot) {
            let mesh = &draw.mesh;
            let highlight_only = style == DisplayStyle::Wire && !mesh.source.mesh_reference();
            if !highlight_only || face_highlight {
                let stock = mesh.source.has_stock_surfaces();
                if surface_pipeline != Some((stock, highlight_only)) {
                    pass.set_pipeline(if highlight_only {
                        &self.highlight_faces[usize::from(stock)]
                    } else if stock {
                        &self.stock_pipeline
                    } else {
                        &self.pipelines[0]
                    });
                    surface_pipeline = Some((stock, highlight_only));
                }
                pass.set_vertex_buffer(0, mesh.vertices.slice(..));
                pass.set_vertex_buffer(1, draw.instances.slice(..));
                pass.draw(0..mesh.count, 0..draw.count);
            }
        }
        let edge_highlight = style == DisplayStyle::Filled
            && selection.is_some_and(|selection| selection.highlights(TopologyKind::Edge));
        if style != DisplayStyle::Filled || edge_highlight {
            pass.set_pipeline(if edge_highlight {
                &self.highlight_edges
            } else if style == DisplayStyle::VisibleEdges {
                &self.pipelines[1]
            } else {
                &self.pipelines[2]
            });
            for draw in self.draws(slot) {
                let mesh = &draw.mesh;
                if let Some(edges) = &mesh.edges {
                    pass.set_vertex_buffer(0, edges.slice(..));
                    pass.set_vertex_buffer(1, draw.instances.slice(..));
                    let count = if style == DisplayStyle::VisibleEdges {
                        mesh.feature_edge_count
                    } else {
                        mesh.edge_count
                    };
                    pass.draw(0..count, 0..draw.count);
                }
            }
        }
        self.images.paint(pass, &pane.references, Depth::Model);
        self.images.paint(pass, &pane.references, Depth::Front);
        if pane.origin_axes {
            pass.set_bind_group(1, contours, &[]);
            pass.set_pipeline(&self.axes_pipeline);
            pass.set_vertex_buffer(0, self.axes_vertices.slice(..));
            pass.draw(0..(ORIGIN_AXES.len() as u32 * 2), 0..1);
        }
    }
}
/// Install the shared native viewport pipelines for a depth-enabled egui renderer.
/// Offscreen hosts use the same resources as native windows; the render pass
/// must provide a Depth32Float attachment.
pub fn install_renderer(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    resources: &mut CallbackResources,
) {
    resources.insert(Renderer::new(device, format));
}
fn native_origin_axes_key() -> egui::Id {
    egui::Id::new("depth-tested native origin axes")
}

pub(crate) fn native_origin_axes_available(
    ctx: &egui::Context,
    rect: egui::Rect,
    camera: Camera,
) -> bool {
    valid_view(rect, camera)
        && ctx.data(|data| {
            data.get_temp::<bool>(native_origin_axes_key())
                .unwrap_or(false)
        })
}

pub(crate) fn install(state: &egui_wgpu::RenderState, ctx: &egui::Context) {
    install_renderer(
        &state.device,
        state.target_format,
        &mut state.renderer.write().callback_resources,
    );
    ctx.data_mut(|data| data.insert_temp(native_origin_axes_key(), true));
}
#[derive(Clone)]
pub(super) struct View {
    pub(super) references: Arc<[ReferencePlane]>,
    pub(super) camera: Camera,
    pub(super) size: egui::Vec2,
    pub(super) selection: Option<Selection>,
    pub(super) style: DisplayStyle,
    pub(super) section: Option<SectionPlane>,
    pub(super) origin_axes: bool,
}
#[derive(Clone)]
struct Callback {
    scene: Arc<Scene>,
    view: View,
    slot: usize,
    pass: u64,
}
impl CallbackTrait for Callback {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _: &egui_wgpu::ScreenDescriptor,
        _: &mut wgpu::CommandEncoder,
        resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        if let Some(renderer) = resources.get_mut::<Renderer>() {
            let mut upload = trace::span(trace::Stage::Upload, "viewport");
            let stamp = self.scene.stamp();
            trace::set(&mut upload, "revision", stamp.revision);
            trace::set(&mut upload, "generation", stamp.generation);
            renderer.prepare_pane(
                device,
                queue,
                &self.scene,
                self.view.clone(),
                self.slot,
                self.pass,
            );
        }
        vec![]
    }
    fn finish_prepare(
        &self,
        _: &wgpu::Device,
        _: &wgpu::Queue,
        _: &mut wgpu::CommandEncoder,
        resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        if let Some(renderer) = resources.get_mut::<Renderer>() {
            renderer.finish_prepare(self.pass);
        }
        vec![]
    }
    fn paint(
        &self,
        _: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        resources: &CallbackResources,
    ) {
        if let Some(renderer) = resources.get::<Renderer>() {
            renderer.paint(pass, self.view.style, self.slot);
        }
    }
}
/// A depth-enabled solid viewport in the default pane. Grid and tool overlays
/// can follow in painter order. Geometry buffers survive camera motion.
pub fn paint_scene(
    painter: &egui::Painter,
    rect: egui::Rect,
    scene: Arc<Scene>,
    camera: Camera,
    selection: Option<Selection>,
    style: DisplayStyle,
) {
    paint_scene_section(painter, rect, scene, camera, selection, style, None);
}
pub fn paint_scene_section(
    painter: &egui::Painter,
    rect: egui::Rect,
    scene: Arc<Scene>,
    camera: Camera,
    selection: Option<Selection>,
    style: DisplayStyle,
    section: Option<SectionPlane>,
) {
    paint_scene_view(
        painter,
        rect,
        scene,
        View {
            references: Arc::default(),
            camera,
            size: rect.size(),
            selection,
            style,
            section,
            origin_axes: false,
        },
        0,
        true,
    );
}

fn valid_view(rect: egui::Rect, camera: Camera) -> bool {
    rect.is_finite()
        && rect.width() > 0.
        && rect.height() > 0.
        && camera.scale.is_finite()
        && camera.scale > 0.
        && camera
            .target
            .iter()
            .chain([&camera.yaw, &camera.pitch, &camera.roll])
            .all(|v| v.is_finite())
}

#[cfg(test)]
const PAINTED_SCENE: &str = "multicad.test.painted-scene";
/// Test-only: the scene the active 3D viewport painted in the latest pass.
#[cfg(test)]
pub(crate) fn painted_scene(ctx: &egui::Context) -> Option<Arc<Scene>> {
    let pass = ctx.cumulative_pass_nr();
    ctx.data(|d| d.get_temp::<(Arc<Scene>, u64)>(egui::Id::new(PAINTED_SCENE)))
        .filter(|(_, drawn)| pass.saturating_sub(*drawn) <= 1)
        .map(|(scene, _)| scene)
}
const EXPORT_VIEW: &str = "multicad.viewport-png.active-view";
const RECORD_EXPORT_VIEW: &str = "multicad.viewport-png.record-view";

pub(crate) fn record_export_view(ctx: &egui::Context, record: bool) {
    ctx.data_mut(|data| data.insert_temp(egui::Id::new(RECORD_EXPORT_VIEW), record));
}

#[derive(Clone)]
struct ExportView {
    callback: Callback,
    rect: egui::Rect,
}

/// Repaint just the active display scene for the window's next screenshot.
/// The foreground layer covers guides and controls without changing the model,
/// view settings, viewport layout, or the interactive selection.
pub(crate) fn paint_export_frame(
    ctx: &egui::Context,
    rect: egui::Rect,
    document: EntityId,
    revision: u64,
) -> bool {
    let pass = ctx.cumulative_pass_nr();
    let Some(mut export) = ctx.data_mut(|data| {
        let id = egui::Id::new(EXPORT_VIEW);
        let export = data.get_temp::<ExportView>(id);
        data.remove::<ExportView>(id);
        export
    }) else {
        return false;
    };
    let stamp = export.callback.scene.stamp();
    if export.callback.pass != pass
        || export.rect != rect
        || stamp.document != document
        || stamp.revision != revision
    {
        return false;
    }
    let layer = egui::LayerId::new(egui::Order::Tooltip, egui::Id::new(EXPORT_VIEW));
    ctx.move_to_top(layer);
    let painter = ctx.layer_painter(layer).with_clip_rect(rect);
    painter.rect_filled(rect, 0., egui::Color32::from_rgb(21, 27, 35));
    export.callback.view.selection = None;
    export.callback.view.origin_axes = false;
    painter.add(egui_wgpu::Callback::new_paint_callback(
        rect,
        export.callback,
    ));
    true
}

pub(super) fn paint_scene_view(
    painter: &egui::Painter,
    rect: egui::Rect,
    scene: Arc<Scene>,
    view: View,
    slot: usize,
    active: bool,
) {
    if slot >= PANE_COUNT || !valid_view(rect, view.camera) {
        return;
    }
    let pass = painter.ctx().cumulative_pass_nr();
    let callback = Callback {
        scene,
        view,
        slot,
        pass,
    };
    if active {
        crate::preview_capture::record_viewport(painter.ctx(), rect);
        painter.ctx().data_mut(|data| {
            #[cfg(test)]
            data.insert_temp(egui::Id::new(PAINTED_SCENE), (callback.scene.clone(), pass));
            if data.get_temp::<bool>(egui::Id::new(RECORD_EXPORT_VIEW)) == Some(true) {
                data.insert_temp(
                    egui::Id::new(EXPORT_VIEW),
                    ExportView {
                        callback: callback.clone(),
                        rect,
                    },
                );
            }
        });
    }
    painter.add(egui_wgpu::Callback::new_paint_callback(rect, callback));
}

/// Response-trace frame marker (CAD-347): its `prepare` runs after every
/// earlier paint callback has uploaded its buffers and its `paint` runs once
/// the drawable was acquired and this frame's commands are being encoded,
/// immediately before submission and presentation.
struct FrameMarker {
    frame: u64,
}
impl CallbackTrait for FrameMarker {
    fn prepare(
        &self,
        _: &wgpu::Device,
        _: &wgpu::Queue,
        _: &egui_wgpu::ScreenDescriptor,
        _: &mut wgpu::CommandEncoder,
        _: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        trace::mark("frame-prepared", |record| {
            record.insert("frame".into(), self.frame.into());
        });
        vec![]
    }
    fn paint(
        &self,
        _: egui::PaintCallbackInfo,
        _: &mut wgpu::RenderPass<'static>,
        _: &CallbackResources,
    ) {
        trace::mark("frame-encoded", |record| {
            record.insert("frame".into(), self.frame.into());
        });
    }
}
/// Add the frame marker on top of everything else; nothing is drawn.
pub(crate) fn paint_frame_marker(ctx: &egui::Context, frame: u64) {
    if !trace::enabled() {
        return;
    }
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Debug,
        egui::Id::new("response-trace-frame"),
    ));
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1., 1.));
    painter.add(egui_wgpu::Callback::new_paint_callback(
        rect,
        FrameMarker { frame },
    ));
}

#[cfg(test)]
mod tests;
