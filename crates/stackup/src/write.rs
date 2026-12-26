//! Writes a choice into a board, the way KiCad keeps it.

use crate::builds::{MASK, Ply, is_soft};
use crate::offer::Choice;
use crate::order::Purpose;
use ecad_board::{Board, Layer};
use ecad_sexpr::{Doc, NodeId};

/// Copper takes the mask on it to this loss, as KiCad's list of masks has it.
const MASK_LOSS: f64 = 0.02;

/// The same board with the layers of a choice. Its inner layers are replaced, so there must not be
/// anything on them yet. `is_controlled` tells the maker that tracks have an impedance to meet.
pub fn with_layers(board: &Board, choice: &Choice, is_controlled: bool) -> Board {
    let mut doc = board.doc.clone();
    if set_layers(&mut doc, choice).is_none() || set_stack(&mut doc, choice, is_controlled).is_none() {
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

fn set_stack(doc: &mut Doc, choice: &Choice, is_controlled: bool) -> Option<()> {
    let root = doc.root();
    let node = doc.new_from_text(&text(doc, choice, is_controlled)).ok()?;
    let setup = match doc.find(root, "setup") {
        Some(setup) => setup,
        None => {
            let setup = doc.new_from_text("(setup)").ok()?;
            let layers = doc.find(root, "layers")?;
            doc.insert_after(layers, setup);
            setup
        }
    };
    doc.remove_where(setup, |doc, n| doc.head(n) == Some("stackup"));
    match doc.args(setup).next() {
        // It comes first there.
        Some(_) => {
            let head = doc.children(setup).next()?;
            doc.insert_after(head, node);
        }
        None => doc.append(setup, node),
    }
    let thickness = number(thickness(choice));
    if let Some(n) = doc.find(root, "general").and_then(|n| doc.find(n, "thickness")).and_then(|n| doc.arg(n, 0)) {
        doc.set_atom(n, &thickness);
    }
    Some(())
}

/// With the masks, as KiCad counts it.
fn thickness(choice: &Choice) -> f64 {
    let build = &choice.build;
    let copper: f64 = (0..build.layers()).map(|i| build.copper_of(i)).sum();
    copper + build.between.iter().flatten().map(|p| p.height).sum::<f64>() + 2.0 * MASK.height
}

fn text(doc: &Doc, choice: &Choice, is_controlled: bool) -> String {
    let mut out = String::from("(stackup");
    let has = |l: Layer| {
        let mut all = doc.find(doc.root(), "layers").into_iter().flat_map(|n| doc.args(n));
        all.any(|n| doc.arg(n, 0).is_some_and(|a| doc.text(a) == l.name()))
    };
    let outside = |out: &mut String, l: Layer, kind: &str, rest: &str| {
        if has(l) {
            *out += &format!(" (layer \"{}\" (type \"{kind}\"){rest})", l.name());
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
    let controlled = if is_controlled { "yes" } else { "no" };
    out + &format!(" (copper_finish \"None\") (dielectric_constraints {controlled}))")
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
