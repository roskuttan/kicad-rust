//! Writes a choice into a board, the way KiCad keeps it.

use crate::builds::{MASK, Ply, is_soft};
use crate::offer::Choice;
use crate::order::Purpose;
use ecad_board::{Board, Layer, set_stackup};
use ecad_geom::{MM, Nm};
use ecad_sexpr::{Doc, NodeId};

/// As KiCad's list of masks has it.
const MASK_LOSS: f64 = 0.02;

/// The same board with the layers of a choice. Its inner layers are replaced, so there must not be
/// anything on them yet.
pub fn with_layers(board: &Board, choice: &Choice) -> Board {
    let mut doc = board.doc.clone();
    let layers = set_layers(&mut doc, choice);
    let (stackup, thickness) = stackup(&doc, choice);
    if layers.is_none() || set_stackup(&mut doc, &stackup, thickness).is_err() {
        return board.clone();
    }
    Board::open_as(&board.path, doc.write(Default::default())).unwrap_or_else(|_| board.clone())
}

fn set_layers(doc: &mut Doc, choice: &Choice) -> Option<()> {
    let list = doc.find(doc.root(), "layers")?;
    let layer = |doc: &Doc, n: NodeId| doc.arg(n, 0).and_then(|a| Layer::from_name(&doc.text(a)));
    let is_inner = |l: Layer| l.is_copper() && !l.is_outer_copper();
    doc.remove_where(list, |doc, n| layer(doc, n).is_some_and(is_inner));
    let on = |doc: &Doc, l: Layer| doc.args(list).find(|&n| layer(doc, n) == Some(l));
    let (mut last, back) = (on(doc, Layer::F_CU)?, on(doc, Layer::B_CU)?);
    // Since KiCad 9 the back has number 2 and the inner layers have what follows.
    let is_new = doc.head(back) == Some("2");
    for (i, purpose) in choice.order.iter().enumerate().take(choice.order.len() - 1).skip(1) {
        let number = if is_new { 2 * i + 2 } else { i };
        let kind = match purpose {
            Purpose::Tracks => "signal".to_owned(),
            Purpose::Ground => format!("power \"L{} GND\"", i + 1),
            Purpose::Supply => format!("power \"L{} PWR\"", i + 1),
        };
        let node = doc.new_from_text(&format!("({number} \"In{i}.Cu\" {kind})")).ok()?;
        doc.insert_after(last, node);
        last = node;
    }
    Some(())
}

/// The list of materials for a board, and how thick that is with the masks, as KiCad counts it.
/// For [`ecad_board::Edit::set_stackup`].
pub fn stackup(doc: &Doc, choice: &Choice) -> (String, Nm) {
    let build = &choice.build;
    let copper: f64 = (0..build.layers()).map(|i| build.copper_of(i)).sum();
    let between: f64 = build.between.iter().flatten().map(|p| p.height).sum();
    let thickness = copper + between + 2.0 * MASK.height;
    (text(doc, choice), (thickness * f64::from(MM)).round() as Nm)
}

/// What the list that a board has says about something, such as the colour of a layer.
fn old_word(doc: &Doc, layer: Option<Layer>, name: &str) -> Option<String> {
    let mut at = doc.find(doc.find(doc.root(), "setup")?, "stackup")?;
    if let Some(l) = layer {
        let is_it = |n: &NodeId| doc.arg(*n, 0).is_some_and(|a| doc.text(a) == l.name());
        at = doc.find_all(at, "layer").find(is_it)?;
    }
    let word = doc.text(doc.arg(doc.find(at, name)?, 0)?).into_owned();
    (!word.contains(['"', '\\'])).then_some(word)
}

fn text(doc: &Doc, choice: &Choice) -> String {
    let mut out = String::from("(stackup");
    let has = |l: Layer| {
        let mut all = doc.find(doc.root(), "layers").into_iter().flat_map(|n| doc.args(n));
        all.any(|n| doc.arg(n, 0).is_some_and(|a| doc.text(a) == l.name()))
    };
    let outside = |out: &mut String, l: Layer, kind: &str, rest: &str| {
        if has(l) {
            // Colours have nothing to do with the choice, so they stay.
            let color = old_word(doc, Some(l), "color").map(|c| format!(" (color \"{c}\")"));
            let color = color.unwrap_or_default();
            *out += &format!(" (layer \"{}\" (type \"{kind}\"){color}{rest})", l.name());
        }
    };
    let mask = format!(
        " (thickness {}) (material \"Epoxy\") (epsilon_r {}) (loss_tangent {MASK_LOSS})",
        number(MASK.height),
        number(MASK.permittivity),
    );
    outside(&mut out, Layer::F_SILK, "Top Silk Screen", "");
    outside(&mut out, Layer::F_PASTE, "Top Solder Paste", "");
    outside(&mut out, Layer::F_MASK, "Top Solder Mask", &mask);
    for (i, layer) in choice.copper().iter().enumerate() {
        if i > 0 {
            let plies = &choice.build.between[i - 1];
            let kind = if is_soft(plies) { "prepreg" } else { "core" };
            let sheets: Vec<String> = plies.iter().map(sheet).collect();
            out += &format!(" (layer \"dielectric {i}\" (type \"{kind}\") {})", sheets.join(" addsublayer "));
        }
        let copper = number(choice.build.copper_of(i));
        out += &format!(" (layer \"{}\" (type \"copper\") (thickness {copper}))", layer.name());
    }
    outside(&mut out, Layer::B_MASK, "Bottom Solder Mask", &mask);
    outside(&mut out, Layer::B_PASTE, "Bottom Solder Paste", "");
    outside(&mut out, Layer::B_SILK, "Bottom Silk Screen", "");
    let controlled = if choice.is_controlled { "yes" } else { "no" };
    let finish = old_word(doc, None, "copper_finish").unwrap_or_else(|| "None".to_owned());
    out + &format!(" (copper_finish \"{finish}\") (dielectric_constraints {controlled}))")
}

fn sheet(ply: &Ply) -> String {
    let material = match ply.kind {
        "core" => "FR-4 core",
        kind => kind,
    };
    format!(
        "(thickness {}) (material \"{material}\") (epsilon_r {}) (loss_tangent {})",
        number(ply.height),
        number(ply.permittivity),
        number(ply.loss),
    )
}

/// Without digits that say nothing.
fn number(value: f64) -> String {
    let text = format!("{value:.4}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}
