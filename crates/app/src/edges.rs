//! Edges of areas that have no copper to be seen by: those not filled yet, and those that keep
//! things out.

use ecad_board::{Board, Zone};
use ecad_geom::{Pt, Rect};
use ecad_scene::{Bar, Scene, Source, Surface};

const WIDTH: f64 = 150_000.0;
const TOLERANCE: f64 = 5_000.0;

/// Draws them into the scene, as shapes of their zones.
pub(crate) fn add(board: &Board, scene: &mut Scene) {
    let mut wanted: Vec<(Source, &Zone)> =
        (0..).map(Source::Zone).zip(&board.zones).filter(|(_, z)| is_bare(z)).collect();
    for (f, footprint) in (0..).zip(&board.footprints) {
        for (z, zone) in (0..).zip(&footprint.zones).filter(|(_, z)| is_bare(z)) {
            wanted.push((Source::FootprintZone { footprint: f, zone: z }, zone));
        }
    }
    if wanted.is_empty() {
        return;
    }
    let mut lines: Vec<(u32, &Zone)> = Vec::new();
    for (i, item) in (0..).zip(&scene.items) {
        if matches!(item.source, Source::Zone(_) | Source::FootprintZone { .. })
            && let Some((_, zone)) = wanted.iter().find(|(s, _)| *s == item.source)
        {
            lines.push((i, zone));
        }
    }
    for sheet in &mut scene.sheets {
        let Surface::Layer(layer) = sheet.surface else { continue };
        let before = sheet.bars.len();
        for (item, zone) in lines.iter().filter(|(_, z)| z.layers.contains(layer)) {
            if zone.fills.iter().any(|f| f.layer == layer) {
                continue;
            }
            for ring in &zone.outline {
                let points = ring.flat(TOLERANCE);
                let ends = points.iter().copied().skip(1).chain(points.first().copied());
                let bars = points.iter().zip(ends).filter_map(|(a, b)| bar(*a, b, *item));
                sheet.bars.extend(bars);
            }
        }
        if sheet.bars.len() > before {
            let new = sheet.bars[before..].iter().map(Bar::bounds);
            scene.bounds = new.fold(scene.bounds, Rect::union);
            // Shapes lie in the order of their items.
            sheet.bars.sort_by_key(|b| b.item);
        }
    }
}

fn is_bare(z: &Zone) -> bool {
    z.keepout.is_some() || z.layers.iter().any(|l| z.fills.iter().all(|f| f.layer != l))
}

fn bar(a: Pt, b: Pt, item: u32) -> Option<Bar> {
    let (dx, dy) = (b.x as f64 - a.x as f64, b.y as f64 - a.y as f64);
    let length = dx.hypot(dy);
    if length == 0.0 {
        return None;
    }
    let grow = 0.5 * (1.0 + WIDTH / length);
    let middle = |a: i32, b: i32| ((a as i64 + b as i64) / 2) as i32;
    Some(Bar {
        center: [middle(a.x, b.x), middle(a.y, b.y)],
        along: [(dx * grow) as f32, (dy * grow) as f32],
        across: (WIDTH / 2.0) as f32,
        radius: (WIDTH / 2.0) as f32,
        item,
    })
}
