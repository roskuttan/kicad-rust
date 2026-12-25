//! Draws every page of a schematic with our own code and with KiCad's, in black and white.

use crate::{Compared, WIDTH, judge, kicad, raster};
use ecad_geom::Rect;
use ecad_project::Frame;
use ecad_render::{Paint, Renderer, View};
use ecad_scene::Surface;
use ecad_schematic::{Classes, Design, Nets};
use std::path::Path;
use std::sync::Mutex;

/// `frames` is whether to draw the frames and title blocks as well.
pub fn compare(
    frames: bool,
    path: &Path,
    newest: u32,
    save: Option<&Path>,
    renderer: &Mutex<Renderer>,
) -> Compared {
    let mut design = Design::load(path)?;
    if !frames {
        design.frame = Frame::empty();
    }
    // What this KiCad writes into title blocks. It has no command that says so.
    let version = std::env::var("KICAD_VERSION").unwrap_or("11.0.0-rc1".to_owned());
    design.project.variables.push(("KICAD_VERSION".to_owned(), format!("KiCad E.D.A. {version}")));
    if design.pages.iter().any(|(_, p)| p.version > newest) {
        return Ok(None);
    }
    let classes = Classes::new(&design, &Nets::new(&design));
    let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let unique = path.to_string_lossy().bytes().fold(0u64, |h, b| h.wrapping_mul(31) + b as u64);
    let work = std::env::temp_dir().join(format!("ecad-pages-{}-{unique:x}", std::process::id()));
    std::fs::create_dir_all(&work)?;
    let mut command = kicad();
    command.args(["sch", "export", "svg", "--black-and-white"]);
    if !frames {
        command.arg("--exclude-drawing-sheet");
    }
    let output = command.arg("-o").arg(&work).arg(path).output()?;
    let mut out = Vec::new();
    for (i, sheet) in design.sheets.iter().enumerate() {
        // KiCad names the files after the sheets above.
        let mut name = String::new();
        let mut at = Some(i);
        while let Some(s) = at {
            let parent = design.sheets[s].parent;
            if parent.is_some() {
                name = format!("-{}{name}", design.sheets[s].own_name);
            }
            at = parent.map(|(p, _)| p);
        }
        let file: String = format!("{stem}{name}.svg")
            .chars()
            .map(|c| if "/\\:*?\"<>|".contains(c) { '_' } else { c })
            .collect();
        let Ok(svg) = std::fs::read_to_string(work.join(&file)) else {
            let error = String::from_utf8_lossy(&output.stderr).into_owned();
            return Err(format!("KiCad drew no {file}: {}", error.trim()).into());
        };
        let scene = ecad_scene::build_page(&design, &classes, i);
        let mut area = scene.bounds;
        if area.is_empty() {
            area = Rect::of([ecad_geom::pt(0, 0), ecad_geom::pt(297_000_000, 210_000_000)]);
        }
        let (w, h) = area.size();
        let height = (WIDTH as f64 * h as f64 / w.max(1) as f64).clamp(64.0, 4000.0) as u32;
        let view = View::fit(area, WIDTH, height);
        let theirs = raster(&svg, &view)?;
        let paints: Vec<Paint> = scene
            .sheets
            .iter()
            .filter(|s| !matches!(s.surface, Surface::Ink(i, _) if i.is_fill()))
            .map(|s| Paint { surface: s.surface, color: [1.0; 4] })
            .collect();
        let ours: Vec<u8> = {
            let mut r = renderer.lock().map_err(|_| "the renderer failed earlier")?;
            let model = r.upload(&scene);
            let pixels = r.image(&model, &view, [0.0, 0.0, 0.0, 1.0], &paints)?;
            pixels.chunks_exact(4).map(|p| p[0]).collect()
        };
        let name = format!("{} {}", sheet.number, sheet.own_name);
        out.push(judge(&ours, &theirs, &view, name, save.map(|d| (d, stem.as_str())))?);
    }
    std::fs::remove_dir_all(&work)?;
    Ok(Some(out))
}
