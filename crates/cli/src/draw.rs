use crate::Outcome;
use ecad_board::Board;
use ecad_render::{Renderer, View, look};
use std::process::ExitCode;
use std::time::Instant;

/// `ecad draw BOARD PICTURE [--back] [--width N] [--at X Y MM]`
pub fn run(board: &str, picture: &str, options: &[&str]) -> Outcome {
    let (mut back, mut width, mut window) = (false, 2400u32, None);
    let mut rest = options;
    loop {
        rest = match rest {
            [] => break,
            ["--back", r @ ..] => {
                back = true;
                r
            }
            ["--width", n, r @ ..] => {
                width = n.parse::<u32>()?.clamp(16, 16384);
                r
            }
            ["--at", x, y, mm, r @ ..] => {
                let (x, y, mm): (f64, f64, f64) = (x.parse()?, y.parse()?, mm.parse()?);
                window = Some((x, y, mm.max(1e-3)));
                r
            }
            [other, ..] => return Err(format!("unknown option '{other}'").into()),
        };
    }

    let mut clock = Instant::now();
    let mut lap = |what: &str| {
        println!("{what:<12} {:8.1} ms", clock.elapsed().as_secs_f64() * 1e3);
        clock = Instant::now();
    };
    let board = Board::open(board.as_ref())?;
    lap("read");
    let scene = ecad_scene::build(&board);
    lap("build");
    let (mut renderer, card) = Renderer::headless()?;
    lap("open card");
    let model = renderer.upload(&scene);
    lap("upload");

    let (w, h) = scene.bounds.size();
    let mut view = match window {
        Some((x, y, mm)) => View {
            center: ecad_geom::pt(ecad_geom::round(x * 1e6), ecad_geom::round(y * 1e6)),
            scale: width as f64 / (mm * 1e6),
            flipped: false,
            width,
            height: (width as f64 * 0.625) as u32,
        },
        None => {
            let height = (width as f64 * h.max(1) as f64 / w.max(1) as f64) as u32;
            View::fit(scene.bounds, width, height.clamp(16, 16384))
        }
    };
    view.flipped = back;
    let pixels = renderer.image(&model, &view, look::BACKGROUND, &look::layers(&scene, back))?;
    lap("draw");
    save_png(picture, &pixels, view.width, view.height)?;
    let counts = scene.counts();
    println!(
        "{} shapes and {} triangles, drawn by {card}",
        counts.bars, counts.triangles
    );
    if !scene.bad_outlines.is_empty() {
        println!("{} outlines have a wrong area", scene.bad_outlines.len());
    }
    Ok(ExitCode::SUCCESS)
}

fn save_png(path: &str, pixels: &[u8], w: u32, h: u32) -> Result<(), Box<dyn std::error::Error>> {
    let mut png = png::Encoder::new(std::io::BufWriter::new(std::fs::File::create(path)?), w, h);
    png.set_color(png::ColorType::Rgba);
    png.set_depth(png::BitDepth::Eight);
    png.write_header()?.write_image_data(pixels)?;
    Ok(())
}
