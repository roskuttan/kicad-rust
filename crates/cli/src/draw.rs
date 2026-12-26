use crate::Outcome;
use ecad_render::look::{self, Look};
use ecad_render::{Renderer, View};
use ecad_schematic::{Classes, Nets};
use std::process::ExitCode;
use std::time::Instant;

/// `ecad draw BOARD PICTURE [--back] [--page N] [--width N] [--at X Y MM]
/// `[--colors dark|light|contrast|kicad|FILE.json]`
pub fn run(board: &str, picture: &str, options: &[&str]) -> Outcome {
    let (mut back, mut width, mut window) = (false, 2400u32, None);
    let (mut page, mut wanted) = (None, None);
    let (variant, options) = crate::variants::taken(options)?;
    let mut rest = &options[..];
    loop {
        rest = match rest {
            [] => break,
            ["--back", r @ ..] => {
                back = true;
                r
            }
            ["--page", n, r @ ..] => {
                page = Some(*n);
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
            ["--colors", name, r @ ..] => {
                wanted = Some(colors(name)?);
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
    let is_page = board.ends_with(".kicad_sch") || ecad_schematic::is_old(board.as_ref());
    let scene = if is_page {
        let design = crate::variants::design(board, variant)?;
        let sheet = match page {
            Some(n) => design.sheets.iter().position(|s| s.number == n).ok_or("no such page")?,
            None => 0,
        };
        lap("read");
        let classes = Classes::new(&design, &Nets::new(&design));
        ecad_scene::build_page(&design, &classes, sheet)
    } else {
        let board = crate::variants::board(board.as_ref(), variant)?;
        lap("read");
        ecad_scene::build(&board)
    };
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
            thinnest: 0.0,
        },
        None => {
            let height = (width as f64 * h.max(1) as f64 / w.max(1) as f64) as u32;
            View::fit(scene.bounds, width, height.clamp(16, 16384))
        }
    };
    view.flipped = back;
    let (paper, paints) = match (&wanted, is_page) {
        (Some(l), true) => (l.page, l.inks(&scene)),
        (Some(l), false) => (l.board, l.layers(&scene, back)),
        (None, true) => (look::PAPER, look::inks(&scene)),
        (None, false) => (look::BACKGROUND, look::layers(&scene, back)),
    };
    let pixels = renderer.image(&model, &view, paper, &paints)?;
    lap("draw");
    save_png(picture, &pixels, view.width, view.height)?;
    let counts = scene.counts();
    println!("{} shapes and {} triangles, drawn by {card}", counts.bars, counts.triangles);
    if !scene.bad_outlines.is_empty() {
        println!("{} outlines have a wrong area", scene.bad_outlines.len());
    }
    Ok(ExitCode::SUCCESS)
}

/// The colours of a theme of the app, or of a colour file of KiCad.
fn colors(name: &str) -> Result<Look, Box<dyn std::error::Error>> {
    if let Some(look) = Look::named(name) {
        return Ok(look);
    }
    let text = std::fs::read_to_string(name).map_err(|e| {
        format!("'{name}' is neither dark, light, contrast or kicad, nor a colour file: {e}")
    })?;
    Ok(Look::read(&text).map_err(|e| format!("{name}: {e}"))?)
}

fn save_png(path: &str, pixels: &[u8], w: u32, h: u32) -> Result<(), Box<dyn std::error::Error>> {
    Ok(std::fs::write(path, png(pixels, w, h)?)?)
}

pub fn png(pixels: &[u8], w: u32, h: u32) -> Result<Vec<u8>, png::EncodingError> {
    let mut out = Vec::new();
    let mut png = png::Encoder::new(&mut out, w, h);
    png.set_color(png::ColorType::Rgba);
    png.set_depth(png::BitDepth::Eight);
    png.write_header()?.write_image_data(pixels)?;
    Ok(out)
}
