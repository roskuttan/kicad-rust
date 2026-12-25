//! The steps a picture is drawn in, as the graphics card wants them described.

use crate::mesh::{Instance, Vertex};
use std::mem::{offset_of, size_of};
use wgpu::{BufferBindingType, ShaderStages, TextureFormat, VertexFormat};

pub const SAMPLES: u32 = 4;
/// Of finished pictures and of coverage.
pub const COLOR: TextureFormat = TextureFormat::Rgba8Unorm;
pub const DEPTH: TextureFormat = TextureFormat::Depth32Float;
pub const SHADOW: TextureFormat = TextureFormat::Depth16Unorm;
/// Of the mean of many pictures.
pub const SUM: TextureFormat = TextureFormat::Rgba16Float;

pub struct Layouts {
    /// The frame's numbers.
    pub frame: wgpu::BindGroupLayout,
    /// These and the shadows.
    pub scene: wgpu::BindGroupLayout,
    /// The two pictures with coverage.
    pub layers: wgpu::BindGroupLayout,
    /// One picture.
    pub picture: wgpu::BindGroupLayout,
    /// Which light a shadow is drawn for.
    pub light: wgpu::BindGroupLayout,
}

pub struct Pipes {
    /// For each of the four channels.
    pub bars: [wgpu::RenderPipeline; 4],
    pub areas: [wgpu::RenderPipeline; 4],
    pub shadow: wgpu::RenderPipeline,
    pub backdrop: wgpu::RenderPipeline,
    pub face: wgpu::RenderPipeline,
    pub solid: wgpu::RenderPipeline,
    pub clear: wgpu::RenderPipeline,
    pub room: wgpu::RenderPipeline,
    pub add: wgpu::RenderPipeline,
    pub lay: wgpu::RenderPipeline,
}

/// A bar on the board. The same as [`ecad_scene::Bar`] in millimetres.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Bar {
    pub center: [f32; 2],
    pub along: [f32; 2],
    pub across_radius: [f32; 2],
}

impl Layouts {
    pub fn new(device: &wgpu::Device, frame: u64) -> Layouts {
        let uniform = |size, dynamic| wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: BufferBindingType::Uniform,
                has_dynamic_offset: dynamic,
                min_binding_size: wgpu::BufferSize::new(size),
            },
            count: None,
        };
        let texture = |binding, sample_type, view_dimension| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture { sample_type, view_dimension, multisampled: false },
            count: None,
        };
        let flat = |binding| {
            let plain = wgpu::TextureSampleType::Float { filterable: false };
            texture(binding, plain, wgpu::TextureViewDimension::D2)
        };
        let comparer = wgpu::BindGroupLayoutEntry {
            binding: 2,
            visibility: ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
            count: None,
        };
        let layout = |label, entries: &[_]| {
            let what = wgpu::BindGroupLayoutDescriptor { label: Some(label), entries };
            device.create_bind_group_layout(&what)
        };
        let shadows =
            texture(1, wgpu::TextureSampleType::Depth, wgpu::TextureViewDimension::D2Array);
        Layouts {
            frame: layout("frame", &[uniform(frame, false)]),
            scene: layout("scene", &[uniform(frame, false), shadows, comparer]),
            layers: layout("layers", &[flat(0), flat(1)]),
            picture: layout("picture", &[flat(0)]),
            light: layout("light", &[uniform(64, true)]),
        }
    }
}

struct Step<'a> {
    module: &'a wgpu::ShaderModule,
    entries: [&'a str; 2],
    groups: &'a [Option<&'a wgpu::BindGroupLayout>],
    buffers: &'a [Option<wgpu::VertexBufferLayout<'a>>],
    topology: wgpu::PrimitiveTopology,
    target: Option<wgpu::ColorTargetState>,
    depth: Option<wgpu::DepthStencilState>,
    samples: u32,
    /// How solid the colour is tells how many samples it covers.
    fades: bool,
    cull: Option<wgpu::Face>,
}

impl Pipes {
    pub fn new(device: &wgpu::Device, l: &Layouts) -> Pipes {
        let module = |label, text: &str| {
            device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(label),
                source: wgpu::ShaderSource::Wgsl(text.into()),
            })
        };
        const LIT: &str = concat!(include_str!("common.wgsl"), include_str!("shade.wgsl"));
        let cover =
            module("cover", concat!(include_str!("common.wgsl"), include_str!("cover.wgsl")));
        let solid = module("solid", &format!("{LIT}{}", include_str!("solid.wgsl")));
        let face = module("face", &format!("{LIT}{}", include_str!("face.wgsl")));
        let backdrop = module("backdrop", &format!("{LIT}{}", include_str!("backdrop.wgsl")));
        let shadow = module("shadow", include_str!("shadow.wgsl"));
        let lay = module("lay", include_str!("lay.wgsl"));

        let pipeline = |label, s: Step| {
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: s.groups,
                immediate_size: 0,
            });
            let targets = [s.target];
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: s.module,
                    entry_point: Some(s.entries[0]),
                    compilation_options: Default::default(),
                    buffers: s.buffers,
                },
                primitive: wgpu::PrimitiveState {
                    topology: s.topology,
                    cull_mode: s.cull,
                    ..Default::default()
                },
                depth_stencil: s.depth,
                multisample: wgpu::MultisampleState {
                    count: s.samples,
                    alpha_to_coverage_enabled: s.fades,
                    ..Default::default()
                },
                fragment: targets[0].is_some().then_some(wgpu::FragmentState {
                    module: s.module,
                    entry_point: Some(s.entries[1]),
                    compilation_options: Default::default(),
                    targets: &targets,
                }),
                multiview_mask: None,
                cache: None,
            })
        };

        let bar = wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Float32x2];
        let bar = Some(wgpu::VertexBufferLayout {
            array_stride: size_of::<Bar>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &bar,
        });
        let flat = wgpu::vertex_attr_array![0 => Float32x2];
        let flat = Some(wgpu::VertexBufferLayout {
            array_stride: 8,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &flat,
        });
        let attribute = |shader_location, offset: usize, format| wgpu::VertexAttribute {
            format,
            offset: offset as u64,
            shader_location,
        };
        let vertex = [
            attribute(0, offset_of!(Vertex, at), VertexFormat::Float32x3),
            attribute(1, offset_of!(Vertex, normal), VertexFormat::Snorm16x4),
            attribute(2, offset_of!(Vertex, color), VertexFormat::Unorm8x4),
        ];
        let rows = offset_of!(Instance, rows);
        let instance = [
            attribute(3, rows, VertexFormat::Float32x4),
            attribute(4, rows + 16, VertexFormat::Float32x4),
            attribute(5, rows + 32, VertexFormat::Float32x4),
            attribute(6, offset_of!(Instance, opacity), VertexFormat::Float32x2),
        ];
        let placed = |attributes| {
            Some(wgpu::VertexBufferLayout {
                array_stride: size_of::<Instance>() as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes,
            })
        };
        let corners = |attributes| {
            Some(wgpu::VertexBufferLayout {
                array_stride: size_of::<Vertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes,
            })
        };

        let most = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Max,
        };
        let color =
            |format, blend, write_mask| Some(wgpu::ColorTargetState { format, blend, write_mask });
        let all = wgpu::ColorWrites::ALL;
        let triangles = wgpu::PrimitiveTopology::TriangleList;
        let strip = wgpu::PrimitiveTopology::TriangleStrip;
        let channels = [
            wgpu::ColorWrites::RED,
            wgpu::ColorWrites::GREEN,
            wgpu::ColorWrites::BLUE,
            wgpu::ColorWrites::ALPHA,
        ];
        let covering = |is_bar: bool| {
            channels.map(|channel| {
                pipeline(
                    "cover",
                    Step {
                        module: &cover,
                        entries: if is_bar {
                            ["bar_vertex", "bar_fragment"]
                        } else {
                            ["area_vertex", "area_fragment"]
                        },
                        groups: &[Some(&l.frame)],
                        buffers: &[if is_bar { bar.clone() } else { flat.clone() }],
                        topology: if is_bar { strip } else { triangles },
                        target: color(
                            COLOR,
                            Some(wgpu::BlendState { color: most, alpha: most }),
                            channel,
                        ),
                        depth: None,
                        samples: SAMPLES,
                        fades: false,
                        cull: None,
                    },
                )
            })
        };
        // Near things have the larger depth.
        let depth = |write, compare| {
            Some(wgpu::DepthStencilState {
                format: DEPTH,
                depth_write_enabled: Some(write),
                depth_compare: Some(compare),
                stencil: Default::default(),
                bias: Default::default(),
            })
        };
        let nearer = wgpu::CompareFunction::Greater;
        let lit = [Some(&l.scene)];
        let body = [corners(&vertex), placed(&instance)];
        let solid_step = |fragment, blend, write| Step {
            module: &solid,
            entries: ["vertex", fragment],
            groups: &lit,
            buffers: &body,
            topology: triangles,
            target: color(COLOR, blend, all),
            depth: depth(write, nearer),
            samples: SAMPLES,
            fades: false,
            cull: None,
        };
        let over = Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING);
        let full = |module, entry, groups, target, samples| Step {
            module,
            entries: ["everywhere", entry],
            groups,
            buffers: &[],
            topology: triangles,
            target,
            depth: (samples > 1).then(|| depth(false, wgpu::CompareFunction::Always)).flatten(),
            samples,
            fades: false,
            cull: None,
        };
        // Each new picture gets its share of the mean.
        let share = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::Constant,
            dst_factor: wgpu::BlendFactor::OneMinusConstant,
            operation: wgpu::BlendOperation::Add,
        };
        let share = Some(wgpu::BlendState { color: share, alpha: share });
        Pipes {
            bars: covering(true),
            areas: covering(false),
            shadow: pipeline(
                "shadow",
                Step {
                    module: &shadow,
                    entries: ["vertex", ""],
                    groups: &[Some(&l.light)],
                    buffers: &body,
                    topology: triangles,
                    target: None,
                    depth: Some(wgpu::DepthStencilState {
                        format: SHADOW,
                        depth_write_enabled: Some(true),
                        depth_compare: Some(wgpu::CompareFunction::Less),
                        stencil: Default::default(),
                        bias: wgpu::DepthBiasState { constant: 2, slope_scale: 1.5, clamp: 0.0 },
                    }),
                    samples: 1,
                    fades: false,
                    cull: None,
                },
            ),
            backdrop: pipeline(
                "backdrop",
                full(&backdrop, "backdrop", &lit, color(COLOR, None, all), SAMPLES),
            ),
            face: pipeline(
                "face",
                Step {
                    module: &face,
                    entries: ["vertex", "fragment"],
                    groups: &[Some(&l.scene), Some(&l.layers)],
                    buffers: &[flat],
                    topology: triangles,
                    // The picture itself stays solid.
                    target: color(COLOR, None, wgpu::ColorWrites::COLOR),
                    depth: depth(true, nearer),
                    samples: SAMPLES,
                    fades: true,
                    cull: None,
                },
            ),
            solid: pipeline("solid", solid_step("fragment", None, true)),
            clear: pipeline("clear", solid_step("fragment", over, false)),
            room: pipeline("room", solid_step("room_fragment", over, false)),
            add: pipeline("add", full(&lay, "lay", &[Some(&l.picture)], color(SUM, share, all), 1)),
            lay: pipeline(
                "lay",
                full(&lay, "lay", &[Some(&l.picture)], color(COLOR, None, all), 1),
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use wgpu::naga;

    /// Needs no graphics card.
    #[test]
    fn shaders_make_sense() {
        const LIT: &str = concat!(include_str!("common.wgsl"), include_str!("shade.wgsl"));
        let common = include_str!("common.wgsl");
        for (name, before, text) in [
            ("cover", common, include_str!("cover.wgsl")),
            ("solid", LIT, include_str!("solid.wgsl")),
            ("face", LIT, include_str!("face.wgsl")),
            ("backdrop", LIT, include_str!("backdrop.wgsl")),
            ("shadow", "", include_str!("shadow.wgsl")),
            ("lay", "", include_str!("lay.wgsl")),
        ] {
            let text = format!("{before}{text}");
            let module = match naga::front::wgsl::parse_str(&text) {
                Ok(module) => module,
                Err(e) => panic!("{name}: {}", e.emit_to_string(&text)),
            };
            let flags = naga::valid::ValidationFlags::all();
            let mut check = naga::valid::Validator::new(flags, naga::valid::Capabilities::empty());
            if let Err(e) = check.validate(&module) {
                panic!("{name}: {}", e.emit_to_string(&text));
            }
        }
    }
}
