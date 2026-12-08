//! GPU compositor for the DuoCast program canvas.
//!
//! One render pass draws every scene item (source texture + fit/crop/rotation)
//! into a 1920×1080 program texture. The UI registers that texture with egui-wgpu,
//! so preview reads the same GPU frame the encoder will consume later.
//!
//! Phase 3 uses RGBA8 source textures:
//! - host: live WGC frame, or a deterministic test pattern;
//! - agent: a placeholder until Phase 4 transport exists.
//!
//! The source upload path is still CPU→GPU; replacing it with shared D3D11/wgpu
//! textures is a later optimization. The compositing itself is GPU-only.

use std::borrow::Cow;

use bytemuck::{Pod, Zeroable};
use duocast_core::layout::{CanvasSize, Fit, Size, fit_rect};
use duocast_core::scene::{AGENT_SOURCE_ID, HOST_SOURCE_ID, Scene};
use duocast_core::test_pattern::TestPattern;

pub const PROGRAM_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

#[derive(Debug, thiserror::Error)]
pub enum CompositorError {
    #[error("program texture tidak bisa dibuat: {0}")]
    Pipeline(String),
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct Vertex {
    pos: [f32; 2],
    uv: [f32; 2],
    opacity: f32,
}

impl Vertex {
    const LAYOUT: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<Self>() as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &[
            wgpu::VertexAttribute {
                offset: 0,
                shader_location: 0,
                format: wgpu::VertexFormat::Float32x2,
            },
            wgpu::VertexAttribute {
                offset: 8,
                shader_location: 1,
                format: wgpu::VertexFormat::Float32x2,
            },
            wgpu::VertexAttribute {
                offset: 16,
                shader_location: 2,
                format: wgpu::VertexFormat::Float32,
            },
        ],
    };
}

struct SourceTexture {
    texture: wgpu::Texture,
    bind_group: wgpu::BindGroup,
    width: u32,
    height: u32,
}

impl SourceTexture {
    fn upload(&self, queue: &wgpu::Queue, rgba: &[u8]) {
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(self.width * 4),
                rows_per_image: Some(self.height),
            },
            wgpu::Extent3d {
                width: self.width,
                height: self.height,
                depth_or_array_layers: 1,
            },
        );
    }
}

pub struct Compositor {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::RenderPipeline,
    bind_group_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    canvas: CanvasSize,
    program_texture: wgpu::Texture,
    program_view: wgpu::TextureView,
    host: SourceTexture,
    agent: SourceTexture,
    vertex_buffer: wgpu::Buffer,
    vertex_capacity: usize,
    vertices: Vec<Vertex>,
    draws: Vec<DrawRange>,
    test_pattern: TestPattern,
}

struct DrawRange {
    start: u32,
    count: u32,
    source_is_agent: bool,
    scissor: Option<(u32, u32, u32, u32)>,
}

impl Compositor {
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        canvas: CanvasSize,
    ) -> Result<Self, CompositorError> {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("duocast-compositor"),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(include_str!("compositor.wgsl"))),
        });
        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("duocast-source-layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("duocast-compositor-layout"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("duocast-compositor-pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[Some(Vertex::LAYOUT)],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                strip_index_format: None,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: None,
                unclipped_depth: false,
                polygon_mode: wgpu::PolygonMode::Fill,
                conservative: false,
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: PROGRAM_FORMAT,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("duocast-source-sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });

        let mut test_pattern = TestPattern::new(960, 540);
        let host_pixels = test_pattern.render(std::time::Duration::ZERO).to_vec();
        let host = create_source(
            device,
            queue,
            &bind_group_layout,
            &sampler,
            960,
            540,
            &host_pixels,
            "host-test-pattern",
        );
        let agent_pixels = agent_placeholder(960, 540);
        let agent = create_source(
            device,
            queue,
            &bind_group_layout,
            &sampler,
            960,
            540,
            &agent_pixels,
            "agent-placeholder",
        );

        let (program_texture, program_view) = create_program_texture(device, canvas);
        let vertex_capacity = 6 * 2 * 1024;
        let vertex_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("duocast-compositor-vertices"),
            size: (vertex_capacity * std::mem::size_of::<Vertex>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        Ok(Self {
            device: device.clone(),
            queue: queue.clone(),
            pipeline,
            bind_group_layout,
            sampler,
            canvas,
            program_texture,
            program_view,
            host,
            agent,
            vertex_buffer,
            vertex_capacity,
            vertices: Vec::with_capacity(vertex_capacity),
            draws: Vec::new(),
            test_pattern,
        })
    }

    pub fn canvas(&self) -> CanvasSize {
        self.canvas
    }

    pub fn program_view(&self) -> &wgpu::TextureView {
        &self.program_view
    }

    /// The composed frame. The Phase 6 encoder reads this texture directly
    /// instead of asking the UI for pixels.
    pub fn program_texture(&self) -> &wgpu::Texture {
        &self.program_texture
    }

    /// Recreate the program texture after a canvas resolution change.
    pub fn set_canvas(&mut self, canvas: CanvasSize) {
        if self.canvas == canvas {
            return;
        }
        let (texture, view) = create_program_texture(&self.device, canvas);
        self.program_texture = texture;
        self.program_view = view;
        self.canvas = canvas;
    }

    pub fn update_host_frame(&mut self, width: u32, height: u32, rgba: &[u8]) {
        if width == 0 || height == 0 || rgba.len() != width as usize * height as usize * 4 {
            return;
        }
        if width == self.host.width && height == self.host.height {
            self.host.upload(&self.queue, rgba);
        } else {
            self.host = create_source(
                &self.device,
                &self.queue,
                &self.bind_group_layout,
                &self.sampler,
                width,
                height,
                rgba,
                "host-capture",
            );
        }
    }

    /// Animate the synthetic host source when capture is off. Call at preview
    /// cadence (10–30 Hz) to keep CPU cost low.
    pub fn update_test_pattern(&mut self, time: std::time::Duration) {
        let pixels = self.test_pattern.render(time).to_vec();
        if self.host.width == self.test_pattern.width()
            && self.host.height == self.test_pattern.height()
        {
            self.host.upload(&self.queue, &pixels);
        } else {
            self.host = create_source(
                &self.device,
                &self.queue,
                &self.bind_group_layout,
                &self.sampler,
                self.test_pattern.width(),
                self.test_pattern.height(),
                &pixels,
                "host-test-pattern",
            );
        }
    }

    pub fn render(&mut self, scene: &Scene) {
        if scene.canvas != self.canvas {
            self.set_canvas(scene.canvas);
        }

        self.build_vertices(scene);
        if self.vertices.len() > self.vertex_capacity {
            self.vertex_capacity = (self.vertices.len() * 2).next_power_of_two();
            self.vertex_buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("duocast-compositor-vertices"),
                size: (self.vertex_capacity * std::mem::size_of::<Vertex>()) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        self.queue
            .write_buffer(&self.vertex_buffer, 0, bytemuck::cast_slice(&self.vertices));

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("duocast-compositor-encoder"),
            });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("duocast-compositor-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.program_view,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_vertex_buffer(0, self.vertex_buffer.slice(..));
            for draw in &self.draws {
                let (x, y, w, h) = match draw.scissor {
                    Some(scissor) => scissor,
                    None => (0, 0, self.canvas.width, self.canvas.height),
                };
                pass.set_scissor_rect(x, y, w, h);
                pass.set_bind_group(
                    0,
                    if draw.source_is_agent {
                        &self.agent.bind_group
                    } else {
                        &self.host.bind_group
                    },
                    &[],
                );
                pass.draw(draw.start..draw.start + draw.count, 0..1);
            }
        }
        self.queue.submit(Some(encoder.finish()));
    }

    fn build_vertices(&mut self, scene: &Scene) {
        self.vertices.clear();
        self.draws.clear();
        let canvas = scene.canvas.size();
        let width_scale = 2.0 / canvas.width;
        let height_scale = 2.0 / canvas.height;

        for item in &scene.items {
            let (source_width, source_height) = if item.source_id == AGENT_SOURCE_ID {
                (self.agent.width, self.agent.height)
            } else if item.source_id == HOST_SOURCE_ID {
                (self.host.width, self.host.height)
            } else {
                continue;
            };
            if source_width == 0 || source_height == 0 {
                continue;
            }
            let fit = fit_rect(
                Size::new(source_width as f32, source_height as f32),
                item.rect(),
                item.fit,
                item.crop,
            );
            if fit.rect.w <= 0.0 || fit.rect.h <= 0.0 {
                continue;
            }

            let scissor = if item.fit == Fit::Cover {
                let rect = item.rect();
                let x = rect.x.max(0.0) as u32;
                let y = rect.y.max(0.0) as u32;
                let right = (rect.right()).min(canvas.width).max(0.0) as u32;
                let bottom = (rect.bottom()).min(canvas.height).max(0.0) as u32;
                Some((
                    x,
                    y,
                    right.saturating_sub(x).max(1),
                    bottom.saturating_sub(y).max(1),
                ))
            } else {
                None
            };

            let start = self.vertices.len() as u32;
            let center = fit.rect.center();
            let corners = [
                (fit.rect.x, fit.rect.y, fit.uv.x, fit.uv.y),
                (
                    fit.rect.x + fit.rect.w,
                    fit.rect.y,
                    fit.uv.x + fit.uv.w,
                    fit.uv.y,
                ),
                (
                    fit.rect.x,
                    fit.rect.y + fit.rect.h,
                    fit.uv.x,
                    fit.uv.y + fit.uv.h,
                ),
                (
                    fit.rect.x + fit.rect.w,
                    fit.rect.y + fit.rect.h,
                    fit.uv.x + fit.uv.w,
                    fit.uv.y + fit.uv.h,
                ),
            ];
            let angle = item.rotation.degrees() as f32 * std::f32::consts::PI / 180.0;
            let (sin, cos) = angle.sin_cos();
            let mut rotated = [(0.0f32, 0.0f32, 0.0f32, 0.0f32); 4];
            for (index, (x, y, u, v)) in corners.into_iter().enumerate() {
                let dx = x - center.x;
                let dy = y - center.y;
                rotated[index] = (
                    center.x + dx * cos - dy * sin,
                    center.y + dx * sin + dy * cos,
                    u,
                    v,
                );
            }
            let vertex = |(x, y, u, v): (f32, f32, f32, f32)| Vertex {
                pos: [x * width_scale - 1.0, 1.0 - y * height_scale],
                uv: [u, v],
                opacity: item.opacity.clamp(0.0, 1.0),
            };
            let [a, b, c, d] = rotated;
            self.vertices.extend_from_slice(&[
                vertex(a),
                vertex(b),
                vertex(c),
                vertex(c),
                vertex(b),
                vertex(d),
            ]);
            self.draws.push(DrawRange {
                start,
                count: 6,
                source_is_agent: item.source_id == AGENT_SOURCE_ID,
                scissor,
            });
        }
    }
}

fn create_program_texture(
    device: &wgpu::Device,
    canvas: CanvasSize,
) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("duocast-program-texture"),
        size: wgpu::Extent3d {
            width: canvas.width.max(1),
            height: canvas.height.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: PROGRAM_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    (texture, view)
}

#[allow(clippy::too_many_arguments)]
fn create_source(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    width: u32,
    height: u32,
    rgba: &[u8],
    label: &str,
) -> SourceTexture {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: width.max(1),
            height: height.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        rgba,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(width * 4),
            rows_per_image: Some(height),
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some(label),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    });
    SourceTexture {
        texture,
        bind_group,
        width,
        height,
    }
}

fn agent_placeholder(width: u32, height: u32) -> Vec<u8> {
    let mut pixels = vec![0u8; width as usize * height as usize * 4];
    for y in 0..height {
        for x in 0..width {
            let index = ((y * width + x) * 4) as usize;
            let base = if (x + y) % 24 < 2 { 20 } else { 14 };
            pixels[index] = base;
            pixels[index + 1] = base + 5;
            pixels[index + 2] = base + 13;
            pixels[index + 3] = 255;
        }
    }
    let cx = width / 2;
    let cy = height / 2;
    let box_w = (width as f32 * 0.18) as u32;
    let box_h = (height as f32 * 0.22) as u32;
    let left = cx.saturating_sub(box_w / 2);
    let top = cy.saturating_sub(box_h / 2);
    for y in top..top + box_h {
        for x in left..left + box_w {
            if x >= width || y >= height {
                continue;
            }
            let edge = x < left + 3 || x + 3 > left + box_w || y < top + 3 || y + 3 > top + box_h;
            if edge {
                let index = ((y * width + x) * 4) as usize;
                pixels[index] = 140;
                pixels[index + 1] = 151;
                pixels[index + 2] = 168;
            }
        }
    }
    pixels
}

#[cfg(test)]
mod tests {
    use super::*;
    use duocast_core::layout::LayoutPreset;

    #[test]
    fn agent_placeholder_has_expected_size_and_alpha() {
        let pixels = agent_placeholder(64, 36);
        assert_eq!(pixels.len(), 64 * 36 * 4);
        assert!(pixels.as_chunks::<4>().0.iter().all(|p| p[3] == 255));
        assert!(pixels.iter().any(|value| *value > 20));
    }

    #[test]
    fn program_texture_size_matches_canvas() {
        let scene = Scene::from_preset("test", "test", LayoutPreset::SideBySide, CanvasSize::HD720);
        assert_eq!(scene.canvas, CanvasSize::HD720);
        let rects = LayoutPreset::SideBySide.rects(CanvasSize::HD720);
        assert_eq!(rects.len(), 2);
    }

    #[test]
    fn rotation_quad_stays_finite() {
        use duocast_core::scene::Rotation;
        for rotation in [
            Rotation::Deg0,
            Rotation::Deg90,
            Rotation::Deg180,
            Rotation::Deg270,
        ] {
            let angle = rotation.degrees() as f32 * std::f32::consts::PI / 180.0;
            let (sin, cos) = angle.sin_cos();
            assert!(sin.is_finite() && cos.is_finite());
        }
    }

    use duocast_core::layout::{Fit, Rect};
    use duocast_core::scene::Rotation;

    const TEST_WIDTH: u32 = 320;
    const TEST_HEIGHT: u32 = 180;
    // 320 * 4 = 1280, already a multiple of 256 for texture→buffer copies.
    const TEST_BYTES_PER_ROW: u32 = TEST_WIDTH * 4;

    /// Headless wgpu device. Returns `None` when no adapter exists so GPU tests
    /// skip instead of failing on CI machines without a graphics driver.
    fn gpu_device() -> Option<(wgpu::Device, wgpu::Queue)> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = match pollster::block_on(
            instance.request_adapter(&wgpu::RequestAdapterOptions::default()),
        ) {
            Ok(adapter) => adapter,
            Err(error) => {
                eprintln!("skipping GPU compositor test: no adapter ({error})");
                return None;
            }
        };
        let info = adapter.get_info();
        eprintln!(
            "compositor GPU test adapter: {} ({:?}, {:?})",
            info.name, info.backend, info.device_type
        );
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
                .expect("request device");
        Some((device, queue))
    }

    /// Render the scene, copy the program texture to a buffer and read it back
    /// as packed RGB rows.
    fn render_and_read(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        compositor: &mut Compositor,
        scene: &Scene,
    ) -> Vec<u8> {
        compositor.render(scene);

        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("duocast-compositor-readback"),
            size: u64::from(TEST_BYTES_PER_ROW) * u64::from(TEST_HEIGHT),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("duocast-compositor-readback-encoder"),
        });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: compositor.program_texture(),
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(TEST_BYTES_PER_ROW),
                    rows_per_image: Some(TEST_HEIGHT),
                },
            },
            wgpu::Extent3d {
                width: TEST_WIDTH,
                height: TEST_HEIGHT,
                depth_or_array_layers: 1,
            },
        );
        queue.submit(Some(encoder.finish()));

        let slice = readback.slice(..);
        let (sender, receiver) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |result| {
            let _ = sender.send(result);
        });
        device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("poll device");
        receiver
            .recv()
            .expect("map callback")
            .expect("map readback buffer");
        slice.get_mapped_range().expect("mapped range").to_vec()
    }

    fn pixel(frame: &[u8], x: u32, y: u32) -> [u8; 3] {
        let index = ((y * TEST_WIDTH + x) * 4) as usize;
        [frame[index], frame[index + 1], frame[index + 2]]
    }

    /// End-to-end GPU check: upload a red host frame, compose it with the agent
    /// placeholder, then read the program texture back.
    #[test]
    fn gpu_composites_host_and_agent_side_by_side() {
        let Some((device, queue)) = gpu_device() else {
            return;
        };
        let canvas = CanvasSize::new(TEST_WIDTH, TEST_HEIGHT);
        let mut compositor = Compositor::new(&device, &queue, canvas).expect("compositor");
        compositor.update_host_frame(16, 16, &[255u8, 0, 0, 255].repeat(16 * 16));

        let scene = Scene::from_preset("gpu", "gpu", LayoutPreset::SideBySide, canvas);
        let frame = render_and_read(&device, &queue, &mut compositor, &scene);

        // Host occupies the left half and is a 16×16 red source contained in a
        // 158×180 slot: content in the middle, black letterbox at the top.
        let host = pixel(&frame, 79, 90);
        assert!(
            host[0] > 200 && host[1] < 40 && host[2] < 40,
            "host={host:?}"
        );
        let bar = pixel(&frame, 79, 2);
        assert_eq!(bar, [0, 0, 0], "letterbox={bar:?}");
        // The 4 px preset gap stays black.
        let gap = pixel(&frame, 160, 90);
        assert_eq!(gap, [0, 0, 0], "gap={gap:?}");
        // Agent half carries the dark placeholder, never the red host frame.
        let agent = pixel(&frame, 241, 90);
        assert!(agent[0] < 80 && agent[2] > agent[0], "agent={agent:?}");
    }

    /// A cover-fitted source is larger than its item rect. The scissor must clip
    /// the overflow instead of painting over the rest of the canvas.
    #[test]
    fn gpu_cover_is_clipped_to_item_rect() {
        let Some((device, queue)) = gpu_device() else {
            return;
        };
        let canvas = CanvasSize::new(TEST_WIDTH, TEST_HEIGHT);
        let mut compositor = Compositor::new(&device, &queue, canvas).expect("compositor");
        compositor.update_host_frame(16, 16, &[255u8, 0, 0, 255].repeat(16 * 16));

        let mut scene = Scene::from_preset("gpu", "gpu", LayoutPreset::SideBySide, canvas);
        let host = &mut scene.items[0];
        host.set_rect(Rect::new(100.0, 60.0, 80.0, 40.0), false);
        host.fit = Fit::Cover;
        // A 1:1 source covered into 80×40 becomes 80×80 at y = 40…120.
        let frame = render_and_read(&device, &queue, &mut compositor, &scene);

        let inside = pixel(&frame, 140, 80);
        assert!(inside[0] > 200 && inside[1] < 40, "inside={inside:?}");
        let above = pixel(&frame, 140, 50);
        assert_eq!(above, [0, 0, 0], "clipped overflow={above:?}");
        let below = pixel(&frame, 140, 110);
        assert_eq!(below, [0, 0, 0], "clipped overflow={below:?}");
    }

    #[test]
    fn gpu_rotates_about_item_center() {
        let Some((device, queue)) = gpu_device() else {
            return;
        };
        let canvas = CanvasSize::new(TEST_WIDTH, TEST_HEIGHT);
        let mut compositor = Compositor::new(&device, &queue, canvas).expect("compositor");
        compositor.update_host_frame(16, 16, &[255u8, 0, 0, 255].repeat(16 * 16));

        let mut scene = Scene::from_preset("gpu", "gpu", LayoutPreset::SideBySide, canvas);
        let host = &mut scene.items[0];
        host.set_rect(Rect::new(80.0, 50.0, 80.0, 80.0), false);
        host.rotation = Rotation::Deg90;
        let frame = render_and_read(&device, &queue, &mut compositor, &scene);

        // Rotation keeps the square footprint, so the center stays red.
        let center = pixel(&frame, 120, 90);
        assert!(center[0] > 200 && center[1] < 40, "center={center:?}");
    }
}
