//! Draws a scene with wgpu.
//!
//! Each layer is first drawn as plain coverage, so that shapes that overlap within a layer stay
//! one even colour, and then coloured and laid over the layers below.

pub mod look;
mod picture;

use bytemuck::{Pod, Zeroable};
use ecad_geom::{Pt, Rect, pt};
use ecad_scene::{Item, Scene, Surface};
use picture::{GpuTile, Textures};
use std::fmt;
use std::mem::{offset_of, size_of};
use std::ops::Range;
use wgpu::util::DeviceExt;

const SAMPLES: u32 = 4;
const COVERAGE: wgpu::TextureFormat = wgpu::TextureFormat::R8Unorm;
/// Distance between colours in their buffer, as every device allows.
const COLOR_STEP: u64 = 256;
const MAX_LAYERS: usize = 256;

#[derive(Debug)]
pub enum Error {
    NoAdapter(String),
    NoDevice(String),
    ReadBack(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NoAdapter(e) => write!(f, "no usable graphics card: {e}"),
            Error::NoDevice(e) => write!(f, "the graphics card refused: {e}"),
            Error::ReadBack(e) => write!(f, "the picture could not be read back: {e}"),
        }
    }
}

impl std::error::Error for Error {}

/// Which part of the board is seen, and how large.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct View {
    pub center: Pt,
    /// Pixels per nanometre.
    pub scale: f64,
    /// Seen from the back.
    pub flipped: bool,
    pub width: u32,
    pub height: u32,
    /// Lines are drawn at least this wide, in pixels. At 0 they have their true width.
    pub thinnest: f32,
}

impl View {
    /// Shows all of `area` with a margin around it.
    pub fn fit(area: Rect, width: u32, height: u32) -> View {
        let (w, h) = area.size();
        let scale = if area.is_empty() {
            1e-5
        } else {
            0.94 * (width as f64 / w.max(1) as f64).min(height as f64 / h.max(1) as f64)
        };
        let mid = |a: i32, b: i32| ((a as i64 + b as i64) / 2) as i32;
        let center = if area.is_empty() {
            pt(0, 0)
        } else {
            pt(mid(area.min.x, area.max.x), mid(area.min.y, area.max.y))
        };
        View { center, scale, flipped: false, width, height, thinnest: 0.0 }
    }
}

/// One layer of the picture, from the bottom up.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Paint {
    pub surface: Surface,
    /// Red, green, blue and opacity, 0 to 1, as on screen.
    pub color: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ViewUniform {
    center: [i32; 2],
    scale: [f32; 2],
    size: [f32; 2],
    thinnest: f32,
    pad: f32,
}

/// Same layout as [`ecad_scene::Bar`].
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuBar {
    center: [i32; 2],
    along: [f32; 2],
    across_radius: [f32; 2],
    /// How much of its colour it shows.
    strength: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuVertex {
    at: [i32; 2],
    strength: f32,
}

/// A scene on the graphics card.
pub struct Model {
    sheets: Vec<(Surface, GpuSheet)>,
    tiles: Option<wgpu::Buffer>,
    /// In the order of `tiles`.
    pictures: Vec<(Surface, Option<wgpu::BindGroup>)>,
}

impl Model {
    fn has_picture(&self, surface: Surface) -> bool {
        self.pictures.iter().any(|(s, p)| *s == surface && p.is_some())
    }

    /// Leaves some items out from now on, and shows all others again. They have to be in order.
    /// `scene` is the one that was uploaded.
    pub fn hide(&mut self, scene: &Scene, items: &[u32]) {
        for ((_, gpu), sheet) in self.sheets.iter_mut().zip(&scene.sheets) {
            let bars = items.iter().map(|&i| sheet.bars_of(i));
            gpu.shown_bars = others(sheet.bars.len(), bars);
            let triangles = items.iter().map(|&i| sheet.triangles_of(i));
            let corners = triangles.map(|t| t.start * 3..t.end * 3);
            gpu.shown_mesh = others(sheet.indices.len(), corners);
        }
    }
}

struct GpuSheet {
    bars: Option<wgpu::Buffer>,
    mesh: Option<(wgpu::Buffer, wgpu::Buffer)>,
    /// The pieces of both that are drawn: bars, and indices of the mesh.
    shown_bars: Vec<Range<u32>>,
    shown_mesh: Vec<Range<u32>>,
}

/// What is left of `count` things without these pieces, which are in order.
fn others(count: usize, pieces: impl IntoIterator<Item = Range<usize>>) -> Vec<Range<u32>> {
    let mut out = Vec::new();
    let mut from = 0;
    let end = std::iter::once(count..count);
    for piece in pieces.into_iter().filter(|p| !p.is_empty()).chain(end) {
        if from < piece.start {
            out.push(from as u32..piece.start as u32);
        }
        from = piece.end;
    }
    out
}

struct Targets {
    size: (u32, u32),
    samples: wgpu::TextureView,
    coverage: wgpu::TextureView,
    bind: wgpu::BindGroup,
}

pub struct Renderer {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    bars: wgpu::RenderPipeline,
    triangles: wgpu::RenderPipeline,
    blend: wgpu::RenderPipeline,
    pictures: wgpu::RenderPipeline,
    picture_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    textures: Textures,
    coverage_layout: wgpu::BindGroupLayout,
    view: wgpu::Buffer,
    view_bind: wgpu::BindGroup,
    colors: wgpu::Buffer,
    colors_bind: wgpu::BindGroup,
    targets: Option<Targets>,
}

/// The format of pictures from [`Renderer::image`].
pub const IMAGE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

impl Renderer {
    /// A renderer without a window. Also gives the graphics card's name.
    pub fn headless() -> Result<(Renderer, String), Error> {
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let options = wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        };
        let adapter = pollster::block_on(instance.request_adapter(&options))
            .map_err(|e| Error::NoAdapter(e.to_string()))?;
        let name = adapter.get_info().name;
        let (device, queue) = pollster::block_on(open(&adapter))?;
        Ok((Renderer::new(device, queue, IMAGE_FORMAT), name))
    }

    /// `output` is the format of what [`Renderer::draw`] draws on.
    pub fn new(device: wgpu::Device, queue: wgpu::Queue, output: wgpu::TextureFormat) -> Renderer {
        let uniform = |label, visibility, dynamic, size| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(label),
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: dynamic,
                        min_binding_size: wgpu::BufferSize::new(size),
                    },
                    count: None,
                }],
            })
        };
        let view_size = size_of::<ViewUniform>() as u64;
        let view_layout = uniform("view", wgpu::ShaderStages::VERTEX, false, view_size);
        let color_layout = uniform("color", wgpu::ShaderStages::FRAGMENT, true, 16);
        let coverage_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("coverage"),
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

        let buffer = |label, size| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let view = buffer("view", view_size);
        let colors = buffer("colors", COLOR_STEP * MAX_LAYERS as u64);
        let bind = |layout, buffer, size| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer,
                        offset: 0,
                        size: wgpu::BufferSize::new(size),
                    }),
                }],
            })
        };
        let view_bind = bind(&view_layout, &view, view_size);
        let colors_bind = bind(&color_layout, &colors, 16);

        let shapes = device.create_shader_module(wgpu::include_wgsl!("shapes.wgsl"));
        let blending = device.create_shader_module(wgpu::include_wgsl!("blend.wgsl"));
        let keep_most = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Max,
        };
        let pipeline = |p: Pipeline| {
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(p.label),
                bind_group_layouts: p.groups,
                immediate_size: 0,
            });
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(p.label),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: p.module,
                    entry_point: Some(p.vertex),
                    compilation_options: Default::default(),
                    buffers: p.buffers,
                },
                primitive: wgpu::PrimitiveState { topology: p.topology, ..Default::default() },
                depth_stencil: None,
                multisample: wgpu::MultisampleState { count: p.samples, ..Default::default() },
                fragment: Some(wgpu::FragmentState {
                    module: p.module,
                    entry_point: Some(p.fragment),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: p.format,
                        blend: Some(p.blend),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let coverage_blend = wgpu::BlendState { color: keep_most, alpha: keep_most };
        let bars = pipeline(Pipeline {
            label: "bars",
            module: &shapes,
            vertex: "bar_vertex",
            fragment: "bar_fragment",
            groups: &[Some(&view_layout)],
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: size_of::<GpuBar>() as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &[
                    attribute(0, offset_of!(GpuBar, center), wgpu::VertexFormat::Sint32x2),
                    attribute(1, offset_of!(GpuBar, along), wgpu::VertexFormat::Float32x2),
                    attribute(2, offset_of!(GpuBar, across_radius), wgpu::VertexFormat::Float32x2),
                    attribute(3, offset_of!(GpuBar, strength), wgpu::VertexFormat::Float32),
                ],
            })],
            topology: wgpu::PrimitiveTopology::TriangleStrip,
            samples: SAMPLES,
            format: COVERAGE,
            blend: coverage_blend,
        });
        let triangles = pipeline(Pipeline {
            label: "triangles",
            module: &shapes,
            vertex: "triangle_vertex",
            fragment: "triangle_fragment",
            groups: &[Some(&view_layout)],
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: size_of::<GpuVertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &[
                    attribute(0, offset_of!(GpuVertex, at), wgpu::VertexFormat::Sint32x2),
                    attribute(1, offset_of!(GpuVertex, strength), wgpu::VertexFormat::Float32),
                ],
            })],
            topology: wgpu::PrimitiveTopology::TriangleList,
            samples: SAMPLES,
            format: COVERAGE,
            blend: coverage_blend,
        });
        let blend = pipeline(Pipeline {
            label: "blend",
            module: &blending,
            vertex: "vertex",
            fragment: "fragment",
            groups: &[Some(&coverage_layout), Some(&color_layout)],
            buffers: &[],
            topology: wgpu::PrimitiveTopology::TriangleList,
            samples: 1,
            format: output,
            blend: wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING,
        });
        let picture_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("picture"),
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
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("picture"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let showing = device.create_shader_module(wgpu::include_wgsl!("picture.wgsl"));
        let pictures = pipeline(Pipeline {
            label: "pictures",
            module: &showing,
            vertex: "vertex",
            fragment: "fragment",
            groups: &[Some(&view_layout), Some(&color_layout), Some(&picture_layout)],
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: size_of::<GpuTile>() as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &[
                    attribute(0, offset_of!(GpuTile, center), wgpu::VertexFormat::Sint32x2),
                    attribute(1, offset_of!(GpuTile, across), wgpu::VertexFormat::Float32x2),
                    attribute(2, offset_of!(GpuTile, down), wgpu::VertexFormat::Float32x2),
                    attribute(3, offset_of!(GpuTile, opacity), wgpu::VertexFormat::Float32),
                ],
            })],
            topology: wgpu::PrimitiveTopology::TriangleStrip,
            samples: 1,
            format: output,
            blend: wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING,
        });
        Renderer {
            device,
            queue,
            bars,
            triangles,
            blend,
            pictures,
            picture_layout,
            sampler,
            textures: Textures::default(),
            coverage_layout,
            view,
            view_bind,
            colors,
            colors_bind,
            targets: None,
        }
    }

    pub fn upload(&self, scene: &Scene) -> Model {
        self.upload_with(scene, |_| 1.0)
    }

    /// The same, where `strength` says how much of its layer's colour an item shows, 0 to 1.
    /// Where items of a layer cross, the stronger one is seen.
    pub fn upload_with(&self, scene: &Scene, strength: impl Fn(&Item) -> f32) -> Model {
        let strength: Vec<f32> = scene.items.iter().map(strength).collect();
        let strength = |item: u32| strength.get(item as usize).copied().unwrap_or(1.0);
        let buffer = |label, contents: &[u8], usage| {
            (!contents.is_empty()).then(|| {
                self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some(label),
                    contents,
                    usage,
                })
            })
        };
        let sheet = |s: &ecad_scene::Sheet| {
            let bars: Vec<GpuBar> = s
                .bars
                .iter()
                .map(|b| GpuBar {
                    center: b.center,
                    along: b.along,
                    across_radius: [b.across, b.radius],
                    strength: strength(b.item),
                })
                .collect();
            let vertices: Vec<GpuVertex> =
                s.vertices.iter().map(|v| GpuVertex { at: v.at, strength: strength(v.item) }).collect();
            let vertices =
                buffer("vertices", bytemuck::cast_slice(&vertices), wgpu::BufferUsages::VERTEX);
            let indices =
                buffer("indices", bytemuck::cast_slice(&s.indices), wgpu::BufferUsages::INDEX);
            GpuSheet {
                bars: buffer("bars", bytemuck::cast_slice(&bars), wgpu::BufferUsages::VERTEX),
                mesh: vertices.zip(indices),
                shown_bars: others(s.bars.len(), []),
                shown_mesh: others(s.indices.len(), []),
            }
        };
        let tiles: Vec<GpuTile> = scene
            .tiles
            .iter()
            .map(|t| GpuTile { center: t.center, across: t.across, down: t.down, opacity: t.opacity })
            .collect();
        let picture = |t: &ecad_scene::Tile| {
            let layout = &self.picture_layout;
            self.textures.get(&self.device, &self.queue, layout, &self.sampler, &t.picture)
        };
        Model {
            sheets: scene.sheets.iter().map(|s| (s.surface, sheet(s))).collect(),
            tiles: buffer("tiles", bytemuck::cast_slice(&tiles), wgpu::BufferUsages::VERTEX),
            pictures: scene.tiles.iter().map(|t| (t.surface, picture(t))).collect(),
        }
    }

    /// Draws on `output`, which must be as large as `view` says.
    pub fn draw(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        output: &wgpu::TextureView,
        model: &Model,
        view: &View,
        background: [f32; 4],
        layers: &[Paint],
    ) {
        let size = (view.width.max(1), view.height.max(1));
        if self.targets.as_ref().is_none_or(|t| t.size != size) {
            self.targets = Some(self.new_targets(size));
        }
        let Some(targets) = &self.targets else { return };
        let scale = view.scale as f32;
        let uniform = ViewUniform {
            center: [view.center.x, view.center.y],
            scale: [if view.flipped { -scale } else { scale }, scale],
            size: [size.0 as f32, size.1 as f32],
            thinnest: view.thinnest,
            pad: 0.0,
        };
        self.queue.write_buffer(&self.view, 0, bytemuck::bytes_of(&uniform));

        let drawn: Vec<(&Paint, &GpuSheet)> = layers
            .iter()
            .filter(|p| p.color[3] > 0.0)
            .filter_map(|p| Some((p, &model.sheets.iter().find(|(s, _)| *s == p.surface)?.1)))
            .filter(|(p, s)| s.bars.is_some() || s.mesh.is_some() || model.has_picture(p.surface))
            .take(MAX_LAYERS)
            .collect();
        let mut colors = vec![0u8; drawn.len() * COLOR_STEP as usize];
        for (chunk, (p, _)) in colors.chunks_exact_mut(COLOR_STEP as usize).zip(&drawn) {
            chunk[..16].copy_from_slice(bytemuck::bytes_of(&p.color));
        }
        self.queue.write_buffer(&self.colors, 0, &colors);

        let clear = |c: [f32; 4]| {
            let [r, g, b, a] = c.map(f64::from);
            wgpu::LoadOp::Clear(wgpu::Color { r, g, b, a })
        };
        let mut pass = |label, view, resolve_target, load, store| {
            encoder
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some(label),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view,
                        depth_slice: None,
                        resolve_target,
                        ops: wgpu::Operations { load, store },
                    })],
                    ..Default::default()
                })
                .forget_lifetime()
        };
        drop(pass("background", output, None, clear(background), wgpu::StoreOp::Store));
        for (i, (paint, sheet)) in drawn.iter().enumerate() {
            let color = [(i as u64 * COLOR_STEP) as u32];
            if let Some(tiles) = model.tiles.as_ref().filter(|_| model.has_picture(paint.surface)) {
                let mut p =
                    pass("pictures", output, None, wgpu::LoadOp::Load, wgpu::StoreOp::Store);
                p.set_pipeline(&self.pictures);
                p.set_bind_group(0, &self.view_bind, &[]);
                p.set_bind_group(1, &self.colors_bind, &color);
                p.set_vertex_buffer(0, tiles.slice(..));
                for (n, (surface, bind)) in (0..).zip(&model.pictures) {
                    if let Some(bind) = bind.as_ref().filter(|_| *surface == paint.surface) {
                        p.set_bind_group(2, bind, &[]);
                        p.draw(0..4, n..n + 1);
                    }
                }
            }
            if sheet.bars.is_none() && sheet.mesh.is_none() {
                continue;
            }
            {
                let mut p = pass(
                    "layer",
                    &targets.samples,
                    Some(&targets.coverage),
                    clear([0.0; 4]),
                    wgpu::StoreOp::Discard,
                );
                p.set_bind_group(0, &self.view_bind, &[]);
                if let Some((vertices, indices)) = &sheet.mesh {
                    p.set_pipeline(&self.triangles);
                    p.set_vertex_buffer(0, vertices.slice(..));
                    p.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint32);
                    for piece in &sheet.shown_mesh {
                        p.draw_indexed(piece.clone(), 0, 0..1);
                    }
                }
                if let Some(bars) = &sheet.bars {
                    p.set_pipeline(&self.bars);
                    p.set_vertex_buffer(0, bars.slice(..));
                    for piece in &sheet.shown_bars {
                        p.draw(0..4, piece.clone());
                    }
                }
            }
            let mut p =
                pass("blend", output, None, wgpu::LoadOp::Load, wgpu::StoreOp::Store);
            p.set_pipeline(&self.blend);
            p.set_bind_group(0, &targets.bind, &[]);
            p.set_bind_group(1, &self.colors_bind, &color);
            p.draw(0..3, 0..1);
        }
    }

    fn new_targets(&self, size: (u32, u32)) -> Targets {
        let texture = |label, samples, usage| {
            self.device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: extent(size),
                    mip_level_count: 1,
                    sample_count: samples,
                    dimension: wgpu::TextureDimension::D2,
                    format: COVERAGE,
                    usage,
                    view_formats: &[],
            texture_binding_view_dimension: None,
                })
                .create_view(&Default::default())
        };
        let attachment = wgpu::TextureUsages::RENDER_ATTACHMENT;
        let samples = texture("samples", SAMPLES, attachment);
        let coverage = texture("coverage", 1, attachment | wgpu::TextureUsages::TEXTURE_BINDING);
        let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("coverage"),
            layout: &self.coverage_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&coverage),
            }],
        });
        Targets { size, samples, coverage, bind }
    }

    /// Draws a picture and gives its pixels, row by row, red green blue alpha.
    pub fn image(
        &mut self,
        model: &Model,
        view: &View,
        background: [f32; 4],
        layers: &[Paint],
    ) -> Result<Vec<u8>, Error> {
        let size = (view.width.max(1), view.height.max(1));
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("image"),
            size: extent(size),
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: IMAGE_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let row = size.0 * 4;
        let padded = row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("image"),
            size: padded as u64 * size.1 as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        let output = texture.create_view(&Default::default());
        self.draw(&mut encoder, &output, model, view, background, layers);
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: None,
                },
            },
            extent(size),
        );
        self.queue.submit([encoder.finish()]);
        let (send, receive) = std::sync::mpsc::channel();
        buffer.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            let _ = send.send(r);
        });
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| Error::ReadBack(e.to_string()))?;
        match receive.recv() {
            Ok(Ok(())) => {}
            Ok(Err(e)) => return Err(Error::ReadBack(e.to_string())),
            Err(e) => return Err(Error::ReadBack(e.to_string())),
        }
        let data = buffer
            .slice(..)
            .get_mapped_range()
            .map_err(|e| Error::ReadBack(e.to_string()))?;
        let mut out = Vec::with_capacity(row as usize * size.1 as usize);
        for line in data.chunks_exact(padded as usize) {
            out.extend_from_slice(&line[..row as usize]);
        }
        Ok(out)
    }
}

struct Pipeline<'a> {
    label: &'a str,
    module: &'a wgpu::ShaderModule,
    vertex: &'a str,
    fragment: &'a str,
    groups: &'a [Option<&'a wgpu::BindGroupLayout>],
    buffers: &'a [Option<wgpu::VertexBufferLayout<'a>>],
    topology: wgpu::PrimitiveTopology,
    samples: u32,
    format: wgpu::TextureFormat,
    blend: wgpu::BlendState,
}

fn attribute(location: u32, offset: usize, format: wgpu::VertexFormat) -> wgpu::VertexAttribute {
    wgpu::VertexAttribute { format, offset: offset as u64, shader_location: location }
}

fn extent((width, height): (u32, u32)) -> wgpu::Extent3d {
    wgpu::Extent3d { width, height, depth_or_array_layers: 1 }
}

/// Opens a graphics card with room for large boards and large pictures.
pub async fn open(adapter: &wgpu::Adapter) -> Result<(wgpu::Device, wgpu::Queue), Error> {
    let have = adapter.limits();
    let required_limits = wgpu::Limits {
        max_buffer_size: have.max_buffer_size,
        max_texture_dimension_2d: have.max_texture_dimension_2d,
        ..wgpu::Limits::downlevel_defaults()
    };
    adapter
        .request_device(&wgpu::DeviceDescriptor { required_limits, ..Default::default() })
        .await
        .map_err(|e| Error::NoDevice(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::others;

    #[test]
    fn what_is_left_of_a_row_without_some_pieces() {
        let left = |count, pieces: &[(usize, usize)]| -> Vec<(u32, u32)> {
            let pieces = pieces.iter().map(|&(from, to)| from..to);
            others(count, pieces).into_iter().map(|p| (p.start, p.end)).collect()
        };
        assert_eq!(left(9, &[]), [(0, 9)]);
        assert_eq!(left(9, &[(0, 2), (2, 3), (5, 5), (7, 9)]), [(3, 7)]);
        assert_eq!(left(9, &[(4, 5)]), [(0, 4), (5, 9)]);
        assert_eq!(left(3, &[(0, 3)]), []);
        assert_eq!(left(0, &[]), []);
    }
}
