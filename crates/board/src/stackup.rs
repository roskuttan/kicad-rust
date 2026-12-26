//! What a board is made of, as the file has it.

use crate::{Edit, EditError, Layer};
use ecad_geom::{Nm, format_mm};
use ecad_sexpr::{Doc, Error, NodeId};

/// Puts a list such as `(stackup (layer "F.Cu" ...) ...)` into a board in place of the one it has,
/// and says how thick all of it is.
pub fn set_stackup(doc: &mut Doc, stackup: &str, thickness: Nm) -> Result<(), Error> {
    let root = doc.root();
    let new = doc.new_from_text(stackup)?;
    let after = |doc: &mut Doc, before: &str, name: &str| -> Result<_, Error> {
        if let Some(known) = doc.find(root, name) {
            return Ok(known);
        }
        let node = doc.new_from_text(&format!("({name})"))?;
        match doc.find(root, before).or(doc.args(root).next()) {
            Some(before) => doc.insert_after(before, node),
            None => doc.append(root, node),
        }
        Ok(node)
    };
    let general = after(doc, "generator", "general")?;
    let setup = after(doc, "layers", "setup")?;
    doc.remove_where(setup, |doc, n| doc.head(n) == Some("stackup"));
    match doc.children(setup).next() {
        // It comes before the other settings.
        Some(head) => doc.insert_after(head, new),
        None => doc.append(setup, new),
    }
    let thickness = format_mm(thickness);
    let old = doc.find(general, "thickness").and_then(|n| doc.arg(n, 0));
    match old {
        Some(old) => doc.set_atom(old, &thickness),
        None => {
            let node = doc.new_from_text(&format!("(thickness {thickness})"))?;
            doc.append(general, node);
        }
    }
    Ok(())
}

fn stackup(doc: &Doc) -> Option<NodeId> {
    doc.find(doc.find(doc.root(), "setup")?, "stackup")
}

/// Whether somebody chose what a board is made of. A list that was only made to hold a colour does
/// not name any material.
pub fn has_chosen_stack(doc: &Doc) -> bool {
    stackup(doc).is_some_and(|s| doc.find_all(s, "layer").any(|l| doc.find(l, "material").is_some()))
}

/// The layers as they are, for a board that says nothing about them.
fn plain(doc: &Doc, thickness: Nm) -> String {
    let named = |n| doc.arg(n, 0).and_then(|a| Layer::from_name(&doc.text(a)));
    let all: Vec<Layer> = doc.find(doc.root(), "layers").map_or(Vec::new(), |l| doc.args(l).filter_map(named).collect());
    let mut copper: Vec<Layer> = all.iter().copied().filter(|l| l.is_copper()).collect();
    copper.sort_by_key(|l| l.copper_depth());
    const COPPER: Nm = 35_000;
    const MASK: Nm = 10_000;
    let count = copper.len().max(2) as Nm;
    let between = format_mm(((thickness - 2 * MASK - count * COPPER) / (count - 1)).max(COPPER));
    let one = |l: Layer, kind: &str, high: Nm| {
        let high = if high > 0 { format!(" (thickness {})", format_mm(high)) } else { String::new() };
        if all.contains(&l) { format!(" (layer \"{}\" (type \"{kind}\"){high})", l.name()) } else { String::new() }
    };
    let mut out = "(stackup".to_owned() + &one(Layer::F_SILK, "Top Silk Screen", 0);
    out += &(one(Layer::F_PASTE, "Top Solder Paste", 0) + &one(Layer::F_MASK, "Top Solder Mask", MASK));
    for (i, &l) in copper.iter().enumerate() {
        if i > 0 {
            let kind = if i % 2 == copper.len() / 2 % 2 { "core" } else { "prepreg" };
            out += &format!(" (layer \"dielectric {i}\" (type \"{kind}\") (thickness {between}))");
        }
        out += &one(l, "copper", COPPER);
    }
    out += &(one(Layer::B_MASK, "Bottom Solder Mask", MASK) + &one(Layer::B_PASTE, "Bottom Solder Paste", 0));
    out + &one(Layer::B_SILK, "Bottom Silk Screen", 0) + " (copper_finish \"None\") (dielectric_constraints no))"
}

/// Paints the solder mask of both sides. White takes black letters, as nobody could read them
/// otherwise, and any other colour then takes white ones again.
pub fn set_mask_color(doc: &mut Doc, thickness: Nm, color: &str) -> Result<(), Error> {
    if stackup(doc).is_none() {
        let list = plain(doc, thickness);
        set_stackup(doc, &list, thickness)?;
    }
    let Some(list) = stackup(doc) else { return Ok(()) };
    let on = |doc: &Doc, l: Layer| doc.find_all(list, "layer").find(|&n| doc.arg(n, 0).is_some_and(|a| doc.text(a) == l.name()));
    let is_white = |doc: &Doc, n: NodeId| {
        doc.find(n, "color").and_then(|c| doc.arg(c, 0)).is_some_and(|c| doc.text(c).eq_ignore_ascii_case("White"))
    };
    for (mask, silk) in [(Layer::F_MASK, Layer::F_SILK), (Layer::B_MASK, Layer::B_SILK)] {
        let Some(mask) = on(doc, mask) else { continue };
        let was_white = is_white(doc, mask);
        paint(doc, mask, color)?;
        let letters = match (was_white, color.eq_ignore_ascii_case("White")) {
            (false, true) => "Black",
            (true, false) => "White",
            _ => continue,
        };
        if let Some(silk) = on(doc, silk) {
            paint(doc, silk, letters)?;
        }
    }
    Ok(())
}

fn paint(doc: &mut Doc, layer: NodeId, color: &str) -> Result<(), Error> {
    if let Some(old) = doc.find(layer, "color").and_then(|c| doc.arg(c, 0)) {
        doc.set_str(old, color);
        return Ok(());
    }
    let new = doc.new_from_text("(color \"\")")?;
    if let Some(word) = doc.arg(new, 0) {
        doc.set_str(word, color);
    }
    match doc.find(layer, "type") {
        Some(kind) => doc.insert_after(kind, new),
        None => doc.append(layer, new),
    }
    Ok(())
}

impl Edit<'_> {
    /// Paints the solder mask of both sides, see [`set_mask_color`].
    pub fn set_mask_color(&mut self, color: &str) -> Result<(), EditError> {
        let thickness = self.board.thickness;
        Ok(set_mask_color(&mut self.board.doc, thickness, color)?)
    }

    /// Says what the board is made of, see [`set_stackup`].
    pub fn set_stackup(&mut self, stackup: &str, thickness: Nm) -> Result<(), EditError> {
        Ok(set_stackup(&mut self.board.doc, stackup, thickness)?)
    }
}

#[cfg(test)]
mod tests {
    use crate::{BLANK, Board};

    #[test]
    fn a_colour_changes_nothing_else() {
        let mut board = Board::parse(BLANK).unwrap();
        let before = board.doc.write(Default::default());
        let colors = |b: &Board| b.doc.write(Default::default()).matches("(color \"Black\")").count();
        board.edit("Colour", |e| e.set_mask_color("Black")).unwrap();
        assert_eq!((board.thickness, colors(&board)), (1_600_000, 2));
        // The layers are still open.
        assert!(!super::has_chosen_stack(&board.doc));
        board.edit("Colour", |e| e.set_mask_color("White")).unwrap();
        assert_eq!(colors(&board), 2, "the letters");
        board.edit("Colour", |e| e.set_mask_color("Green")).unwrap();
        assert_eq!(colors(&board), 0);
        assert_eq!(board.doc.write(Default::default()).matches("(stackup").count(), 1);
        (0..3).for_each(|_| drop(board.undo()));
        assert_eq!(board.doc.write(Default::default()), before);
    }

    #[test]
    fn a_stack_can_be_taken_back() {
        let mut board = Board::parse(BLANK).unwrap();
        let before = board.doc.write(Default::default());
        let list = "(stackup (layer \"F.Cu\" (type \"copper\") (thickness 0.035)))";
        board.edit("Layer stack", |e| e.set_stackup(list, 1_580_000)).unwrap();
        assert_eq!(board.thickness, 1_580_000);
        let text = board.doc.write(Default::default());
        assert!(text.contains("(stackup") && text.contains("(thickness 1.58)"), "{text}");
        board.edit("Again", |e| e.set_stackup(list, 1_000_000)).unwrap();
        assert_eq!(board.doc.write(Default::default()).matches("(stackup").count(), 1);
        board.undo();
        board.undo();
        assert_eq!((board.thickness, board.doc.write(Default::default())), (1_600_000, before));
    }
}
