//! Draws the frame and title block around a board with our own code and with KiCad's.

use crate::{Compared, WIDTH, judge, kicad, raster};
use ecad_board::{Board, Layer};
use ecad_geom::{Pt, Rect, round};
use ecad_project::Frame;
use ecad_render::{Paint, Renderer, View};
use ecad_scene::{PageNames, Surface};
use std::path::Path;
use std::sync::Mutex;

pub fn compare(path: &Path, save: Option<&Path>, renderer: &Mutex<Renderer>) -> Compared {
    let mut board = Board::open(path)?;
    let version = std::env::var("KICAD_VERSION").unwrap_or("11.0.0-rc1".to_owned());
    let version = ("KICAD_VERSION".to_owned(), format!("KiCad E.D.A. {version}"));
    board.project.variables.push(version);
    // A layer with nothing on it, so that only the frame is seen.
    let drawn = ecad_scene::build(&board);
    let mut layers = board.layers.iter().rev();
    let is_empty = |l: Layer| {
        let sheet = drawn.sheet(Surface::Layer(l));
        sheet.is_none_or(|s| s.bars.is_empty() && s.indices.is_empty())
    };
    let Some(layer) = layers.find(|l| is_empty(l.layer)) else { return Ok(None) };

    let folder = path.parent().unwrap_or(Path::new(""));
    let frame = Frame::load(&board.project.board_frame, folder, &board.project, &[&board.doc]);
    let name = layer.user_name.clone().unwrap_or(layer.layer.name());
    let names = PageNames { layer: &name, sheet: "", number: 1, count: 1 };
    let (scene, _) = ecad_scene::build_board_frame(&board, &frame, names);

    let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let unique = path.to_string_lossy().bytes().fold(0u64, |h, b| h.wrapping_mul(31) + b as u64);
    let work =
        std::env::temp_dir().join(format!("ecad-frames-{}-{unique:x}.svg", std::process::id()));
    let mut command = kicad();
    command.args(["pcb", "export", "svg", "--black-and-white", "--page-size-mode", "1"]);
    command.args(["--drill-shape-opt", "0", "--mode-single", "--layers"]).arg(layer.layer.name());
    let output = command.arg("-o").arg(&work).arg(path).output()?;
    let Ok(svg) = std::fs::read_to_string(&work) else {
        let error = String::from_utf8_lossy(&output.stderr).into_owned();
        return Err(format!("KiCad could not draw it: {}", error.trim()).into());
    };
    std::fs::remove_file(&work)?;

    let size = board.paper.size;
    let area = Rect::of([Pt::default(), Pt { x: round(size.x * 1e6), y: round(size.y * 1e6) }]);
    let height = (f64::from(WIDTH) * size.y / size.x).clamp(64.0, 4000.0) as u32;
    let view = View::fit(area, WIDTH, height);
    let theirs = raster(&svg, &view)?;
    let paints = scene.sheets.iter().map(|s| Paint { surface: s.surface, color: [1.0; 4] });
    let paints: Vec<Paint> = paints.collect();
    let ours: Vec<u8> = {
        let mut r = renderer.lock().map_err(|_| "the renderer failed earlier")?;
        let model = r.upload(&scene);
        let pixels = r.image(&model, &view, [0.0; 4], &paints)?;
        pixels.chunks_exact(4).map(|p| p[3]).collect()
    };
    let one = judge(&ours, &theirs, &view, name, save.map(|d| (d, stem.as_str())))?;
    Ok(Some(vec![one]))
}
