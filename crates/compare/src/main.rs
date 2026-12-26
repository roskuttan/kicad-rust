//! With `--nets`, compares the nets of schematics instead, and with `--pages` their pictures. See
//! `nets.rs` and `pages.rs`. With `--spice`, compares netlists for a simulation, see `spice.rs`.
//! With `--rules`, compares design rules, with `--fills` the copper of zones and what it connects,
//! with `--teardrops` boards after a refill, and with `--drc` what the design rule check finds. See
//! `rules.rs`, `fills.rs`, `teardrops.rs` and `drc.rs`, and `libraries.rs` for how KiCad gets the
//! libraries for it.
//!
//! With `--live MOVES`, compares the check of what moves with that of the whole board, see
//! `live.rs`.
//!
//! With `--page-frames`, compares the frames and title blocks around boards.
//!
//! Draws every layer of the given boards twice, once with our own code and once with KiCad's
//! command line tool, and counts the pixels that differ.
//!
//! `cargo run --release -p ecad-compare -- [--save DIR] [--newest VERSION] BOARD...`
//!
//! `KICAD_CLI` names the tool, `kicad-cli` by default. A pixel counts as different if no pixel
//! next to it in the other picture matches it, so the edges' softness does not matter.

mod drc;
mod fills;
mod frame;
mod libraries;
mod live;
mod nets;
mod pages;
mod probe;
mod rules;
mod spice;
mod teardrops;

use ecad_board::{Board, Layer};
use ecad_geom::Rect;
use ecad_render::{Paint, Renderer, View};
use ecad_scene::Surface;
use rayon::prelude::*;
use resvg::{tiny_skia, usvg};
use std::error::Error;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::sync::Mutex;

const WIDTH: u32 = 2000;

struct Outcome {
    /// Of the layer or page.
    name: String,
    /// Pixels only we drew, only KiCad drew, and that KiCad drew in all.
    ours: usize,
    theirs: usize,
    total: usize,
}

fn main() -> ExitCode {
    let mut save = None;
    let mut newest = u32::MAX;
    let (mut nets, mut saved, mut pages, mut frames) = (false, false, false, false);
    let (mut with_rules, mut with_fills, mut with_drc, mut answers) = (false, false, false, None);
    let (mut with_spice, mut page_frames, mut with_teardrops) = (false, false, false);
    let mut libraries = None;
    let mut moves = None;
    let mut boards = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--save" => save = args.next().map(PathBuf::from),
            "--newest" => newest = args.next().and_then(|v| v.parse().ok()).unwrap_or(newest),
            "--saved" if with_rules || with_fills || with_drc || with_teardrops => {
                answers = args.next().map(PathBuf::from);
            }
            "--saved" => saved = true,
            "--nets" => nets = true,
            "--page-frames" => page_frames = true,
            "--spice" => with_spice = true,
            "--rules" => with_rules = true,
            "--fills" => with_fills = true,
            "--teardrops" => with_teardrops = true,
            "--drc" => with_drc = true,
            "--libraries" => libraries = args.next().map(PathBuf::from),
            "--live" => moves = args.next().and_then(|n| n.parse().ok()),
            "--pages" => pages = true,
            "--frames" => (pages, frames) = (true, true),
            _ if with_rules || with_fills || with_drc || with_teardrops || moves.is_some() => {
                probe::find(Path::new(&a), &mut boards);
            }
            _ if nets || pages || with_spice => nets::find(Path::new(&a), &mut boards),
            _ => find(Path::new(&a), &mut boards),
        }
    }
    if let Some(out) = libraries {
        return libraries::run(&out, &boards);
    }
    if nets {
        return nets::run(&boards, newest, saved);
    }
    if with_spice {
        return spice::run(&boards, newest, saved);
    }
    if let Some(moves) = moves {
        return probe::run(&boards, |b| live::compare(b, moves));
    }
    let answers = answers.as_deref();
    if with_rules {
        return probe::run(&boards, |b| rules::compare(b, answers));
    }
    if with_fills {
        return probe::run(&boards, |b| fills::compare(b, answers));
    }
    if with_teardrops {
        return probe::run(&boards, |b| teardrops::compare(b, answers));
    }
    if with_drc {
        return probe::run(&boards, |b| drc::compare(b, answers));
    }
    if boards.is_empty() {
        eprintln!("usage: ecad-compare [--save DIR] [--newest VERSION] BOARD...");
        return ExitCode::from(2);
    }
    let renderer = match Renderer::headless() {
        Ok((r, _)) => Mutex::new(r),
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::FAILURE;
        }
    };
    let results: Vec<_> = boards
        .par_iter()
        .with_max_len(1)
        .map(|b| {
            let save = save.as_deref();
            let result = match pages {
                _ if page_frames => frame::compare(b, save, &renderer),
                true => pages::compare(frames, b, newest, save, &renderer),
                false => compare(b, newest, save, &renderer),
            };
            (b, result)
        })
        .collect();

    let (mut layers, mut good, mut checked) = (0, 0, 0);
    for (board, result) in &results {
        let name = board.file_stem().unwrap_or_default().to_string_lossy();
        match result {
            Ok(None) => {}
            Ok(Some(outcomes)) => {
                checked += 1;
                for o in outcomes {
                    let share = (o.ours + o.theirs) as f64 / o.total.max(1) as f64;
                    layers += 1;
                    if o.ours + o.theirs <= 20 || share < 0.001 {
                        good += 1;
                    } else {
                        println!(
                            "{name:<44} {:<16} {:7.3} %   only ours {:<8} only KiCad {:<8} of {}",
                            o.name, share * 100.0, o.ours, o.theirs, o.total
                        );
                    }
                }
            }
            Err(e) => println!("{name:<44} {e}"),
        }
    }
    let what = if pages { ["schematics", "pages"] } else { ["boards", "layers"] };
    println!("{checked} {}, {layers} {}, {good} the same", what[0], what[1]);
    if good == layers { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

/// `path` itself, or every board below it.
fn find(path: &Path, out: &mut Vec<PathBuf>) {
    if let Ok(dir) = std::fs::read_dir(path) {
        let mut entries: Vec<_> = dir.flatten().map(|e| e.path()).collect();
        entries.sort();
        for e in entries {
            if e.is_dir() || e.extension().is_some_and(|x| x == "kicad_pcb") {
                find(&e, out);
            }
        }
    } else {
        out.push(path.to_owned());
    }
}

type Compared = Result<Option<Vec<Outcome>>, Box<dyn Error + Send + Sync>>;

fn compare(path: &Path, newest: u32, save: Option<&Path>, renderer: &Mutex<Renderer>) -> Compared {
    let board = Board::open(path)?;
    if board.version > newest {
        return Ok(None);
    }
    let mut scene = ecad_scene::build(&board);
    // KiCad never plots them from a board.
    scene.tiles.clear();
    let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let unique = path.to_string_lossy().bytes().fold(0u64, |h, b| h.wrapping_mul(31) + b as u64);
    let work = std::env::temp_dir().join(format!("ecad-compare-{}-{unique:x}", std::process::id()));
    std::fs::create_dir_all(&work)?;
    let mut out = Vec::new();
    let mut failure = None;
    for def in &board.layers {
        let layer = def.layer;
        let Some(sheet) = scene.sheet(Surface::Layer(layer)) else { continue };
        let mut area = Rect::EMPTY;
        for b in &sheet.bars {
            area = area.union(b.bounds());
        }
        for v in &sheet.vertices {
            area.add(ecad_geom::pt(v.at[0], v.at[1]));
        }
        if area.is_empty() {
            continue;
        }
        let (w, h) = area.size();
        let height = (WIDTH as f64 * h as f64 / w.max(1) as f64).clamp(64.0, 4000.0) as u32;
        let view = View::fit(area, WIDTH, height);
        let theirs = match plot(path, layer, &work, &view) {
            Ok(p) => p,
            Err(e) => {
                failure = Some(e);
                break;
            }
        };
        let paint = Paint { surface: Surface::Layer(layer), color: [1.0; 4] };
        let ours: Vec<u8> = {
            let mut r = renderer.lock().map_err(|_| "the renderer failed earlier")?;
            let model = r.upload(&scene);
            let pixels = r.image(&model, &view, [0.0, 0.0, 0.0, 1.0], &[paint])?;
            pixels.chunks_exact(4).map(|p| p[0]).collect()
        };
        let name = layer.name();
        out.push(judge(&ours, &theirs, &view, name, save.map(|d| (d, stem.as_str())))?);
    }
    std::fs::remove_dir_all(&work)?;
    match failure {
        Some(e) => Err(e),
        None => Ok(Some(out)),
    }
}

/// Counts the differences, and draws them if `save` names a folder and how the file starts.
fn judge(
    ours: &[u8],
    theirs: &[u8],
    view: &View,
    name: String,
    save: Option<(&Path, &str)>,
) -> Result<Outcome, Box<dyn Error + Send + Sync>> {
    let (only_ours, only_theirs) =
        (unmatched(ours, theirs, view), unmatched(theirs, ours, view));
    let count = |v: &[bool]| v.iter().filter(|&&d| d).count();
    let outcome = Outcome {
        name,
        ours: count(&only_ours),
        theirs: count(&only_theirs),
        total: theirs.iter().filter(|&&v| v > 127).count(),
    };
    if let Some((dir, stem)) = save
        && outcome.ours + outcome.theirs > 20
    {
        std::fs::create_dir_all(dir)?;
        // Same: grey. Only ours: red. Only KiCad's: green.
        let pixels: Vec<u8> = (0..ours.len())
            .flat_map(|i| match (only_ours[i], only_theirs[i]) {
                (true, _) => [255, 40, 40],
                (_, true) => [40, 255, 40],
                _ => [ours[i] / 3; 3],
            })
            .collect();
        let file = std::fs::File::create(dir.join(format!("{stem}-{}.png", outcome.name.replace('/', "_"))))?;
        let mut png = png::Encoder::new(std::io::BufWriter::new(file), view.width, view.height);
        png.set_color(png::ColorType::Rgb);
        png.write_header()?.write_image_data(&pixels)?;
    }
    Ok(outcome)
}

/// Covered pixels of `a` with nothing at all in `b` at or next to them.
fn unmatched(a: &[u8], b: &[u8], view: &View) -> Vec<bool> {
    let (w, h) = (view.width as usize, view.height as usize);
    let mut out = vec![false; a.len()];
    for y in 0..h {
        for x in 0..w {
            if a[y * w + x] < 200 {
                continue;
            }
            let near = (y.saturating_sub(1)..=(y + 1).min(h - 1))
                .any(|v| (x.saturating_sub(1)..=(x + 1).min(w - 1)).any(|u| b[v * w + u] > 60));
            out[y * w + x] = !near;
        }
    }
    out
}

fn kicad() -> Command {
    Command::new(std::env::var("KICAD_CLI").unwrap_or("kicad-cli".into()))
}

/// KiCad's picture of one layer, as coverage.
fn plot(
    board: &Path,
    layer: Layer,
    work: &Path,
    view: &View,
) -> Result<Vec<u8>, Box<dyn Error + Send + Sync>> {
    let svg = work.join("layer.svg");
    let _ = std::fs::remove_file(&svg);
    let mut command = kicad();
    command.args(["pcb", "export", "svg", "--black-and-white", "--exclude-drawing-sheet"]);
    command.args(["--page-size-mode", "1", "--drill-shape-opt", "0"]);
    if let Ok(more) = std::env::var("KICAD_CLI_ARGS") {
        command.args(more.split_whitespace());
    }
    let output = command.arg("--layers").arg(layer.name()).arg("-o").arg(&svg).arg(board).output()?;
    let Ok(text) = std::fs::read_to_string(&svg) else {
        let error = String::from_utf8_lossy(&output.stderr).into_owned()
            + &String::from_utf8_lossy(&output.stdout);
        return Err(format!("KiCad could not draw it: {}", error.trim()).into());
    };
    raster(&text, view)
}

/// The coverage of a drawing in millimetres.
fn raster(svg: &str, view: &View) -> Result<Vec<u8>, Box<dyn Error + Send + Sync>> {
    let tree = usvg::Tree::from_str(svg, &usvg::Options::default(), &usvg::Resolvers::default())?;
    let mut picture = tiny_skia::Pixmap::new(view.width, view.height).ok_or("empty picture")?;
    // One SVG pixel is 1/96 inch.
    let scale = view.scale * 25.4e6 / 96.0;
    let shift = |size: u32, center: i32| size as f64 / 2.0 - center as f64 * view.scale;
    let place = tiny_skia::Transform::from_row(
        scale as f32,
        0.0,
        0.0,
        scale as f32,
        shift(view.width, view.center.x) as f32,
        shift(view.height, view.center.y) as f32,
    );
    resvg::render(&tree, place, &mut picture.as_mut());
    Ok(picture.pixels().iter().map(|p| p.alpha()).collect())
}
