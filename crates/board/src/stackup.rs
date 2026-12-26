//! What a board is made of, as the file has it.

use crate::{Edit, EditError};
use ecad_geom::{Nm, format_mm};
use ecad_sexpr::{Doc, Error};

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

impl Edit<'_> {
    /// Says what the board is made of, see [`set_stackup`].
    pub fn set_stackup(&mut self, stackup: &str, thickness: Nm) -> Result<(), EditError> {
        Ok(set_stackup(&mut self.board.doc, stackup, thickness)?)
    }
}

#[cfg(test)]
mod tests {
    use crate::{BLANK, Board};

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
