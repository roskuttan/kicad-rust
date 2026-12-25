//! Sharp points of copper that can break off while the board is made.

use crate::Kind;
use crate::report::Report;
use crate::sheet::Sheet;
use crate::site::Site;
use ecad_finding::Finding;
use ecad_geom::{Nm, Pt};
use ecad_poly::{Fit, PolySet, Ring};
use ecad_rules::Item;
use ecad_shape::polygon::Curves;
use rayon::prelude::*;

/// How exactly curves are followed here.
const ROUGH: Nm = 20_000;
/// Corners closer than this to the next one are left out: they have no real direction.
const SHORTEST: Nm = 800;
/// A point this wide at its end holds.
const WIDEST: f64 = 80_000.0;
/// In degrees.
const SHARPEST: f64 = 20.0;

pub(crate) fn slivers(site: &Site) -> Vec<Finding<Kind>> {
    let on_sheet = |sheet: &Sheet| {
        let mut report = Report::new(site);
        let detail = format!("({})", site.rules.layer_name(sheet.layer));
        for p in &joined(site, sheet).polygons {
            for at in sharp_corners(&p.outline) {
                report.add(Kind::CopperSliver, None, &detail, at, Some(sheet.layer), &[]);
            }
        }
        report.found
    };
    site.sheets.par_iter().with_max_len(1).flat_map_iter(on_sheet).collect()
}

/// All copper of a layer.
fn joined(site: &Site, sheet: &Sheet) -> PolySet {
    let curves = Curves { max_error: ROUGH, fit: Fit::Inside };
    let mut all = PolySet::new();
    for thing in sheet.things.iter().filter(|t| t.has_copper) {
        // The cells of a table are there on their own.
        if !matches!(thing.item, Item::Table(..)) {
            all.append(site.outlines.polygons_with(thing.item, sheet.layer, 0, curves));
        }
    }
    for pour in &sheet.pours {
        pour.parts.iter().for_each(|p| all.append(p.polygons().clone()));
    }
    all.simplify();
    all
}

fn sharp_corners(ring: &Ring) -> Vec<Pt> {
    let (count, mut found) = (ring.len(), Vec::new());
    if count <= 5 {
        return found;
    }
    let is_tiny = |v: Pt| v.x.abs() < SHORTEST && v.y.abs() < SHORTEST;
    let mut i = 0;
    while i < count {
        let before = (i + count - 1) % count;
        let mut at = ring[i];
        let mut step = 1;
        while is_tiny(ring[before] - at) && step < count {
            at = ring[(i + step) % count];
            step += 1;
        }
        if step >= count {
            break;
        }
        let (mut after, mut ahead) = ((i + 1) % count, 1);
        while is_tiny(ring[after] - at) && ahead < count {
            after = (i + ahead) % count;
            ahead += 1;
        }
        if is_sharp(ring, before, at, after) {
            found.push(at);
        }
        i += step;
    }
    found
}

fn is_sharp(ring: &Ring, before: usize, at: Pt, after: usize) -> bool {
    let (p, q) = ((ring[before] - at).vec(), (ring[after] - at).vec());
    if p.x * q.x + p.y * q.y <= 0.0 || !leads_in(ring, before, after) {
        return false;
    }
    let square = |v: ecad_geom::Vec2| v.x * v.x + v.y * v.y;
    let (a, b, open) = (square(p), square(q), square((ring[after] - ring[before]).vec()));
    let twice_cos = ((open - a - b) / (a.sqrt() * b.sqrt())).abs();
    let is_pointed = twice_cos > 2.0 * SHARPEST.to_radians().cos();
    is_pointed && 2.0 - twice_cos > f64::from(f32::EPSILON) && open > WIDEST * WIDEST
}

/// Whether a line from one corner to another starts inside the outline.
fn leads_in(ring: &Ring, a: usize, b: usize) -> bool {
    let count = ring.len();
    let (before, next) = (ring[(a + count - 1) % count], ring[(a + 1) % count]);
    let (a, b) = (ring[a], ring[b]);
    let area = |p: Pt, q: Pt, r: Pt| {
        let side = |a: Nm, b: Nm| i128::from(a) - i128::from(b);
        side(q.y, p.y) * side(r.x, q.x) - side(q.x, p.x) * side(r.y, q.y)
    };
    if area(before, a, next) < 0 {
        area(a, b, next) >= 0 && area(a, before, b) >= 0
    } else {
        area(a, b, before) < 0 || area(a, next, b) < 0
    }
}
