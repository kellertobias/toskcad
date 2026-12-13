//! Reuse the prepared native scene for a low-resolution, filtered backdrop.
//! No window screenshots, readback or feedback from the overlay itself.
use super::{CallbackResources, CallbackTrait, DisplayStyle, Renderer, egui, egui_wgpu, wgpu};

struct Glass {
    size: wgpu::Extent3d,
    color: wgpu::TextureView,
    depth: wgpu::TextureView,
    pipeline: wgpu::RenderPipeline,
    group: wgpu::BindGroup,
}

struct Backdrop {
    viewport: egui::Rect,
    panel: egui::Rect,
    pass: u64,
}

pub(crate) fn elevation_backdrop(
    viewport: egui::Rect,
    panel: egui::Rect,
    pass: u64,
) -> egui::PaintCallback {
    egui_wgpu::Callback::new_paint_callback(
        viewport,
        Backdrop {
            viewport,
            panel,
            pass,
        },
    )
}

impl Glass {
    fn new(device: &wgpu::Device, format: wgpu::TextureFormat, size: wgpu::Extent3d) -> Self {
        let texture = |format, extra| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some("Elevation backdrop"),
                    size,
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | extra,
                    view_formats: &[],
                })
                .create_view(&Default::default())
        };
        let color = texture(format, wgpu::TextureUsages::TEXTURE_BINDING);
        let depth = texture(
            wgpu::TextureFormat::Depth32Float,
            wgpu::TextureUsages::empty(),
        );
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Elevation glass"),
            source: wgpu::ShaderSource::Wgsl(include_str!("elevation.wgsl").into()),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Elevation glass"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vertex"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fragment"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Elevation glass"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&color),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ],
        });
        Self {
            size,
            color,
            depth,
            pipeline,
            group,
        }
    }
}
impl CallbackTrait for Backdrop {
    fn prepare(
        &self,
        device: &wgpu::Device,
        _: &wgpu::Queue,
        _: &egui_wgpu::ScreenDescriptor,
        encoder: &mut wgpu::CommandEncoder,
        resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let Some(renderer) = resources.get::<Renderer>() else {
            return vec![];
        };
        if renderer.panes[0].pass != Some(self.pass) {
            return vec![];
        }
        let size = wgpu::Extent3d {
            width: (self.viewport.width() / 4.).ceil().clamp(1., 1024.) as u32,
            height: (self.viewport.height() / 4.).ceil().clamp(1., 1024.) as u32,
            depth_or_array_layers: 1,
        };
        let format = renderer.format;
        if resources
            .get::<Glass>()
            .is_none_or(|glass| glass.size != size)
        {
            resources.insert(Glass::new(device, format, size));
        }
        let glass = resources.get::<Glass>().expect("installed backdrop");
        let renderer = resources.get::<Renderer>().expect("installed viewport");
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Elevation backdrop"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &glass.color,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: 0.082,
                        g: 0.106,
                        b: 0.137,
                        a: 1.,
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &glass.depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.),
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        // The panel is pinned near the top left. Include the kernel's border.
        let end = (self.panel.max - self.viewport.min) / self.viewport.size();
        pass.set_scissor_rect(
            0,
            0,
            ((end.x * size.width as f32).ceil() as u32 + 3).min(size.width),
            ((end.y * size.height as f32).ceil() as u32 + 3).min(size.height),
        );
        renderer.paint(&mut pass, DisplayStyle::Filled, 0);
        vec![]
    }
    fn paint(
        &self,
        _: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        resources: &CallbackResources,
    ) {
        if let Some(renderer) = resources.get::<Renderer>()
            && renderer.panes[0].pass == Some(self.pass)
            && let Some(glass) = resources.get::<Glass>()
        {
            pass.set_pipeline(&glass.pipeline);
            pass.set_bind_group(0, &glass.group, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}
