//! How tall the parts of a board are.

use crate::made::{Plan, millimetres};
use crate::{Finder, Source, Space};
use ecad_board::{Board, Layer};
use ecad_library::Places;
use std::collections::HashMap;
use std::path::Path;
use std::sync::{LazyLock, Mutex};

/// How far a part reaches up from its side of the board.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Height {
    /// In millimetres. 0 for footprints that stand for no part.
    pub mm: f64,
    /// Nothing says how tall it is, so this comes from how wide it is. A field `Height` settles it.
    pub is_guess: bool,
}

/// Around a model, in its own coordinates.
type Bounds = Option<[[f32; 3]; 2]>;

/// Large models take seconds to read, and boards are asked for this many times while they are made.
static KNOWN: LazyLock<Mutex<HashMap<Source, Bounds>>> = LazyLock::new(Mutex::default);

/// The height of the part of each footprint: what its field `Height` says, or else its 3D models, or
/// the body that is made for parts without one.
pub fn heights(board: &Board) -> Vec<Height> {
    let folder = board.path.parent().unwrap_or(Path::new("."));
    let space = Space::new(board, &mut Finder::new(Places::of_user(folder)));
    let mut out = vec![Height::default(); board.footprints.len()];
    let half = space.stack.thickness / 2.0;
    for part in &space.parts {
        let f = &board.footprints[part.footprint as usize];
        let height = &mut out[part.footprint as usize];
        if let Some(mm) = f.field("Height").and_then(written) {
            *height = Height { mm: f64::from(mm), is_guess: false };
            continue;
        }
        let Some(source) = &part.source else { continue };
        let Some([a, b]) = bounds(board, source, space.stack.thickness) else { continue };
        let up = if f.side == Layer::B_CU { -1.0 } else { 1.0 };
        for i in 0..8 {
            let corner = [0, 1, 2].map(|k| if i >> k & 1 == 0 { a[k] } else { b[k] });
            let mm = f64::from(up * part.place.point(corner)[2] - half);
            height.mm = height.mm.max((mm * 100.0).round() / 100.0);
        }
        let is_made = matches!(source, Source::Made(..));
        height.is_guess = is_made && Plan::new(f, space.stack.thickness).is_some_and(|p| p.is_guess());
    }
    out
}

/// The field may leave out the unit.
fn written(text: &str) -> Option<f32> {
    millimetres(text).or_else(|| millimetres(&format!("{text}mm")))
}

fn bounds(board: &Board, source: &Source, thickness: f32) -> Bounds {
    let known = |all: &HashMap<Source, Bounds>| all.get(source).copied();
    if let Some(found) = KNOWN.lock().ok().and_then(|all| known(&all)) {
        return found;
    }
    let found = match source {
        Source::Made(footprint, _) => {
            let f = board.footprints.get(*footprint as usize);
            f.and_then(|f| Plan::new(f, thickness)).and_then(|p| p.solid().bounds())
        }
        Source::Embedded(name, _) => {
            let bytes = ecad_project::embedded_file(&board.doc, name);
            crate::shelf::read(source, bytes, None).ok().and_then(|s| s.bounds())
        }
        _ => crate::shelf::read(source, None, None).ok().and_then(|s| s.bounds()),
    };
    // The number of a footprint, or a file without a check sum, says nothing on another board.
    let is_named = match source {
        Source::Made(..) => false,
        Source::Embedded(_, sum) => !sum.is_empty(),
        _ => true,
    };
    if is_named
        && let Ok(mut all) = KNOWN.lock()
    {
        all.insert(source.clone(), found);
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_how_tall_parts_are() {
        let part = |lib: &str, side: &str, more: &str| {
            format!(
                "(footprint \"{lib}\" (layer \"{side}.Cu\") (at 5 5) {more} \
                 (fp_rect (start -5 -4) (end 5 4) (stroke (width 0.1) (type solid)) (layer \"{side}.Fab\")) \
                 (pad \"1\" smd rect (at -4 0) (size 1 1) (layers \"{side}.Cu\")) \
                 (pad \"2\" smd rect (at 4 0) (size 1 1) (layers \"{side}.Cu\")))"
            )
        };
        let model = "(model \"${KICAD10_3DMODEL_DIR}/Resistor_SMD.3dshapes/R_0603_1608Metric.step\")";
        let field = "(property \"Height\" \"7.5 mm\" (at 0 0) (layer \"F.Fab\"))";
        let board = Board::parse(format!(
            "(kicad_pcb (version 20240108) (general (thickness 1.6)) (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal)) \
             {} {} {} {} (footprint \"a:hole\" (layer \"F.Cu\") (at 1 1)))",
            part("own:thing", "F", ""),
            part("own:thing", "F", field),
            part("Resistor_SMD:R_0603", "F", model),
            part("Resistor_SMD:R_0603", "B", model),
        ))
        .unwrap();
        let all = heights(&board);
        assert!(all[0].is_guess && all[0].mm > 1.0, "{all:?}");
        assert_eq!(all[1], Height { mm: 7.5, is_guess: false });
        assert!((all[2].mm - 0.45).abs() < 0.06 && !all[2].is_guess, "{all:?}");
        assert_eq!(all[2], all[3]);
        assert_eq!(all[4], Height::default());
    }
}
