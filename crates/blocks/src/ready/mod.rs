//! Ready blocks: circuits that nearly every board needs, with values that are calculated for it.
//!
//! [`usb_c`] and [`supply`] work out a [`Ready`] block, which says for each part why it has its
//! value and where that comes from, and what has to be checked by a person. [`add`] puts it on a
//! sheet. All numbers about chips are from their datasheets, in `chips.rs`.

mod chips;
mod draw;
mod supply;
mod usb;
mod values;

pub use supply::{Supply, supply};
pub use usb::{UsbC, usb_c};

use crate::put::Put;
use crate::{Refusal, file_name, put};
use draw::Drawing;
use ecad_geom::Pt;
use ecad_schematic::{Design, Item, Nets, PinKind};
use std::path::Path;

/// A block that was worked out and is not on a sheet yet.
#[derive(Clone, Debug)]
pub struct Ready {
    pub title: String,
    /// What it does, in one line.
    pub summary: String,
    /// The parts, without references as long as it is not on a sheet.
    pub notes: Vec<Note>,
    /// What cannot be known from the datasheets, or was not asked.
    pub check: Vec<String>,
    drawing: Drawing,
}

/// Why a part is there.
#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub reference: String,
    pub role: &'static str,
    pub value: String,
    pub why: String,
}

impl Ready {
    fn new(
        title: String,
        summary: String,
        check: Vec<String>,
        mut drawing: Drawing,
        at: draw::At,
    ) -> Ready {
        let real = drawing.items.iter().filter(|i| !i.role.is_empty());
        let notes: Vec<Note> = real
            .map(|i| Note {
                reference: String::new(),
                role: i.role,
                value: i.value.clone(),
                why: i.why.clone(),
            })
            .collect();
        // The page explains itself, also to those who open it in another program.
        let mut words = summary.clone();
        for same in notes.chunk_by(|a, b| a == b) {
            let count = if same.len() > 1 { format!("{} x ", same.len()) } else { String::new() };
            let n = &same[0];
            words.push_str(&format!("\n- {}, {count}{}: {}", n.role, n.value, n.why));
        }
        if !check.is_empty() {
            words.push_str("\n\nTo check:");
            check.iter().for_each(|c| words.push_str(&format!("\n- {c}")));
        }
        drawing.words = (words, at);
        Ready { title, summary, notes, check, drawing }
    }
}

/// Whether something on the net of this name says that it is a source.
fn has_source(design: &Design, name: &str) -> bool {
    let nets = Nets::new(design);
    let is_source = |item: &Item| match *item {
        Item::Pin { part, pin } => {
            let pin = design.pin(&design.parts[part as usize], pin as usize);
            pin.is_some_and(|p| p.kind == PinKind::PowerOut)
        }
        _ => false,
    };
    nets.all.iter().any(|n| n.name == name && n.items.iter().any(|(_, i)| is_source(i)))
}

/// Puts a ready block on a sheet, as a box with a page of its own, in one step to undo. Its pins
/// are not connected yet; only ground is, by its sign. Gives the notes with the references.
pub fn add(
    design: &mut Design,
    sheet: usize,
    ready: &Ready,
    near: Option<Pt>,
) -> Result<(Put, Vec<Note>), Refusal> {
    let parent = design.sheets[sheet].page;
    let folder = design.pages[parent].0.parent().unwrap_or(Path::new("")).to_owned();
    let stem = ready.title.clone();
    let path = std::iter::once(stem.clone())
        .chain((2..).map(|k| format!("{stem} {k}")))
        .map(|name| folder.join(file_name(&name)))
        .find(|path| design.can_add_page(path) && !path.exists())
        .unwrap_or_default();
    let flag = !has_source(design, "GND");
    let (page, order) = ready.drawing.page(&design.pages[parent].1, &path, flag)?;
    let new = vec![(path.clone(), page)];
    let put = put::add(design, sheet, &path, new, &ready.title, near)?;
    // Signs come after or between the parts, and have no note.
    let place =
        |item: usize| ready.drawing.items[..item].iter().filter(|i| !i.role.is_empty()).count();
    let mut notes = ready.notes.clone();
    for (reference, item) in put.parts.iter().zip(order) {
        if let Some(note) = notes.get_mut(place(item)) {
            note.reference = reference.clone();
        }
    }
    Ok((put, notes))
}
