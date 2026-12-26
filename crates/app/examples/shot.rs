//! Runs the app without a window and saves what it shows.
//!
//! `shot BOARD WIDTH HEIGHT SCALE STEP...` where a step is one of
//! `at X Y`, `press`, `release`, `click`, `middle`, `wheel N`, `key NAME`, `type TEXT`, `new FOLDER/NAME`, `drop FILE`,
//! `ctrl`, `shift`, `alt`, `up`, `wait SECONDS`, `sleep SECONDS` for work in the background, `models` until all 3D models
//! are read, `router` until the router is done, `whole` until the whole board is made, `power` until the simulation is, `live` until the board runs, `save FILE`, `time`, and `took` for the step before
//! it. `strip X Y WIDTH HEIGHT N SECONDS` takes N pictures of a place while something moves, and `sheet FILE` saves
//! all strips below each other. Places are in points.

use ecad_app::app::{App, Request};
use ecad_app::gpu::Stage;
use ecad_app::input::{Button, Event, Key, Mods};
use std::sync::Arc;
use std::time::Instant;

type Outcome<T> = Result<T, Box<dyn std::error::Error>>;

struct Run {
    app: App,
    stage: Stage,
    texture: wgpu::Texture,
    size: [u32; 2],
    now: f64,
    /// Milliseconds that the last event took.
    took: f64,
    /// Strips of pictures: rows of pixels, all equally long.
    strips: Vec<Vec<u8>>,
}

fn main() -> Outcome<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [board, width, height, scale, steps @ ..] = args.as_slice() else {
        return Err("usage: shot BOARD WIDTH HEIGHT SCALE STEP...".into());
    };
    let (size, scale) = ([width.parse()?, height.parse()?], scale.parse::<f64>()?);
    let instance =
        wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let adapter = pollster::block_on(instance.request_adapter(&Default::default()))?;
    let (device, queue) = pollster::block_on(ecad_render::open(&adapter))?;
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let stage = Stage::new(device, queue, texture.format());
    let mut app = App::new(size, scale, Arc::new(|| {}));
    app.depth.folder = std::env::var_os("ECAD_MODELS").map(Into::into);
    // Where courses put their projects.
    app.home = std::env::var_os("ECAD_HOME").map(Into::into);
    app.recent = ecad_app::recent::load();
    // As in the file of the preferences, such as `colors light`.
    if let Ok(text) = std::env::var("ECAD_PREFS") {
        app.set_prefs(ecad_app::prefs::Prefs::read(&text));
    }
    if let Some(folder) = std::env::var_os("ECAD_UNSAVED") {
        app.rescue = Some(ecad_app::rescue::Rescue::new(folder.as_ref())?);
    }
    // Scripts that are kept in a file.
    if let Some(file) = std::env::var_os("ECAD_SCRIPTS") {
        app.scripts.load(file.into());
    }
    let mut run = Run { app, stage, texture, size, now: 0.0, took: 0.0, strips: Vec::new() };
    if board != "-" {
        let from = Instant::now();
        run.app.open(board.into());
        while run.app.is_loading() || run.app.is_loading_other() || run.app.is_looking_for_loose() {
            std::thread::sleep(std::time::Duration::from_millis(1));
            run.app.update([], run.now);
        }
        println!("open   {:7.1} ms", from.elapsed().as_secs_f64() * 1e3);
    }
    run.settle(1.0);

    let mut steps = steps.iter().map(String::as_str);
    while let Some(step) = steps.next() {
        let mut next = || steps.next().ok_or("a step lacks its value");
        match step {
            "at" => {
                let (x, y): (f64, f64) = (next()?.parse()?, next()?.parse()?);
                run.send(Event::Pointer([x * scale, y * scale]));
            }
            "press" => run.send(Event::Press(Button::Left)),
            "release" => run.send(Event::Release(Button::Left)),
            "click" => {
                run.send(Event::Press(Button::Left));
                run.send(Event::Release(Button::Left));
            }
            "middle" => run.send(Event::Press(Button::Middle)),
            "wheel" => run.send(Event::Wheel(next()?.parse()?)),
            "ctrl" => run.send(Event::Mods(Mods { command: true, ..Mods::default() })),
            "shift" => run.send(Event::Mods(Mods { shift: true, ..Mods::default() })),
            "up" => run.send(Event::Mods(Mods::default())),
            "alt" => run.send(Event::Mods(Mods { alt: true, ..Mods::default() })),
            "type" => run.send(Event::Text(next()?.to_owned())),
            "key" => run.send(Event::Key(key(next()?)?)),
            "drop" => run.send(Event::File(next()?.into())),
            "new" => run.send(Event::Create(next()?.into())),
            "sleep" => {
                std::thread::sleep(std::time::Duration::from_secs_f64(next()?.parse()?));
                run.settle(0.1);
            }
            // Until the router has answered.
            "whole" => {
                let from = Instant::now();
                while run.app.is_making_whole() {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                    run.settle(0.02);
                }
                println!("whole  {:7.1} ms", from.elapsed().as_secs_f64() * 1e3);
            }
            "router" => {
                let from = Instant::now();
                while run.app.is_routing() || run.app.is_advising() {
                    run.app.update([], run.now);
                }
                println!("router {:7.1} ms", from.elapsed().as_secs_f64() * 1e3);
            }
            // Until the simulation of the board has answered.
            "power" => {
                run.settle(0.1);
                while run.app.power.is_busy() {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                    run.settle(0.02);
                }
                run.settle(0.2);
            }
            // Until the board is plugged in.
            "live" => {
                run.settle(0.1);
                while !run.app.live.is_on() && run.app.live.shown().trouble.is_none() {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                    run.settle(0.02);
                }
                run.settle(0.2);
            }
            "models" => {
                while run.app.depth.waiting() > 0 {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                    run.settle(0.02);
                }
                run.settle(0.2);
            }
            "wait" => run.settle(next()?.parse()?),
            "save" => run.save(next()?)?,
            "strip" => {
                let mut place = [0.0; 4];
                for v in &mut place {
                    *v = next()?.parse::<f64>()? * scale;
                }
                run.strip(place.map(|v| v as usize), next()?.parse()?, next()?.parse()?)?;
            }
            "sheet" => {
                let rows = std::mem::take(&mut run.strips);
                let w = rows.first().map_or(0, |r| r.len() / 4);
                if rows.iter().any(|r| r.len() != w * 4) {
                    return Err("the strips are not equally long".into());
                }
                write(next()?, [w as u32, rows.len() as u32], &rows.concat())?;
            }
            "time" => run.time(),
            "took" => run.took(),
            other => return Err(format!("unknown step '{other}'").into()),
        }
    }
    Ok(())
}

fn key(name: &str) -> Outcome<Key> {
    let mut letters = name.chars();
    Ok(match (name, letters.next(), letters.next()) {
        ("escape", ..) => Key::Escape,
        ("enter", ..) => Key::Enter,
        ("tab", ..) => Key::Tab,
        ("home", ..) => Key::Home,
        ("delete", ..) => Key::Delete,
        ("down", ..) => Key::Down,
        ("up", ..) => Key::Up,
        ("left", ..) => Key::Left,
        ("right", ..) => Key::Right,
        ("backspace", ..) => Key::Backspace,
        ("pageup", ..) => Key::PageUp,
        ("pagedown", ..) => Key::PageDown,
        ("space", ..) => Key::Space,
        (_, Some(c), None) => Key::Letter(c),
        (_, Some('f'), _) => Key::F(name[1..].parse()?),
        _ => return Err(format!("unknown key '{name}'").into()),
    })
}

impl Run {
    fn send(&mut self, e: Event) {
        self.now += 1.0 / 60.0;
        let from = Instant::now();
        self.app.update([e], self.now);
        self.took = from.elapsed().as_secs_f64() * 1e3;
        if let Some(file) = std::env::var_os("ECAD_CLIPBOARD") {
            self.share(file.as_ref());
        }
    }

    /// A file stands in for the clipboard.
    fn share(&mut self, file: &std::path::Path) {
        for r in std::mem::take(&mut self.app.requests) {
            match r {
                Request::Copy(text) => drop(std::fs::write(file, text)),
                Request::Paste => {
                    let text = std::fs::read_to_string(file).unwrap_or_default();
                    self.app.update([Event::Paste(text)], self.now);
                }
                _ => {}
            }
        }
    }

    fn draw(&mut self) -> bool {
        let view = self.texture.create_view(&Default::default());
        self.app.draw(&mut self.stage, &view)
    }

    fn finish(&self) {
        let _ = self.stage.device().poll(wgpu::PollType::wait_indefinitely());
    }

    /// Lets everything that glides come to rest.
    fn settle(&mut self, seconds: f64) {
        for _ in 0..(seconds * 60.0) as usize {
            self.now += 1.0 / 60.0;
            self.app.update([], self.now);
        }
    }

    /// How long the last step took, and the frame after it.
    fn took(&mut self) {
        let from = Instant::now();
        self.draw();
        let sent = from.elapsed().as_secs_f64() * 1e3;
        self.finish();
        println!("step {:7.1} ms, sending the frame {sent:7.1} ms", self.took);
    }

    /// How long frames take while the pointer moves, and while the board moves.
    fn time(&mut self) {
        let [w, h] = self.size.map(f64::from);
        for (what, zoom) in [("pointer", false), ("zoom", true)] {
            let (mut layout, mut total) = (Vec::new(), Vec::new());
            for i in 0..30 {
                let t = i as f64 / 30.0;
                let mut events = vec![Event::Pointer([w * (0.2 + 0.4 * t), h * (0.3 + 0.4 * t)])];
                if zoom {
                    events.push(Event::Wheel(0.5));
                }
                self.now += 1.0 / 60.0;
                let from = Instant::now();
                self.app.update(events, self.now);
                layout.push(from.elapsed().as_secs_f64() * 1e3);
                self.draw();
                self.finish();
                total.push(from.elapsed().as_secs_f64() * 1e3);
            }
            layout.sort_by(f64::total_cmp);
            total.sort_by(f64::total_cmp);
            println!(
                "{what:<8} layout {:6.2} ms, whole frame {:6.2} ms, slowest {:6.2} ms",
                layout[15], total[15], total[29]
            );
        }
        println!("board drawn in {:.1?}", self.stage.board_cost().unwrap_or_default());
    }

    fn save(&mut self, path: &str) -> Outcome<()> {
        while self.app.is_looking_for_loose() || self.app.guide.is_asking() {
            std::thread::sleep(std::time::Duration::from_millis(1));
            self.app.update([], self.now);
        }
        // Some things never come to rest, such as the drawings in lessons.
        for _ in 0..240 {
            if !self.draw() {
                break;
            }
            self.finish();
            self.now += 1.0 / 60.0;
            self.app.update([], self.now);
        }
        write(path, self.size, &self.pixels()?)
    }

    /// Pictures of a place beside each other, evenly over some seconds from now.
    fn strip(&mut self, [x, y, w, h]: [usize; 4], n: usize, seconds: f64) -> Outcome<()> {
        let mut rows = vec![Vec::new(); h];
        for i in 0..n {
            if i > 0 {
                self.settle(seconds / (n - 1) as f64);
            }
            self.draw();
            let pixels = self.pixels()?;
            for (j, row) in rows.iter_mut().enumerate() {
                let from = ((y + j) * self.size[0] as usize + x) * 4;
                row.extend_from_slice(&pixels[from..from + w * 4]);
            }
        }
        self.strips.extend(rows);
        Ok(())
    }

    /// What was drawn last.
    fn pixels(&mut self) -> Outcome<Vec<u8>> {
        let [w, h] = self.size;
        let row = (w * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = self.stage.device().create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: row as u64 * h as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self.stage.device().create_command_encoder(&Default::default());
        let layout = wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(row),
            rows_per_image: None,
        };
        encoder.copy_texture_to_buffer(
            self.texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo { buffer: &buffer, layout },
            self.texture.size(),
        );
        self.stage.queue().submit([encoder.finish()]);
        buffer.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        self.finish();
        let data = buffer.slice(..).get_mapped_range()?;
        let mut pixels = Vec::with_capacity((w * h * 4) as usize);
        for line in data.chunks_exact(row as usize) {
            pixels.extend_from_slice(&line[..w as usize * 4]);
        }
        Ok(pixels)
    }
}

fn write(path: &str, [w, h]: [u32; 2], pixels: &[u8]) -> Outcome<()> {
    let file = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut png = png::Encoder::new(file, w, h);
    png.set_color(png::ColorType::Rgba);
    png.set_depth(png::BitDepth::Eight);
    png.write_header()?.write_image_data(pixels)?;
    Ok(())
}
