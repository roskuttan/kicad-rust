//! Puts a frame together: grid, board, what is selected, what is pointed at, and the interface.
//!
//! Each part of the board is kept as a finished picture, and only drawn again when it changes.
//! So moving the pointer over a huge board costs no more than over a small one.

use crate::text::{ATLAS, Patch};
use crate::ui::Quad;
use bytemuck::{Pod, Zeroable};
use ecad_geom::Pt;
use ecad_render::{Model, Paint, Renderer, View, look};
use ecad_scene::{Item, Scene, Source};
use std::mem::size_of;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// The format the board's pictures are drawn in.
const PICTURE: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// A board that takes longer than this to draw is moved as a picture while the view moves.
const SLOW: Duration = Duration::from_millis(14);
/// How much of its colour a filled area shows.
const AREA: f32 = 0.38;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Grid {
    pub color: [f32; 4],
    /// Position of one grid point, in pixels.
    pub origin: [f32; 2],
    /// Pixels between points.
    pub step: f32,
    pub radius: f32,
}

/// Which finished picture.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Part {
    /// Lies below the board.
    Map,
    Board,
    Selection,
    Hover,
    /// Something else, shown in a window of the interface.
    Sample,
}

/// Those that belong to the board.
const PARTS: usize = 4;

/// Where and how [`Part::Sample`] is shown.
pub struct Sample {
    /// Its size is that of the place.
    pub view: View,
    /// The place on screen, in pixels.
    pub corner: [f32; 2],
    pub paints: Vec<Paint>,
}

/// Everything that is on screen at one moment.
pub struct Frame<'a> {
    pub view: View,
    /// What is behind all of it.
    pub back: [f32; 4],
    pub grid: Option<Grid>,
    /// The board in 3D, in the size of the window. It takes the place of the grid and the parts.
    pub space: Option<wgpu::TextureView>,
    /// Layers and opacity of each [`Part`].
    pub parts: [(Vec<Paint>, f32); PARTS],
    /// How far the selection is from its place on the board.
    pub moved: Pt,
    pub sample: Option<Sample>,
    pub quads: &'a [Quad],
    pub patches: Vec<Patch>,
}

struct Picture {
    model: Option<Model>,
    drawn: Option<Drawn>,
    place: wgpu::Buffer,
}

struct Drawn {
    view: View,
    paints: Vec<Paint>,
    texture: wgpu::TextureView,
    bind: wgpu::BindGroup,
    at: Instant,
    /// Microseconds it took, once known.
    cost: Arc<AtomicU64>,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GridUniform {
    color: [f32; 4],
    origin: [f32; 2],
    step: f32,
    radius: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct PlaceUniform {
    offset: [f32; 2],
    scale: f32,
    opacity: f32,
}

pub struct Stage {
    renderer: Renderer,
    pictures: [Picture; PARTS + 1],
    picture_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    dots: wgpu::RenderPipeline,
    lay: wgpu::RenderPipeline,
    grid: wgpu::Buffer,
    grid_bind: wgpu::BindGroup,
    /// For a picture that lies where it is.
    whole: wgpu::Buffer,
    quads: wgpu::RenderPipeline,
    window: wgpu::Buffer,
    letters: wgpu::Texture,
    quads_bind: wgpu::BindGroup,
    quad_buffer: wgpu::Buffer,
}

impl Stage {
    /// `output` is the format of what [`Stage::draw`] draws on.
    pub fn new(device: wgpu::Device, queue: wgpu::Queue, output: wgpu::TextureFormat) -> Stage {
        let uniform = |size: u64, visibility| wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: wgpu::BufferSize::new(size),
            },
            count: None,
        };
        let picture = |binding, filterable| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let layout = |label, entries: &[wgpu::BindGroupLayoutEntry]| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(label),
                entries,
            })
        };
        let both = wgpu::ShaderStages::VERTEX_FRAGMENT;
        let grid_layout = layout("grid", &[uniform(32, wgpu::ShaderStages::FRAGMENT)]);
        let picture_layout = layout(
            "picture",
            &[
                picture(0, true),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    ..uniform(16, wgpu::ShaderStages::FRAGMENT)
                },
            ],
        );
        let quad_layout = layout("quads", &[uniform(16, both), picture(1, false)]);

        let buffer = |label, size, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage: usage | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let grid = buffer("grid", 32, wgpu::BufferUsages::UNIFORM);
        let window = buffer("window", 16, wgpu::BufferUsages::UNIFORM);
        let whole = buffer("whole", 16, wgpu::BufferUsages::UNIFORM);
        let place = PlaceUniform { offset: [0.0; 2], scale: 1.0, opacity: 1.0 };
        queue.write_buffer(&whole, 0, bytemuck::bytes_of(&place));
        let letters = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("letters"),
            size: wgpu::Extent3d { width: ATLAS, height: ATLAS, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let grid_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("grid"),
            layout: &grid_layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: grid.as_entire_binding() }],
        });
        let quads_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("quads"),
            layout: &quad_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: window.as_entire_binding() },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(
                        &letters.create_view(&Default::default()),
                    ),
                },
            ],
        });

        let canvas = device.create_shader_module(wgpu::include_wgsl!("canvas.wgsl"));
        let shapes = device.create_shader_module(wgpu::include_wgsl!("quads.wgsl"));
        let pipeline = |label, module, entries: [&str; 2], groups: &[Option<&_>], buffers: &[_]| {
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: groups,
                immediate_size: 0,
            });
            let topology = if buffers.is_empty() {
                wgpu::PrimitiveTopology::TriangleList
            } else {
                wgpu::PrimitiveTopology::TriangleStrip
            };
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module,
                    entry_point: Some(entries[0]),
                    compilation_options: Default::default(),
                    buffers,
                },
                primitive: wgpu::PrimitiveState { topology, ..Default::default() },
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module,
                    entry_point: Some(entries[1]),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: output,
                        blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let dots = pipeline("dots", &canvas, ["everywhere", "dots"], &[Some(&grid_layout)], &[]);
        let groups = [Some(&grid_layout), Some(&picture_layout)];
        let lay = pipeline("lay", &canvas, ["everywhere", "lay"], &groups, &[]);
        let attributes = wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4,
            3 => Float32x4, 4 => Float32x4, 5 => Float32x4];
        let quads = pipeline(
            "quads",
            &shapes,
            ["vertex", "fragment"],
            &[Some(&quad_layout)],
            &[Some(wgpu::VertexBufferLayout {
                array_stride: size_of::<Quad>() as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &attributes,
            })],
        );
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("picture"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let quad_buffer =
            buffer("quads", 1024 * size_of::<Quad>() as u64, wgpu::BufferUsages::VERTEX);
        let pictures = std::array::from_fn(|_| Picture {
            model: None,
            drawn: None,
            place: buffer("place", 16, wgpu::BufferUsages::UNIFORM),
        });
        Stage {
            renderer: Renderer::new(device, queue, PICTURE),
            pictures,
            picture_layout,
            sampler,
            dots,
            lay,
            grid,
            grid_bind,
            whole,
            quads,
            window,
            letters,
            quads_bind,
            quad_buffer,
        }
    }

    pub fn device(&self) -> &wgpu::Device {
        &self.renderer.device
    }

    pub fn queue(&self) -> &wgpu::Queue {
        &self.renderer.queue
    }

    /// Gives a part new shapes, or none.
    pub fn set(&mut self, part: Part, scene: Option<&Scene>) {
        // Filled areas step back, so that the tracks and pads in them can be read.
        let strength = |item: &Item| match item.source {
            Source::Zone(_) | Source::FootprintZone { .. } => AREA,
            _ => 1.0,
        };
        let model = scene.map(|s| self.renderer.upload_with(s, strength));
        let picture = &mut self.pictures[part as usize];
        picture.model = model;
        picture.drawn = None;
    }

    /// Leaves some items out of a part, which are in order. `scene` is what it shows.
    pub fn hide(&mut self, part: Part, scene: &Scene, items: &[u32]) {
        let picture = &mut self.pictures[part as usize];
        if let Some(model) = &mut picture.model {
            model.hide(scene, items);
            picture.drawn = None;
        }
    }

    /// How long the board took to draw last time.
    pub fn board_cost(&self) -> Option<Duration> {
        let drawn = self.pictures[Part::Board as usize].drawn.as_ref()?;
        drawn.cost()
    }

    /// Draws a frame. Gives `true` if a part of it is only a moved picture, and another frame is
    /// needed to make it sharp.
    pub fn draw(&mut self, output: &wgpu::TextureView, frame: Frame) -> bool {
        // Lets finished work report how long it took.
        let _ = self.device().poll(wgpu::PollType::Poll);
        let mut blurred = false;
        let center = frame.view.center;
        let center = Pt {
            x: center.x.saturating_sub(frame.moved.x),
            y: center.y.saturating_sub(frame.moved.y),
        };
        // Thin lines stand out when they are a little wider than the others.
        let lit = View { thinnest: frame.view.thinnest * 1.35, ..frame.view };
        let moved = View { center, ..lit };
        for (i, (paints, opacity)) in frame.parts.iter().enumerate() {
            let view = [&frame.view, &frame.view, &moved, &lit][i];
            blurred |= self.update(i, view, paints, *opacity);
        }
        if let Some(s) = &frame.sample {
            let i = Part::Sample as usize;
            blurred |= self.update(i, &s.view, &s.paints, 1.0);
            let offset = s.corner.map(|v| -v);
            let place = PlaceUniform { offset, scale: 1.0, opacity: 1.0 };
            self.queue().write_buffer(&self.pictures[i].place, 0, bytemuck::bytes_of(&place));
        }
        self.upload(&frame);
        let space = frame.space.as_ref().map(|view| self.bind_picture(view, &self.whole));

        let mut encoder = self.device().create_command_encoder(&Default::default());
        {
            let [r, g, b, a] = frame.back.map(f64::from);
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("window"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: output,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color { r, g, b, a }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_bind_group(0, &self.grid_bind, &[]);
            if frame.grid.is_some() {
                pass.set_pipeline(&self.dots);
                pass.draw(0..3, 0..1);
            }
            pass.set_pipeline(&self.lay);
            if let Some(space) = &space {
                pass.set_bind_group(1, space, &[]);
                pass.draw(0..3, 0..1);
            }
            for (picture, (_, opacity)) in self.pictures.iter().zip(&frame.parts) {
                if let Some(drawn) = &picture.drawn
                    && *opacity > 0.0
                {
                    pass.set_bind_group(1, &drawn.bind, &[]);
                    pass.draw(0..3, 0..1);
                }
            }
            if !frame.quads.is_empty() {
                pass.set_pipeline(&self.quads);
                pass.set_bind_group(0, &self.quads_bind, &[]);
                pass.set_vertex_buffer(0, self.quad_buffer.slice(..));
                pass.draw(0..4, 0..frame.quads.len() as u32);
            }
            let sample = self.pictures[Part::Sample as usize].drawn.as_ref();
            if let Some(drawn) = sample.filter(|_| frame.sample.is_some()) {
                pass.set_pipeline(&self.lay);
                pass.set_bind_group(0, &self.grid_bind, &[]);
                pass.set_bind_group(1, &drawn.bind, &[]);
                pass.draw(0..3, 0..1);
            }
        }
        self.queue().submit([encoder.finish()]);
        blurred
    }

    fn bind_picture(&self, picture: &wgpu::TextureView, place: &wgpu::Buffer) -> wgpu::BindGroup {
        self.renderer.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("picture"),
            layout: &self.picture_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(picture),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry { binding: 2, resource: place.as_entire_binding() },
            ],
        })
    }

    /// Draws a part again if it changed. Gives `true` if it was put off.
    fn update(&mut self, i: usize, view: &View, paints: &[Paint], opacity: f32) -> bool {
        let picture = &mut self.pictures[i];
        let Some(model) = &picture.model else { return false };
        if opacity <= 0.0 {
            return false;
        }
        let same_size = |v: &View| (v.width, v.height) == (view.width, view.height);
        let mut late = false;
        let sharp = picture.drawn.as_ref().is_some_and(|d| {
            if d.view == *view && d.paints == paints {
                return true;
            }
            let movable = same_size(&d.view) && d.view.flipped == view.flipped;
            // While a slow drawing is not finished, or was made just now, its picture will do.
            late = movable
                && d.paints == paints
                && match d.cost() {
                    Some(cost) => cost > SLOW && d.at.elapsed() < cost * 3,
                    None => true,
                };
            late
        });
        if !sharp {
            let (texture, bind) = match picture.drawn.take() {
                Some(d) if same_size(&d.view) => (d.texture, d.bind),
                _ => {
                    let texture = new_picture(&self.renderer.device, view);
                    let bind = self.renderer.device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("picture"),
                        layout: &self.picture_layout,
                        entries: &[
                            wgpu::BindGroupEntry {
                                binding: 0,
                                resource: wgpu::BindingResource::TextureView(&texture),
                            },
                            wgpu::BindGroupEntry {
                                binding: 1,
                                resource: wgpu::BindingResource::Sampler(&self.sampler),
                            },
                            wgpu::BindGroupEntry {
                                binding: 2,
                                resource: picture.place.as_entire_binding(),
                            },
                        ],
                    });
                    (texture, bind)
                }
            };
            let mut encoder = self.renderer.device.create_command_encoder(&Default::default());
            self.renderer.draw(&mut encoder, &texture, model, view, [0.0; 4], paints);
            // Sent on its own, as the next part uses the renderer's buffers again.
            self.renderer.queue.submit([encoder.finish()]);
            let (at, cost) = (Instant::now(), Arc::new(AtomicU64::new(0)));
            let report = cost.clone();
            self.renderer.queue.on_submitted_work_done(move || {
                report.store((at.elapsed().as_micros() as u64).max(1), Ordering::Relaxed);
            });
            picture.drawn =
                Some(Drawn { view: *view, paints: paints.to_vec(), texture, bind, at, cost });
        }
        if let Some(d) = &picture.drawn {
            let place = place(&d.view, view, opacity);
            self.renderer.queue.write_buffer(&picture.place, 0, bytemuck::bytes_of(&place));
        }
        late
    }

    fn upload(&mut self, frame: &Frame) {
        let queue = &self.renderer.queue;
        if let Some(g) = frame.grid {
            let uniform =
                GridUniform { color: g.color, origin: g.origin, step: g.step, radius: g.radius };
            queue.write_buffer(&self.grid, 0, bytemuck::bytes_of(&uniform));
        }
        let size = [frame.view.width as f32, frame.view.height as f32, 0.0, 0.0];
        queue.write_buffer(&self.window, 0, bytemuck::cast_slice(&size));
        for p in &frame.patches {
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.letters,
                    mip_level: 0,
                    origin: wgpu::Origin3d { x: p.at[0], y: p.at[1], z: 0 },
                    aspect: wgpu::TextureAspect::All,
                },
                &p.pixels,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(p.size[0]),
                    rows_per_image: None,
                },
                wgpu::Extent3d { width: p.size[0], height: p.size[1], depth_or_array_layers: 1 },
            );
        }
        let bytes: &[u8] = bytemuck::cast_slice(frame.quads);
        if bytes.len() as u64 > self.quad_buffer.size() {
            self.quad_buffer = self.renderer.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("quads"),
                size: (bytes.len() as u64).next_power_of_two(),
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        queue.write_buffer(&self.quad_buffer, 0, bytes);
    }
}

impl Drawn {
    fn cost(&self) -> Option<Duration> {
        match self.cost.load(Ordering::Relaxed) {
            0 => None,
            us => Some(Duration::from_micros(us)),
        }
    }
}

/// Where the pixels of a picture made for one view go in another.
fn place(drawn: &View, now: &View, opacity: f32) -> PlaceUniform {
    let ratio = drawn.scale / now.scale;
    let side = if now.flipped { -1.0 } else { 1.0 };
    let half = [now.width as f64 / 2.0, now.height as f64 / 2.0];
    let moved = [
        (now.center.x as f64 - drawn.center.x as f64) * side,
        now.center.y as f64 - drawn.center.y as f64,
    ];
    let offset =
        std::array::from_fn(|i| (half[i] - half[i] * ratio + moved[i] * drawn.scale) as f32);
    PlaceUniform { offset, scale: ratio as f32, opacity }
}

fn new_picture(device: &wgpu::Device, view: &View) -> wgpu::TextureView {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("picture"),
        size: wgpu::Extent3d {
            width: view.width.max(1),
            height: view.height.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: PICTURE,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    texture.create_view(&Default::default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ecad_geom::{Rect, pt};

    #[test]
    fn a_moved_picture_shows_the_same_board_point() {
        for flipped in [false, true] {
            let view = |x, y, scale| View {
                center: pt(x, y),
                scale,
                flipped,
                ..View::fit(Rect::EMPTY, 1000, 600)
            };
            let (old, new) = (view(1_000_000, 2_000_000, 1e-4), view(1_300_000, 1_500_000, 3e-4));
            let side = if flipped { -1.0 } else { 1.0 };
            let pixel = |v: &View, p: [f64; 2]| {
                [
                    (p[0] - v.center.x as f64) * v.scale * side + 500.0,
                    (p[1] - v.center.y as f64) * v.scale + 300.0,
                ]
            };
            let place = place(&old, &new, 1.0);
            let point = [1_234_567.0, 1_876_543.0];
            let (from, to) = (pixel(&old, point), pixel(&new, point));
            for i in 0..2 {
                let p = to[i] * place.scale as f64 + place.offset[i] as f64;
                assert!((p - from[i]).abs() < 0.01, "{p} {}", from[i]);
            }
        }
    }
}
