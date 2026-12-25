//! Puts pictures on the graphics card.

use crate::extent;
use ecad_project::Picture;
use std::sync::{Arc, Mutex, Weak};

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct GpuTile {
    pub center: [i32; 2],
    pub across: [f32; 2],
    pub down: [f32; 2],
    pub opacity: f32,
}

/// The pictures that are on the graphics card and still in use somewhere.
#[derive(Default)]
pub(crate) struct Textures(Mutex<Vec<(Weak<Picture>, wgpu::BindGroup)>>);

impl Textures {
    /// `None` if the picture cannot be shown.
    pub fn get(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layout: &wgpu::BindGroupLayout,
        sampler: &wgpu::Sampler,
        picture: &Arc<Picture>,
    ) -> Option<wgpu::BindGroup> {
        let mut known = self.0.lock().ok()?;
        known.retain(|(p, _)| p.strong_count() > 0);
        let same = |p: &Weak<Picture>| std::ptr::eq(p.as_ptr(), Arc::as_ptr(picture));
        if let Some((_, bind)) = known.iter().find(|(p, _)| same(p)) {
            return Some(bind.clone());
        }
        let mut level = Level::new(picture)?;
        let most = device.limits().max_texture_dimension_2d;
        while level.width.max(level.height) > most {
            level = level.half();
        }
        let count = level.width.max(level.height).ilog2() + 1;
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("picture"),
            size: extent((level.width, level.height)),
            mip_level_count: count,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        for mip_level in 0..count {
            if mip_level > 0 {
                level = level.half();
            }
            queue.write_texture(
                wgpu::TexelCopyTextureInfo { mip_level, ..texture.as_image_copy() },
                &level.pixels,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(level.width * 4),
                    rows_per_image: None,
                },
                extent((level.width, level.height)),
            );
        }
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("picture"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(
                        &texture.create_view(&Default::default()),
                    ),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
            ],
        });
        known.push((Arc::downgrade(picture), bind.clone()));
        Some(bind)
    }
}

/// A picture at some size, its colours multiplied with their opacity.
struct Level {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

impl Level {
    fn new(p: &Picture) -> Option<Level> {
        let mut pixels = p.pixels().to_vec();
        for c in pixels.chunks_exact_mut(4) {
            let a = c[3] as u32;
            for v in &mut c[..3] {
                *v = ((*v as u32 * a + 127) / 255) as u8;
            }
        }
        (!pixels.is_empty()).then_some(Level { width: p.width, height: p.height, pixels })
    }

    fn half(&self) -> Level {
        let (width, height) = ((self.width / 2).max(1), (self.height / 2).max(1));
        let mut pixels = Vec::with_capacity(width as usize * height as usize * 4);
        for y in 0..height {
            let rows = [y * 2, (y * 2 + 1).min(self.height - 1)];
            for x in 0..width {
                let columns = [x * 2, (x * 2 + 1).min(self.width - 1)];
                for i in 0..4 {
                    let at =
                        |y: u32, x: u32| (y as usize * self.width as usize + x as usize) * 4 + i;
                    let all =
                        rows.iter().flat_map(|&y| columns.map(|x| self.pixels[at(y, x)] as u32));
                    pixels.push(((all.sum::<u32>() + 2) / 4) as u8);
                }
            }
        }
        Level { width, height, pixels }
    }
}
