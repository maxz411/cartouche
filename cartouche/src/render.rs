//! Draws tiles and text with wgpu.

use crate::labels::TextVertex;
use crate::pen::{Built, SolidVertex, Vertex};
use crate::style::Color;
use crate::text::{ATLAS, Glyphs};
use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;

const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const SAMPLES: u32 = 4;
/// Each tile drawn in a frame has its own slot of this size in one uniform buffer.
const SLOT: u64 = 256;
const SLOTS: u64 = 512;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct TileUniform {
    pub matrix: [f32; 16],
    pub round: [f32; 16],
    pub clip: [f32; 4],
    pub params: [f32; 4],
    pub place: [f32; 4],
    pub globe: [f32; 4],
    pub eye: [f32; 4],
}

/// The body of the globe, drawn under the tiles.
pub(crate) struct Body {
    /// Clip space to world pixels around the middle of the view.
    pub inverse: [f32; 16],
    pub radius: f32,
    pub color: Color,
}

struct Mesh {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    count: u32,
}

/// A tile's triangles on the GPU.
pub(crate) struct GpuTile {
    flat: Option<Mesh>,
    solid: Option<Mesh>,
}

pub(crate) struct Renderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    format: wgpu::TextureFormat,
    color: wgpu::TextureView,
    depth: wgpu::TextureView,
    flat: wgpu::RenderPipeline,
    solid: wgpu::RenderPipeline,
    text: wgpu::RenderPipeline,
    body: wgpu::RenderPipeline,
    body_uniform: wgpu::Buffer,
    body_group: wgpu::BindGroup,
    tiles: wgpu::Buffer,
    tile_group: wgpu::BindGroup,
    screen: wgpu::Buffer,
    atlas: wgpu::Texture,
    text_group: wgpu::BindGroup,
    text_vertices: wgpu::Buffer,
    size: [u32; 2],
    density: f32,
}

fn attachment(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    size: [u32; 2],
) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: size[0],
                height: size[1],
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: SAMPLES,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        })
        .create_view(&Default::default())
}

#[allow(clippy::too_many_arguments)]
fn pipeline(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    module: &wgpu::ShaderModule,
    entry: &str,
    group: &wgpu::BindGroupLayout,
    vertices: Option<(u64, &[wgpu::VertexAttribute])>,
    depth: bool,
) -> wgpu::RenderPipeline {
    let buffers: Vec<_> = vertices
        .into_iter()
        .map(|(array_stride, attributes)| {
            Some(wgpu::VertexBufferLayout {
                array_stride,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes,
            })
        })
        .collect();
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: None,
        bind_group_layouts: &[Some(group)],
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: None,
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some(entry),
            compilation_options: Default::default(),
            buffers: &buffers,
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH,
            depth_write_enabled: Some(depth),
            depth_compare: Some(if depth {
                wgpu::CompareFunction::Less
            } else {
                wgpu::CompareFunction::Always
            }),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: wgpu::MultisampleState {
            count: SAMPLES,
            ..Default::default()
        },
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some("fragment"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

impl Renderer {
    pub fn new(device: wgpu::Device, queue: wgpu::Queue, format: wgpu::TextureFormat) -> Renderer {
        let shader = |source: &str| {
            device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: None,
                source: wgpu::ShaderSource::Wgsl(source.into()),
            })
        };
        let uniform = |dynamic: bool| wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: dynamic,
                min_binding_size: None,
            },
            count: None,
        };
        let buffer = |size: u64, usage: wgpu::BufferUsages| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size,
                usage: usage | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };

        let tile_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[uniform(true)],
        });
        let tiles = buffer(SLOT * SLOTS, wgpu::BufferUsages::UNIFORM);
        let tile_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &tile_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &tiles,
                    offset: 0,
                    size: wgpu::BufferSize::new(size_of::<TileUniform>() as u64),
                }),
            }],
        });
        let flat_shader = shader(include_str!("shaders/flat.wgsl"));
        let flat = pipeline(
            &device,
            format,
            &flat_shader,
            "vertex",
            &tile_layout,
            Some((
                size_of::<Vertex>() as u64,
                &wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Float32x2, 3 => Unorm8x4],
            )),
            false,
        );
        let solid = pipeline(
            &device,
            format,
            &flat_shader,
            "solid_vertex",
            &tile_layout,
            Some((
                size_of::<SolidVertex>() as u64,
                &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Unorm8x4],
            )),
            true,
        );

        let text_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[
                uniform(false),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let screen = buffer(16, wgpu::BufferUsages::UNIFORM);
        let atlas = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: ATLAS,
                height: ATLAS,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let text_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &text_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: screen.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(
                        &atlas.create_view(&Default::default()),
                    ),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ],
        });
        let text = pipeline(
            &device,
            format,
            &shader(include_str!("shaders/text.wgsl")),
            "vertex",
            &text_layout,
            Some((
                size_of::<TextVertex>() as u64,
                &wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Unorm8x4, 3 => Float32x2],
            )),
            false,
        );

        let body_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[uniform(false)],
        });
        let body_uniform = buffer(96, wgpu::BufferUsages::UNIFORM);
        let body_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &body_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: body_uniform.as_entire_binding(),
            }],
        });
        let body = pipeline(
            &device,
            format,
            &shader(include_str!("shaders/globe.wgsl")),
            "vertex",
            &body_layout,
            None,
            false,
        );

        Renderer {
            color: attachment(&device, format, [1, 1]),
            depth: attachment(&device, DEPTH, [1, 1]),
            text_vertices: buffer(1 << 16, wgpu::BufferUsages::VERTEX),
            device,
            queue,
            format,
            flat,
            solid,
            text,
            body,
            body_uniform,
            body_group,
            tiles,
            tile_group,
            screen,
            atlas,
            text_group,
            size: [1, 1],
            density: 1.0,
        }
    }

    /// Sets the target's size in physical pixels, and how many of them make a logical pixel.
    pub fn resize(&mut self, size: [u32; 2], density: f32) {
        self.density = density;
        if size != self.size {
            self.size = size;
            self.color = attachment(&self.device, self.format, size);
            self.depth = attachment(&self.device, DEPTH, size);
        }
    }

    pub fn srgb(&self) -> bool {
        self.format.is_srgb()
    }

    pub fn upload(&self, built: &Built) -> GpuTile {
        let mesh = |vertices: &[u8], indices: &[u32]| {
            (!indices.is_empty()).then(|| Mesh {
                vertices: self
                    .device
                    .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: None,
                        contents: vertices,
                        usage: wgpu::BufferUsages::VERTEX,
                    }),
                indices: self
                    .device
                    .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: None,
                        contents: bytemuck::cast_slice(indices),
                        usage: wgpu::BufferUsages::INDEX,
                    }),
                count: indices.len() as u32,
            })
        };
        GpuTile {
            flat: mesh(bytemuck::cast_slice(&built.vertices), &built.indices),
            solid: mesh(
                bytemuck::cast_slice(&built.solid_vertices),
                &built.solid_indices,
            ),
        }
    }

    /// Draws a frame: the tiles in order, what stands on them, then the text.
    pub fn render(
        &mut self,
        target: &wgpu::TextureView,
        background: Color,
        body: Option<Body>,
        draws: &[(&GpuTile, TileUniform)],
        text: &[TextVertex],
        glyphs: &mut Glyphs,
    ) {
        let draws = &draws[..draws.len().min(SLOTS as usize)];
        let mut slots = vec![0u8; draws.len() * SLOT as usize];
        for (slot, (_, uniform)) in slots
            .as_chunks_mut::<{ SLOT as usize }>()
            .0
            .iter_mut()
            .zip(draws)
        {
            slot[..size_of::<TileUniform>()].copy_from_slice(bytemuck::bytes_of(uniform));
        }
        self.queue.write_buffer(&self.tiles, 0, &slots);
        let srgb = if self.srgb() { 1.0 } else { 0.0 };
        let logical = self.size.map(|v| v as f32 / self.density);
        self.queue.write_buffer(
            &self.screen,
            0,
            bytemuck::cast_slice(&[logical[0], logical[1], self.density, srgb]),
        );
        if let Some([top, bottom]) = glyphs.dirty.take() {
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.atlas,
                    mip_level: 0,
                    origin: wgpu::Origin3d { x: 0, y: top, z: 0 },
                    aspect: wgpu::TextureAspect::All,
                },
                &glyphs.pixels[(top * ATLAS) as usize..(bottom * ATLAS) as usize],
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(ATLAS),
                    rows_per_image: None,
                },
                wgpu::Extent3d {
                    width: ATLAS,
                    height: bottom - top,
                    depth_or_array_layers: 1,
                },
            );
        }
        if let Some(body) = &body {
            let mut uniform = [0.0f32; 24];
            uniform[..16].copy_from_slice(&body.inverse);
            uniform[16..20].copy_from_slice(&body.color.0.map(|byte| f32::from(byte) / 255.0));
            uniform[20..22].copy_from_slice(&[body.radius, srgb]);
            self.queue
                .write_buffer(&self.body_uniform, 0, bytemuck::cast_slice(&uniform));
        }
        let text_bytes: &[u8] = bytemuck::cast_slice(text);
        if text_bytes.len() as u64 > self.text_vertices.size() {
            self.text_vertices = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: (text_bytes.len() as u64).next_power_of_two(),
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        self.queue.write_buffer(&self.text_vertices, 0, text_bytes);

        let channel = |byte: u8| {
            let value = f64::from(byte) / 255.0;
            if self.srgb() { value.powf(2.2) } else { value }
        };
        let [r, g, b, _] = background.0;
        let mut encoder = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.color,
                    depth_slice: None,
                    resolve_target: Some(target),
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: channel(r),
                            g: channel(g),
                            b: channel(b),
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Discard,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            if body.is_some() {
                pass.set_pipeline(&self.body);
                pass.set_bind_group(0, &self.body_group, &[]);
                pass.draw(0..3, 0..1);
            }
            let passes = [
                (
                    &self.flat,
                    (|tile| &tile.flat) as fn(&GpuTile) -> &Option<Mesh>,
                ),
                (&self.solid, |tile| &tile.solid),
            ];
            for (pipeline, mesh) in passes {
                pass.set_pipeline(pipeline);
                for (slot, (tile, _)) in draws.iter().enumerate() {
                    if let Some(mesh) = mesh(tile) {
                        pass.set_bind_group(0, &self.tile_group, &[slot as u32 * SLOT as u32]);
                        pass.set_vertex_buffer(0, mesh.vertices.slice(..));
                        pass.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
                        pass.draw_indexed(0..mesh.count, 0, 0..1);
                    }
                }
            }
            if !text.is_empty() {
                pass.set_pipeline(&self.text);
                pass.set_bind_group(0, &self.text_group, &[]);
                pass.set_vertex_buffer(0, self.text_vertices.slice(..text_bytes.len() as u64));
                pass.draw(0..text.len() as u32, 0..1);
            }
        }
        self.queue.submit([encoder.finish()]);
    }
}
