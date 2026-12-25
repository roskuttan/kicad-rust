//! The map of all holes, for the people at the factory and for a look before ordering.

use crate::{Color, Page, color, pages, pdf};
use ecad_board::{Board, Layer};
use ecad_geom::Nm;
use ecad_scene::{DrillRow, MARKS, Scene, Surface, TABLE, Word};

const HEAD: [&str; 6] = ["Holes", "Slots", "Diameter", "Inch", "Copper inside", "Used for"];
const BLACK: Color = [0.0, 0.0, 0.0, 1.0];
/// The largest that fits an A4 page is taken. If none does, the paper grows.
const SCALES: [f64; 5] = [10.0, 5.0, 4.0, 2.0, 1.0];

/// A PDF with a page for each drill run: where the holes are, with a mark for each tool, and how
/// many there are. `None` if the board has no holes.
pub fn drill_map(board: &Board, name: &str) -> Option<Vec<u8>> {
    let runs: Vec<_> =
        ecad_fab::drill_runs(board).into_iter().filter(|r| !r.tools.is_empty()).collect();
    if runs.is_empty() {
        return None;
    }
    let scene = ecad_scene::build(board);
    let drawn = runs.iter().map(|run| {
        let rows: Vec<DrillRow> = run.tools.iter().map(row).collect();
        let holes: usize = rows.iter().map(|r| r.holes.len()).sum();
        let draw = |scale: f64| {
            let title = format!("{name}: {}, {holes} in all, scale {scale}:1", run.title);
            (scale, ecad_scene::build_drill_map(&scene, &title, &HEAD, &rows, scale))
        };
        let fits = |scale: &f64| pages::filling(draw(*scale).1.0.bounds) >= *scale;
        draw(SCALES.into_iter().find(fits).unwrap_or(1.0))
    });
    let drawn: Vec<Drawn> = drawn.collect();
    Some(pdf(&runs
        .iter()
        .zip(&drawn)
        .map(|(run, drawn)| page(&run.title, drawn))
        .collect::<Vec<_>>()))
}

type Drawn = (f64, (Scene, Vec<Word>));

fn page<'a>(title: &str, (scale, (scene, words)): &'a Drawn) -> Page<'a> {
    let edge = Surface::Layer(Layer::EDGE);
    Page {
        scene,
        paints: vec![(edge, color(edge)), (MARKS, BLACK), (TABLE, BLACK)],
        paper: None,
        area: pages::around(scene.bounds, *scale),
        scale: *scale,
        flipped: false,
        title: title.to_owned(),
        depth: 0,
        words: words.clone(),
        links: Vec::new(),
        frame: None,
    }
}

fn row(tool: &ecad_fab::DrillTool) -> DrillRow {
    let slots = tool.holes.iter().filter(|(a, b)| a != b).count();
    let mm = |v: Nm| f64::from(v) / 1e6;
    let cells = vec![
        (tool.holes.len() - slots).to_string(),
        slots.to_string(),
        format!("{:.3} mm", mm(tool.diameter)),
        format!("{:.4}", mm(tool.diameter) / 25.4),
        if tool.plated { "yes" } else { "no" }.to_owned(),
        tool.usage.to_owned(),
    ];
    DrillRow { cells, diameter: tool.diameter, holes: tool.holes.clone() }
}
