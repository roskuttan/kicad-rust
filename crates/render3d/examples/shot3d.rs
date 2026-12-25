//! Draws a board in 3D:
//! `cargo run --release -p ecad-render3d --example shot3d -- BOARD PICTURE.png [OPTION=VALUE...]`
//!
//! `size=1600x1000`, `turn=30` and `tilt=50` in degrees, `zoom=2`, `at=10,-5` in millimetres from
//! the middle, `fast` for one picture without refining, `flat` without perspective, `bare`
//! without parts, `choose=U1`.

use ecad_compute::{Choice, Compute};
use ecad_library::Places;
use ecad_render3d::glam::Vec2;
use ecad_render3d::{Camera, Renderer, Show};
use ecad_space::{Finder, Shelf, Space};
use std::error::Error;
use std::path::Path;
use std::time::Instant;

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [path, picture, options @ ..] = &args[..] else {
        return Err("BOARD PICTURE.png [OPTION=VALUE...]".into());
    };
    let value = |name: &str| {
        let found = options.iter().find_map(|o| o.strip_prefix(name)?.strip_prefix('='));
        found.map(str::to_owned)
    };
    let number = |name: &str| value(name).and_then(|v| v.parse::<f32>().ok());
    let has = |name: &str| options.iter().any(|o| o == name);
    let mut last = Instant::now();
    let mut step = |what: &str| {
        println!("{:8.1} ms  {what}", last.elapsed().as_secs_f64() * 1e3);
        last = Instant::now();
    };

    let mut board = ecad_board::Board::parse(std::fs::read_to_string(path)?)?;
    board.path = path.into();
    step("read the board");
    let scene = ecad_scene::build(&board);
    step("scene");
    let folder = Path::new(path).parent().unwrap_or(Path::new("."));
    let space = Space::new(&board, &mut Finder::new(Places::of_user(folder)));
    step("space");
    let compute = Compute::new(Choice::default());
    let mut shelf = Shelf::new(std::env::var_os("ECAD_MODELS").map(Into::into), compute, || {});
    shelf.fetch(&board, &space);
    shelf.finish();
    step("models");
    let (mut renderer, name) = Renderer::headless()?;
    step(&format!("graphics card: {name}"));
    renderer.set_board(&scene, &space);
    renderer.set_parts(&space, &shelf);
    step("upload");

    let size = value("size").unwrap_or("1600x1000".to_owned());
    let (w, h) = size.split_once('x').ok_or("size=1600x1000")?;
    let size = (w.parse::<u32>()?, h.parse::<u32>()?);
    let mut camera = Camera {
        turn: number("turn").unwrap_or(0.0).to_radians(),
        tilt: number("tilt").unwrap_or(0.0).to_radians(),
        is_flat: has("flat"),
        ..Camera::default()
    };
    let [min, max] = renderer.bounds();
    camera.fit(min, max, Vec2::new(size.0 as f32, size.1 as f32));
    camera.distance /= number("zoom").unwrap_or(1.0);
    if let Some((x, y)) = value("at").as_deref().and_then(|v| v.split_once(',')) {
        (camera.target.x, camera.target.y, camera.target.z) = (x.parse()?, y.parse()?, 0.0);
    }
    if let Some(name) = value("choose") {
        let i = board.footprints.iter().position(|f| f.reference() == name);
        renderer.choose(&scene, &space, &[i.ok_or("no such part")? as u32], None);
    }
    let show = Show { refine: !has("fast"), parts: !has("bare"), ..Show::default() };
    let pixels = renderer.image(&camera, size, &show)?;
    step("drawn");
    let file = std::io::BufWriter::new(std::fs::File::create(picture)?);
    let mut encoder = png::Encoder::new(file, size.0, size.1);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header()?.write_image_data(&pixels)?;
    Ok(())
}
