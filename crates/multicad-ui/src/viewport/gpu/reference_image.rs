//! Textured world quads use the solid vertex projection, including its
//! perspective clipping. References never write into the solid depth buffer.
use super::*;
use multicad_core::{
    model::imports::raster::{Depth, Placement},
    project_file::ContentHash,
};

#[derive(Clone)]
pub(crate) struct ReferencePlane {
    pub placement: Placement,
    pub size: [u32; 2],
    pub hash: ContentHash,
    pub rgba: Arc<[u8]>,
}
impl ReferencePlane {
    pub fn corners(&self) -> [[f64; 3]; 4] {
        self.placement.corners(self.size)
    }
}
pub(super) struct Quad {
    mode: Depth,
    vertices: wgpu::Buffer,
    texture: wgpu::BindGroup,
}
pub(super) struct Images {
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    plain: wgpu::RenderPipeline,
    tested: wgpu::RenderPipeline,
    cache: BTreeMap<ContentHash, (u64, wgpu::BindGroup)>,
}
impl Images {
    pub fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        shader: &wgpu::ShaderModule,
        camera: &wgpu::BindGroupLayout,
    ) -> Self {
        let label = Some("Reference image");
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty,
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label,
            entries: &[
                entry(
                    1,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                ),
                entry(
                    2,
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                ),
            ],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label,
            bind_group_layouts: &[Some(camera), Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |compare| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label,
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: shader,
                    entry_point: Some("reference_vs"),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: 24,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &wgpu::vertex_attr_array![0=>Float32x3,1=>Float32x3],
                    })],
                },
                primitive: Default::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: wgpu::TextureFormat::Depth32Float,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(compare),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: shader,
                    entry_point: Some("reference_fs"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        Self {
            plain: pipeline(wgpu::CompareFunction::Always),
            tested: pipeline(wgpu::CompareFunction::GreaterEqual),
            layout,
            sampler,
            cache: BTreeMap::new(),
        }
    }
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        pass: u64,
        images: &[ReferencePlane],
    ) -> Vec<Quad> {
        let label = Some("Reference image");
        images
            .iter()
            .map(|image| {
                let (last, texture) = self.cache.entry(image.hash).or_insert_with(|| {
                    let [width, height] = image.size;
                    let texture = device.create_texture_with_data(
                        queue,
                        &wgpu::TextureDescriptor {
                            label,
                            size: wgpu::Extent3d {
                                width,
                                height,
                                depth_or_array_layers: 1,
                            },
                            mip_level_count: 1,
                            sample_count: 1,
                            dimension: wgpu::TextureDimension::D2,
                            format: wgpu::TextureFormat::Rgba8Unorm,
                            usage: wgpu::TextureUsages::TEXTURE_BINDING,
                            view_formats: &[],
                        },
                        wgpu::util::TextureDataOrder::LayerMajor,
                        &image.rgba,
                    );
                    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label,
                        layout: &self.layout,
                        entries: &[
                            wgpu::BindGroupEntry {
                                binding: 1,
                                resource: wgpu::BindingResource::TextureView(
                                    &texture.create_view(&Default::default()),
                                ),
                            },
                            wgpu::BindGroupEntry {
                                binding: 2,
                                resource: wgpu::BindingResource::Sampler(&self.sampler),
                            },
                        ],
                    });
                    (pass, group)
                });
                *last = pass;
                let mut bytes = Vec::with_capacity(144);
                let corners = image.corners();
                for i in [0, 1, 2, 2, 3, 0] {
                    floats(&mut bytes, corners[i].map(|v| v as f32));
                    floats(
                        &mut bytes,
                        [
                            f32::from(i == 1 || i == 2),
                            f32::from(i >= 2),
                            image.placement.opacity,
                        ],
                    );
                }
                Quad {
                    mode: image.placement.depth,
                    texture: texture.clone(),
                    vertices: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label,
                        contents: &bytes,
                        usage: wgpu::BufferUsages::VERTEX,
                    }),
                }
            })
            .collect()
    }
    pub fn retain(&mut self, pass: u64) {
        self.cache.retain(|_, (last, _)| *last == pass);
    }
    pub fn paint(&self, pass: &mut wgpu::RenderPass<'_>, quads: &[Quad], mode: Depth) {
        for quad in quads.iter().filter(|q| q.mode == mode) {
            pass.set_pipeline(if mode == Depth::Model {
                &self.tested
            } else {
                &self.plain
            });
            pass.set_bind_group(1, &quad.texture, &[]);
            pass.set_vertex_buffer(0, quad.vertices.slice(..));
            pass.draw(0..6, 0..1);
        }
    }
}
