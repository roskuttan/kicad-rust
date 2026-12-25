//! Pictures without a window.

use crate::{Camera, Renderer, Show};
use ecad_render::Error;

impl Renderer {
    /// A renderer without a window. Also gives the graphics card's name.
    pub fn headless() -> Result<(Renderer, String), Error> {
        let what = wgpu::InstanceDescriptor::new_without_display_handle_from_env();
        let options = wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        };
        let adapter = pollster::block_on(wgpu::Instance::new(what).request_adapter(&options))
            .map_err(|e| Error::NoAdapter(e.to_string()))?;
        let name = adapter.get_info().name;
        let (device, queue) = pollster::block_on(ecad_render::open(&adapter))?;
        Ok((Renderer::new(device, queue), name))
    }

    /// Draws until the picture gets no better, and gives its pixels, row by row, red green blue
    /// alpha.
    pub fn image(
        &mut self,
        camera: &Camera,
        size: (u32, u32),
        show: &Show,
    ) -> Result<Vec<u8>, Error> {
        loop {
            let mut encoder = self.device.create_command_encoder(&Default::default());
            let more = self.draw(&mut encoder, camera, size, show);
            self.queue.submit([encoder.finish()]);
            self.wait()?;
            if !more {
                break;
            }
        }
        self.pixels(size)
    }

    fn wait(&self) -> Result<(), Error> {
        let done = self.device.poll(wgpu::PollType::wait_indefinitely());
        done.map(|_| ()).map_err(|e| Error::ReadBack(e.to_string()))
    }

    fn pixels(&self, (width, height): (u32, u32)) -> Result<Vec<u8>, Error> {
        let failed = |e: &dyn std::fmt::Display| Error::ReadBack(e.to_string());
        let Some(picture) = self.picture() else { return Err(failed(&"nothing was drawn")) };
        let row = width * 4;
        let padded = row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("image"),
            size: padded as u64 * height as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            picture.texture().as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: None,
                },
            },
            wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        );
        self.queue.submit([encoder.finish()]);
        let (send, receive) = std::sync::mpsc::channel();
        buffer.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            let _ = send.send(r);
        });
        self.wait()?;
        receive.recv().map_err(|e| failed(&e))?.map_err(|e| failed(&e))?;
        let data = buffer.slice(..).get_mapped_range().map_err(|e| failed(&e))?;
        let lines = data.chunks_exact(padded as usize);
        Ok(lines.flat_map(|line| &line[..row as usize]).copied().collect())
    }
}
