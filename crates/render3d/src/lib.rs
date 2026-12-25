//! Draws a board and its parts in 3D with wgpu.
//!
//! The face of the board is one flat shape. Copper, mask, silkscreen and holes are first drawn as
//! coverage, as in 2D, and the face then puts them together for each pixel. So they are as sharp
//! as in 2D at any zoom, and nothing has to be cut into triangles first.
//!
//! While nothing moves, more pictures with other light directions are drawn and averaged, which
//! gives soft shadows and smooth edges.

mod camera;
mod light;
mod mesh;
mod pick;
mod pipes;
mod shot;

pub use camera::{Camera, Ray};
pub use glam;
pub use pick::{Hit, Picker};
pub use pipes::COLOR as FORMAT;

use bytemuck::{Pod, Zeroable};
use ecad_board::Layer;
use ecad_scene::{Scene, Source as Shown, Surface};
use ecad_solid::Material;
use ecad_space::{Place, Shelf, Source, Space};
use glam::{Mat4, Vec2, Vec3};
use light::{LIGHTS, Light};
use mesh::{Builder, Instance, Shape};
use pipes::{Bar, Layouts, Pipes, SAMPLES};
use std::collections::HashMap;
use std::mem::size_of;
use wgpu::util::DeviceExt;

/// Pictures that are averaged while nothing moves.
const ROUNDS: u32 = 24;
/// Width and height of the pictures that tell what lies in shadow.
const SHADOW_SIZE: u32 = 1024;
/// Distance between the matrices of lights in their buffer, as every device allows.
const LIGHT_STEP: u64 = 256;

/// What is shown.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Show {
    pub parts: bool,
    /// Parts marked as not to be fitted.
    pub left_out: bool,
    /// Boxes for parts whose models are missing.
    pub rooms: bool,
    pub copper: bool,
    pub mask: bool,
    pub silk: bool,
    pub paste: bool,
    /// Behind the board, in the middle and at the edges, as on screen.
    pub background: [[f32; 3]; 2],
    /// Marks what is chosen.
    pub accent: [f32; 3],
    /// Goes on with a better picture while nothing moves.
    pub refine: bool,
}

impl Default for Show {
    fn default() -> Show {
        Show {
            parts: true,
            left_out: true,
            rooms: true,
            copper: true,
            mask: true,
            silk: true,
            paste: false,
            background: [[0.165, 0.185, 0.215], [0.055, 0.067, 0.086]],
            accent: [0.30, 0.62, 1.0],
            refine: true,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuLight {
    place: Mat4,
    towards: [f32; 3],
    power: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Frame {
    clip: Mat4,
    eye: [f32; 3],
    grain: f32,
    size: [f32; 2],
    side: f32,
    half: f32,
    mask: [f32; 4],
    silk: [f32; 4],
    finish: [f32; 4],
    copper: [f32; 4],
    paste: [f32; 4],
    body: [f32; 4],
    accent: [f32; 4],
    /// The last number is the size of a pixel at a distance of 1.
    low: [f32; 4],
    high: [f32; 4],
    lights: [GpuLight; LIGHTS],
}

/// Bars and triangles that lie flat on the board.
#[derive(Default)]
struct Flat {
    bars: Option<(wgpu::Buffer, u32)>,
    areas: Option<(wgpu::Buffer, wgpu::Buffer, u32)>,
}

/// What one side of the board shows, by channel.
#[derive(Default)]
struct Side {
    layers: [Flat; 4],
    holes: [Flat; 4],
}

struct Board {
    sides: [Side; 2],
    face: Flat,
    /// The walls, and the same with both faces to throw shadows.
    walls: Option<Shape>,
    caster: Option<Shape>,
    look: ecad_space::Look,
    half: f32,
    bounds: [Vec3; 2],
}

/// All parts with the same model.
struct Group {
    source: Source,
    places: Vec<Stand>,
}

struct Stand {
    footprint: u32,
    is_left_out: bool,
    at: Instance,
}

struct Shadows {
    views: Vec<wgpu::TextureView>,
    scene: wgpu::BindGroup,
}

struct Targets {
    size: (u32, u32),
    samples: wgpu::TextureView,
    depth: wgpu::TextureView,
    layers: wgpu::TextureView,
    holes: wgpu::TextureView,
    layers_bind: wgpu::BindGroup,
    color: wgpu::TextureView,
    color_bind: wgpu::BindGroup,
    sum: wgpu::TextureView,
    sum_bind: wgpu::BindGroup,
    result: wgpu::TextureView,
}

pub struct Renderer {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    layouts: Layouts,
    pipes: Pipes,
    frame: wgpu::Buffer,
    frame_bind: wgpu::BindGroup,
    lights: wgpu::Buffer,
    lights_bind: wgpu::BindGroup,
    /// For the whole board, used while something moves, and for what is seen just now.
    shadows: [Shadows; 2],
    /// Whether the first of these is up to date.
    has_shadows: bool,
    instances: wgpu::Buffer,
    cube: Option<Shape>,
    targets: Option<Targets>,
    board: Option<Board>,
    shapes: HashMap<Source, Option<Shape>>,
    groups: Vec<Group>,
    rooms: Vec<Stand>,
    chosen: Vec<u32>,
    pointed: Option<u32>,
    last: Option<(Camera, (u32, u32), Show)>,
    /// How many pictures have been drawn since something changed.
    round: u32,
}

fn linear([r, g, b, a]: [f32; 4]) -> [f32; 4] {
    let one = |v: f32| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
    [one(r), one(g), one(b), a]
}

impl Renderer {
    pub fn new(device: wgpu::Device, queue: wgpu::Queue) -> Renderer {
        let layouts = Layouts::new(&device, size_of::<Frame>() as u64);
        let pipes = Pipes::new(&device, &layouts);
        let buffer = |label, size, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage: usage | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let frame = buffer("frame", size_of::<Frame>() as u64, wgpu::BufferUsages::UNIFORM);
        let lights = buffer("lights", LIGHT_STEP * LIGHTS as u64, wgpu::BufferUsages::UNIFORM);
        let instances = buffer("instances", 1024, wgpu::BufferUsages::VERTEX);
        let bind = |layout, resource| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout,
                entries: &[wgpu::BindGroupEntry { binding: 0, resource }],
            })
        };
        let frame_bind = bind(&layouts.frame, frame.as_entire_binding());
        let one =
            wgpu::BufferBinding { buffer: &lights, offset: 0, size: wgpu::BufferSize::new(64) };
        let lights_bind = bind(&layouts.light, wgpu::BindingResource::Buffer(one));
        let compare = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("shadows"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            compare: Some(wgpu::CompareFunction::LessEqual),
            ..Default::default()
        });
        let shadows = [(); 2].map(|()| {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("shadows"),
                size: wgpu::Extent3d {
                    width: SHADOW_SIZE,
                    height: SHADOW_SIZE,
                    depth_or_array_layers: LIGHTS as u32,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: pipes::SHADOW,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            });
            let layer = |i| {
                texture.create_view(&wgpu::TextureViewDescriptor {
                    dimension: Some(wgpu::TextureViewDimension::D2),
                    base_array_layer: i,
                    array_layer_count: Some(1),
                    ..Default::default()
                })
            };
            let all = texture.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2Array),
                ..Default::default()
            });
            let scene = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("scene"),
                layout: &layouts.scene,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: frame.as_entire_binding() },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&all),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(&compare),
                    },
                ],
            });
            Shadows { views: (0..LIGHTS as u32).map(layer).collect(), scene }
        });
        let mut cube = Builder::default();
        let glass =
            Material { color: [0.62, 0.68, 0.76], opacity: 0.38, metal: false, roughness: 0.6 };
        cube.mesh(&mesh::cube(), &glass);
        Renderer {
            cube: cube.finish(&device),
            layouts,
            pipes,
            frame,
            frame_bind,
            lights,
            lights_bind,
            shadows,
            has_shadows: false,
            instances,
            targets: None,
            board: None,
            shapes: HashMap::new(),
            groups: Vec::new(),
            rooms: Vec::new(),
            chosen: Vec::new(),
            pointed: None,
            last: None,
            round: 0,
            device,
            queue,
        }
    }

    fn vertex_buffer(&self, contents: &[u8], usage: wgpu::BufferUsages) -> wgpu::Buffer {
        let what = wgpu::util::BufferInitDescriptor { label: Some("board"), contents, usage };
        self.device.create_buffer_init(&what)
    }

    fn flat(&self, bars: &[Bar], points: &[[f32; 2]], indices: &[u32]) -> Flat {
        let (vertex, index) = (wgpu::BufferUsages::VERTEX, wgpu::BufferUsages::INDEX);
        Flat {
            bars: (!bars.is_empty()).then(|| {
                (self.vertex_buffer(bytemuck::cast_slice(bars), vertex), bars.len() as u32)
            }),
            areas: (!indices.is_empty()).then(|| {
                let points = self.vertex_buffer(bytemuck::cast_slice(points), vertex);
                let count = indices.len() as u32;
                (points, self.vertex_buffer(bytemuck::cast_slice(indices), index), count)
            }),
        }
    }

    /// What a layer of the scene shows, or only the items that `wanted` picks.
    fn sheet(
        &self,
        scene: &Scene,
        space: &Space,
        layer: Layer,
        wanted: Option<&dyn Fn(u32) -> bool>,
    ) -> Flat {
        let Some(s) = scene.sheet(Surface::Layer(layer)) else { return Flat::default() };
        let is_wanted = |item: u32| wanted.is_none_or(|w| w(item));
        let at = |[x, y]: [i32; 2]| space.at(ecad_geom::Pt { x, y });
        let mm = |v: f32| v * 1e-6;
        let bars: Vec<Bar> = s
            .bars
            .iter()
            .filter(|b| is_wanted(b.item))
            .map(|b| Bar {
                center: at(b.center),
                along: [mm(b.along[0]), -mm(b.along[1])],
                across_radius: [mm(b.across), mm(b.radius)],
            })
            .collect();
        if wanted.is_none() {
            let points: Vec<_> = s.vertices.iter().map(|v| at(v.at)).collect();
            return self.flat(&bars, &points, &s.indices);
        }
        let picked: Vec<u32> = s
            .indices
            .as_chunks::<3>()
            .0
            .iter()
            .filter(|t| is_wanted(s.vertices[t[0] as usize].item))
            .flatten()
            .copied()
            .collect();
        let points: Vec<_> = picked.iter().map(|i| at(s.vertices[*i as usize].at)).collect();
        let indices: Vec<u32> = (0..picked.len() as u32).collect();
        self.flat(&bars, &points, &indices)
    }

    /// Takes in a board, or the same one after a change.
    pub fn set_board(&mut self, scene: &Scene, space: &Space) {
        let hole = |h: &ecad_space::Hole| Bar {
            center: h.middle,
            along: h.along,
            across_radius: [h.radius; 2],
        };
        let sides = [
            (0, [Layer::F_CU, Layer::F_MASK, Layer::F_SILK, Layer::F_PASTE]),
            (1, [Layer::B_CU, Layer::B_MASK, Layer::B_SILK, Layer::B_PASTE]),
        ];
        let sides = sides.map(|(side, layers)| {
            let holes = |plated: bool| {
                let picked =
                    space.body.holes.iter().filter(|h| h.opens[side] && h.plated == plated);
                self.flat(&picked.map(hole).collect::<Vec<_>>(), &[], &[])
            };
            Side {
                layers: layers.map(|l| self.sheet(scene, space, l, None)),
                holes: [holes(true), holes(false), Flat::default(), Flat::default()],
            }
        });
        let body = &space.body;
        let half = body.thickness / 2.0;
        let paint = |[r, g, b, _]: [f32; 4], metal, roughness| Material {
            color: [r, g, b],
            opacity: 1.0,
            metal,
            roughness,
        };
        let look = space.look;
        let (bare, plated) = (paint(look.body, false, 0.8), paint(look.finish, true, 0.35));
        let walls = |faces: bool| {
            let mut out = Builder::default();
            out.mesh(&body.walls, &bare);
            out.mesh(&body.plating, &plated);
            for z in [half, -half].into_iter().filter(|_| faces) {
                let points: Vec<_> = body.face.points.iter().map(|p| [p[0], p[1], z]).collect();
                let normals = vec![[0.0, 0.0, z.signum()]; points.len()];
                out.add(&points, &normals, &body.face.triangles, &bare);
            }
            out.finish(&self.device)
        };
        let [min, max] = body.bounds;
        self.board = Some(Board {
            face: self.flat(&[], &body.face.points, body.face.triangles.as_flattened()),
            walls: walls(false),
            caster: walls(true),
            sides,
            look,
            half,
            bounds: [Vec3::new(min[0], min[1], -half), Vec3::new(max[0], max[1], half)],
        });
        self.light_up(scene, space);
        self.has_shadows = false;
        self.round = 0;
    }

    /// Takes in where the parts stand, and the models that are there by now.
    pub fn set_parts(&mut self, space: &Space, shelf: &Shelf) {
        self.groups.clear();
        self.rooms.clear();
        let mut known: HashMap<&Source, usize> = HashMap::new();
        // A footprint with several models needs a box only if none of them is there.
        let mut boxed: Vec<&ecad_space::Part> = Vec::new();
        let mut full: Vec<bool> = Vec::new();
        for p in &space.parts {
            if full.len() <= p.footprint as usize {
                full.resize(p.footprint as usize + 1, false);
            }
            let model = p.source.as_ref().map(|s| (s, shelf.get(s)));
            match model {
                Some((source, Some(Some(solid)))) => {
                    if !self.shapes.contains_key(source) {
                        let shape = Builder::solid(solid).finish(&self.device);
                        self.shapes.insert(source.clone(), shape);
                    }
                    full[p.footprint as usize] = true;
                    let mut at = Instance::new(&p.place);
                    at.opacity = p.opacity;
                    let stand = Stand { footprint: p.footprint, is_left_out: p.is_left_out, at };
                    let i = *known.entry(source).or_insert_with(|| {
                        self.groups.push(Group { source: source.clone(), places: Vec::new() });
                        self.groups.len() - 1
                    });
                    self.groups[i].places.push(stand);
                }
                // Still being read.
                Some((_, None)) => {}
                _ => boxed.push(p),
            }
        }
        let mut last = None;
        for p in boxed {
            if full[p.footprint as usize] || last.replace(p.footprint) == Some(p.footprint) {
                continue;
            }
            let (min, max) = (p.room.min, p.room.max);
            let size = std::array::from_fn(|i| max[i] - min[i]);
            let place = p.room.place.after(&Place::shift(min)).after(&Place::scale(size));
            self.rooms.push(Stand {
                footprint: p.footprint,
                is_left_out: p.is_left_out,
                at: Instance::new(&place),
            });
        }
        self.has_shadows = false;
        self.round = 0;
    }

    /// Lights up the footprints that are chosen, and the one that is pointed at a little less.
    pub fn choose(&mut self, scene: &Scene, space: &Space, chosen: &[u32], pointed: Option<u32>) {
        if self.chosen != chosen {
            self.chosen = chosen.to_vec();
            self.light_up(scene, space);
            self.round = 0;
        }
        if self.pointed != pointed {
            self.pointed = pointed;
            self.round = 0;
        }
    }

    /// The copper of what is chosen.
    fn light_up(&mut self, scene: &Scene, space: &Space) {
        let wanted = |item: u32| match scene.items.get(item as usize).map(|i| i.source) {
            Some(Shown::Pad { footprint, .. }) => self.chosen.contains(&footprint),
            _ => false,
        };
        let lit = [Layer::F_CU, Layer::B_CU].map(|l| {
            if self.chosen.is_empty() {
                Flat::default()
            } else {
                self.sheet(scene, space, l, Some(&wanted))
            }
        });
        if let Some(b) = &mut self.board {
            for (side, lit) in b.sides.iter_mut().zip(lit) {
                side.holes[2] = lit;
            }
        }
    }

    /// Everything there is, to look at all of it.
    pub fn bounds(&self) -> [Vec3; 2] {
        let Some(b) = &self.board else { return [Vec3::splat(-10.0), Vec3::splat(10.0)] };
        let mut out = b.bounds;
        for g in &self.groups {
            let Some(Some(shape)) = self.shapes.get(&g.source) else { continue };
            for s in &g.places {
                let [min, max] = shape.bounds;
                for i in 0..8 {
                    let pick = |bit: usize| if i >> bit & 1 == 0 { min[bit] } else { max[bit] };
                    let p = s.at.point(Vec3::new(pick(0), pick(1), pick(2)));
                    out = [out[0].min(p), out[1].max(p)];
                }
            }
        }
        out
    }

    /// The finished picture, in the format [`FORMAT`].
    pub fn picture(&self) -> Option<&wgpu::TextureView> {
        let t = self.targets.as_ref()?;
        Some(if self.round > 1 { &t.result } else { &t.color })
    }

    /// Draws a picture, or makes the last one better if nothing has changed. Tells whether it
    /// would get better still. Only one picture may be drawn between two submissions.
    pub fn draw(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        camera: &Camera,
        size: (u32, u32),
        show: &Show,
    ) -> bool {
        let size = (size.0.max(1), size.1.max(1));
        // Whether to go on makes no other picture.
        let now = (*camera, size, Show { refine: true, ..*show });
        if self.last != Some(now) {
            self.last = Some(now);
            self.round = 0;
        }
        let rounds = if show.refine { ROUNDS + 1 } else { 1 };
        if self.round >= rounds {
            return false;
        }
        if self.targets.as_ref().is_none_or(|t| t.size != size) {
            self.targets = Some(self.new_targets(size));
        }
        let round = self.round;
        self.round += 1;
        let all = self.bounds();
        let pixels = Vec2::new(size.0 as f32, size.1 as f32);
        // The first picture uses shadows that are kept, all others have their own.
        let own = (round > 0) as usize;
        let seen = if own == 0 { all } else { seen(camera, pixels, all) };
        let lights = light::dome(round);
        let places = lights.map(|l| light::place(l.towards, seen, all));
        let shift = if round > 0 {
            let part = |k: f32| (round as f32 * k).fract() - 0.5;
            Vec2::new(part(0.754_877_7), part(0.569_840_3))
        } else {
            Vec2::ZERO
        };
        self.write_frame(camera, pixels, shift, show, &lights, &places);

        let visible = |s: &Stand| show.left_out || !s.is_left_out;
        // Instances for the shadows, for the picture and of the boxes.
        let mut instances = vec![Instance::new(&Place::default())];
        let mut casting = Vec::new();
        let mut drawn = Vec::new();
        let needs_shadows = own == 1 || !self.has_shadows;
        if show.parts {
            let view = Sight::new(camera, pixels);
            for g in &self.groups {
                let Some(Some(shape)) = self.shapes.get(&g.source) else { continue };
                let first = instances.len() as u32;
                if needs_shadows {
                    let solid = g.places.iter().filter(|s| visible(s) && s.at.opacity > 0.5);
                    instances.extend(solid.map(|s| s.at));
                }
                let next = instances.len() as u32;
                casting.push((shape, first..next));
                for s in g.places.iter().filter(|s| visible(s)) {
                    let (middle, radius) =
                        (s.at.point(shape.middle), shape.radius * s.at.stretch());
                    if view.sees(middle, radius) {
                        instances.push(Instance { glow: self.glow(s.footprint), ..s.at });
                    }
                }
                drawn.push((shape, next..instances.len() as u32));
            }
        }
        let first = instances.len() as u32;
        if show.parts && show.rooms {
            let boxes = self.rooms.iter().filter(|s| visible(s));
            instances.extend(boxes.map(|s| Instance { glow: self.glow(s.footprint), ..s.at }));
        }
        let rooms = first..instances.len() as u32;
        let bytes: &[u8] = bytemuck::cast_slice(&instances);
        if self.instances.size() < bytes.len() as u64 {
            self.instances = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("instances"),
                size: (bytes.len() as u64).next_power_of_two(),
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        self.queue.write_buffer(&self.instances, 0, bytes);

        let Some(t) = &self.targets else { return false };
        let bind = &self.shadows[own].scene;
        if needs_shadows {
            for (i, view) in self.shadows[own].views.iter().enumerate() {
                let mut p = begin(encoder, "shadow", None, Some((view, 1.0, true)));
                p.set_pipeline(&self.pipes.shadow);
                p.set_bind_group(0, &self.lights_bind, &[(i as u64 * LIGHT_STEP) as u32]);
                p.set_vertex_buffer(1, self.instances.slice(..));
                if let Some(s) = self.board.as_ref().and_then(|b| b.caster.as_ref()) {
                    put(&mut p, s, 0..s.solid, 0..1);
                }
                for (shape, range) in &casting {
                    put(&mut p, shape, 0..shape.solid, range.clone());
                }
            }
            self.has_shadows |= own == 0;
        }

        let side = self.side(camera);
        let nothing = wgpu::Color::TRANSPARENT;
        if let Some((b, side)) = self.board.as_ref().zip(side) {
            let side = &b.sides[side];
            let shown = [show.copper, show.mask, show.silk, show.paste];
            for (label, target, flats, shown) in [
                ("layers", &t.layers, &side.layers, shown),
                ("holes", &t.holes, &side.holes, [true; 4]),
            ] {
                let mut p =
                    begin(encoder, label, Some((&t.samples, Some(target), Some(nothing))), None);
                p.set_bind_group(0, &self.frame_bind, &[]);
                for (i, flat) in flats.iter().enumerate().filter(|(i, _)| shown[*i]) {
                    if let Some((points, indices, count)) = &flat.areas {
                        p.set_pipeline(&self.pipes.areas[i]);
                        p.set_vertex_buffer(0, points.slice(..));
                        p.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint32);
                        p.draw_indexed(0..*count, 0, 0..1);
                    }
                    if let Some((bars, count)) = &flat.bars {
                        p.set_pipeline(&self.pipes.bars[i]);
                        p.set_vertex_buffer(0, bars.slice(..));
                        p.draw(0..4, 0..*count);
                    }
                }
            }
        }

        {
            let color = Some((&t.samples, Some(&t.color), Some(nothing)));
            let mut p = begin(encoder, "board", color, Some((&t.depth, 0.0, false)));
            p.set_bind_group(0, bind, &[]);
            p.set_pipeline(&self.pipes.backdrop);
            p.draw(0..3, 0..1);
            p.set_vertex_buffer(1, self.instances.slice(..));
            p.set_pipeline(&self.pipes.solid);
            for (shape, range) in &drawn {
                put(&mut p, shape, 0..shape.solid, range.clone());
            }
            if let Some(b) = &self.board {
                if let Some(walls) = &b.walls {
                    put(&mut p, walls, 0..walls.solid, 0..1);
                }
                if let Some((points, indices, count)) =
                    b.face.areas.as_ref().filter(|_| side.is_some())
                {
                    p.set_pipeline(&self.pipes.face);
                    p.set_bind_group(1, &t.layers_bind, &[]);
                    p.set_vertex_buffer(0, points.slice(..));
                    p.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint32);
                    p.draw_indexed(0..*count, 0, 0..1);
                }
            }
            p.set_pipeline(&self.pipes.clear);
            for (shape, range) in &drawn {
                put(&mut p, shape, shape.solid..shape.solid + shape.clear, range.clone());
            }
            if let Some(cube) = &self.cube {
                p.set_pipeline(&self.pipes.room);
                put(&mut p, cube, 0..cube.clear, rooms);
            }
        }

        if round > 0 {
            {
                let start = (round == 1).then_some(nothing);
                let mut p = begin(encoder, "add", Some((&t.sum, None, start)), None);
                let share = 1.0 / round as f64;
                p.set_blend_constant(wgpu::Color { r: share, g: share, b: share, a: share });
                p.set_pipeline(&self.pipes.add);
                p.set_bind_group(0, &t.color_bind, &[]);
                p.draw(0..3, 0..1);
            }
            let mut p = begin(encoder, "lay", Some((&t.result, None, Some(nothing))), None);
            p.set_pipeline(&self.pipes.lay);
            p.set_bind_group(0, &t.sum_bind, &[]);
            p.draw(0..3, 0..1);
        }
        self.round < rounds
    }

    fn glow(&self, footprint: u32) -> f32 {
        let chosen = self.chosen.contains(&footprint) as u8 as f32;
        let pointed = (self.pointed == Some(footprint)) as u8 as f32;
        (chosen + 0.4 * pointed).min(1.0)
    }

    /// Which face is seen. `None` if the camera looks along the board.
    fn side(&self, camera: &Camera) -> Option<usize> {
        let half = self.board.as_ref()?.half;
        let z = camera.eye().z;
        (z.abs() > half).then_some((z < 0.0) as usize)
    }

    fn write_frame(
        &self,
        camera: &Camera,
        size: Vec2,
        shift: Vec2,
        show: &Show,
        lights: &[Light; LIGHTS],
        places: &[(Mat4, f32); LIGHTS],
    ) {
        let mut out = Frame::zeroed();
        out.clip = camera.clip(size, shift);
        out.eye = camera.eye().to_array();
        out.size = size.to_array();
        out.side = 1.0;
        let widest = places.iter().map(|p| p.1).fold(0.0, f32::max);
        out.grain = widest / SHADOW_SIZE as f32;
        if let Some(b) = &self.board {
            let back = self.side(camera).unwrap_or(0);
            out.side = if back == 1 { -1.0 } else { 1.0 };
            out.half = b.half;
            out.mask = linear(b.look.mask[back]);
            if !show.mask || !b.look.has_mask[back] {
                out.mask[3] = 0.0;
            }
            out.silk = linear(b.look.silk[back]);
            out.finish = linear(b.look.finish);
            out.copper = linear(b.look.copper);
            out.paste = linear(b.look.paste);
            out.body = linear(b.look.body);
        }
        let color = |[r, g, b]: [f32; 3]| [r, g, b, 1.0];
        out.accent = linear(color(show.accent));
        // These two stay as they are on screen.
        (out.high, out.low) = (color(show.background[0]), color(show.background[1]));
        out.low[3] = camera.pixel(size);
        let mut matrices = vec![0u8; LIGHT_STEP as usize * LIGHTS];
        for i in 0..LIGHTS {
            let (l, place) = (&lights[i], places[i].0);
            out.lights[i] = GpuLight { place, towards: l.towards.to_array(), power: l.power };
            let at = i * LIGHT_STEP as usize;
            matrices[at..at + 64].copy_from_slice(bytemuck::bytes_of(&place));
        }
        self.queue.write_buffer(&self.frame, 0, bytemuck::bytes_of(&out));
        self.queue.write_buffer(&self.lights, 0, &matrices);
    }

    fn new_targets(&self, size: (u32, u32)) -> Targets {
        let attachment = wgpu::TextureUsages::RENDER_ATTACHMENT;
        let read = attachment | wgpu::TextureUsages::TEXTURE_BINDING;
        let texture = |label, format, sample_count, usage| {
            let texture = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
                texture_binding_view_dimension: None,
            });
            texture.create_view(&Default::default())
        };
        let copy = read | wgpu::TextureUsages::COPY_SRC;
        let samples = texture("samples", pipes::COLOR, SAMPLES, attachment);
        let depth = texture("depth", pipes::DEPTH, SAMPLES, attachment);
        let layers = texture("layers", pipes::COLOR, 1, read);
        let holes = texture("holes", pipes::COLOR, 1, read);
        let color = texture("color", pipes::COLOR, 1, copy);
        let sum = texture("sum", pipes::SUM, 1, read);
        let result = texture("result", pipes::COLOR, 1, copy);
        let bind = |layout, views: &[&wgpu::TextureView]| {
            let entries: Vec<_> = (0..)
                .zip(views)
                .map(|(binding, view)| wgpu::BindGroupEntry {
                    binding,
                    resource: wgpu::BindingResource::TextureView(view),
                })
                .collect();
            let what = wgpu::BindGroupDescriptor { label: None, layout, entries: &entries };
            self.device.create_bind_group(&what)
        };
        Targets {
            size,
            layers_bind: bind(&self.layouts.layers, &[&layers, &holes]),
            color_bind: bind(&self.layouts.picture, &[&color]),
            sum_bind: bind(&self.layouts.picture, &[&sum]),
            samples,
            depth,
            layers,
            holes,
            color,
            sum,
            result,
        }
    }
}

/// Draws some of a shape's triangles at some places.
fn put(
    pass: &mut wgpu::RenderPass,
    shape: &Shape,
    indices: std::ops::Range<u32>,
    places: std::ops::Range<u32>,
) {
    if indices.is_empty() || places.is_empty() {
        return;
    }
    pass.set_vertex_buffer(0, shape.vertices.slice(..));
    pass.set_index_buffer(shape.indices.slice(..), wgpu::IndexFormat::Uint32);
    pass.draw_indexed(indices, 0, places);
}

type Paint<'a> = (&'a wgpu::TextureView, Option<&'a wgpu::TextureView>, Option<wgpu::Color>);

/// `color` gives where to draw, where to put the mean of all samples, and what is there before.
/// `depth` gives the same for depths, and whether they are needed later.
fn begin(
    encoder: &mut wgpu::CommandEncoder,
    label: &str,
    color: Option<Paint>,
    depth: Option<(&wgpu::TextureView, f32, bool)>,
) -> wgpu::RenderPass<'static> {
    let color = color.map(|(view, resolve_target, clear)| wgpu::RenderPassColorAttachment {
        view,
        depth_slice: None,
        resolve_target,
        ops: wgpu::Operations {
            load: clear.map_or(wgpu::LoadOp::Load, wgpu::LoadOp::Clear),
            store: match resolve_target {
                Some(_) => wgpu::StoreOp::Discard,
                None => wgpu::StoreOp::Store,
            },
        },
    });
    let depth = depth.map(|(view, clear, keep)| wgpu::RenderPassDepthStencilAttachment {
        view,
        depth_ops: Some(wgpu::Operations {
            load: wgpu::LoadOp::Clear(clear),
            store: if keep { wgpu::StoreOp::Store } else { wgpu::StoreOp::Discard },
        }),
        stencil_ops: None,
    });
    let attachments = [color];
    encoder
        .begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some(label),
            color_attachments: if attachments[0].is_some() { &attachments } else { &[] },
            depth_stencil_attachment: depth,
            ..Default::default()
        })
        .forget_lifetime()
}

/// The part of the space that is in the picture, on the safe side.
fn seen(camera: &Camera, size: Vec2, all: [Vec3; 2]) -> [Vec3; 2] {
    let mut out = [Vec3::INFINITY, Vec3::NEG_INFINITY];
    for corner in [Vec2::ZERO, Vec2::X, Vec2::Y, Vec2::ONE] {
        let ray = camera.ray(corner * size, size);
        for z in [all[0].z, all[1].z] {
            let along = (z - ray.from.z) / ray.way.z;
            // The horizon is in the picture.
            if along.is_nan() || along <= 0.0 || along > 50.0 * camera.distance.max(1.0) * 1e2 {
                return all;
            }
            let p = ray.from + ray.way * along;
            out = [out[0].min(p), out[1].max(p)];
        }
    }
    let (min, max) = (out[0].max(all[0]), out[1].min(all[1]));
    if min.x < max.x && min.y < max.y {
        [Vec3::new(min.x, min.y, all[0].z), Vec3::new(max.x, max.y, all[1].z)]
    } else {
        all
    }
}

/// Tells what is in the picture and large enough to matter.
struct Sight {
    camera: Camera,
    eye: Vec3,
    /// The slopes of the picture's edges, and how much longer a slanted way is.
    slope: Vec2,
    slant: Vec2,
    pixel: f32,
}

impl Sight {
    fn new(camera: &Camera, size: Vec2) -> Sight {
        let edge = camera.pixel(size) * size / 2.0;
        Sight {
            camera: *camera,
            eye: camera.target + camera.axes().z_axis * camera.distance,
            slope: edge,
            slant: (Vec2::ONE + edge * edge).map(f32::sqrt),
            pixel: camera.pixel(size),
        }
    }

    fn sees(&self, middle: Vec3, radius: f32) -> bool {
        let p = self.camera.axes().transpose() * (middle - self.eye);
        let aside = Vec2::new(p.x.abs(), p.y.abs());
        if self.camera.is_flat {
            return (aside - radius).cmplt(self.slope).all() && radius > 0.4 * self.pixel;
        }
        let depth = -p.z;
        let in_sight = (aside - self.slant * radius).cmplt(self.slope * depth.max(0.0)).all();
        depth > -radius && in_sight && radius > 0.4 * self.pixel * depth
    }
}
