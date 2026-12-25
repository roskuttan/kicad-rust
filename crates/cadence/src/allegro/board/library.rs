//! Footprints that are files of their own.

use super::draw::usual_width;
use super::layers::class;
use super::parts::hidden;
use super::{Converted, Converter, blocks};
use crate::allegro::blocks::{Block, Key};
use crate::allegro::file::File;
use ecad_import::Rules;
use ecad_import::board::*;

/// The footprint in a file. The program calls it by the name of the file.
pub fn footprint(file: &File, name: &str) -> Converted {
    let mut c = Converter::new(file);
    let mut f = Footprint { key: name.to_owned(), name: name.to_owned(), ..Footprint::default() };
    f.fields = vec![hidden("Reference", "", false), hidden("Value", name, false)];
    for (_, b) in file.all() {
        let Block::Pin(p) = b else { continue };
        let Some(Block::Stack(s)) = file.get(p.stack) else {
            let text = "Pads whose padstack is missing in the file";
            c.report.item(ecad_import::Level::Lost, text, name);
            continue;
        };
        // The number is a text on the drawing.
        c.drawn.insert(p.text);
        let number = match file.get(p.text) {
            Some(Block::Text(t)) => match file.get(t.letters) {
                Some(Block::Letters(l)) => l.trim(),
                _ => "",
            },
            _ => "",
        };
        let pad = blocks::Pad { name: 0, at: p.at, stack: p.stack, flags: 0, angle: p.angle };
        f.pads.extend(c.pad(s, number, &pad, 0));
    }
    let head = &file.head;
    let mut all: Vec<(Key, &Block)> = Vec::new();
    for chain in [head.shapes, head.areas, head.graphics, head.texts, head.marks] {
        all.extend(file.chain(chain));
    }
    // Frames and notes around the drawing are not a part of it.
    all.retain(|(_, b)| {
        b.on().is_none_or(|on| !matches!(on.class, class::BOARD | class::DRAWING_FORMAT))
    });
    let (texts, others): (Vec<_>, Vec<_>) =
        all.into_iter().partition(|(_, b)| matches!(b, Block::Text(_)));
    c.texts(&mut f, texts);
    let mut bounds = Vec::new();
    for (key, b) in others {
        c.part_drawing(&mut f, key, b, &mut bounds);
    }
    c.courtyards(&mut f, bounds);
    f.models.extend(c.model(name, head.texts.first, head.texts.end));
    c.finish(&mut f);
    let reference = &mut f.fields[0].text;
    reference.text = "REF**".to_owned();
    if reference.layer == Layer::F_FAB {
        // It has no name on the silkscreen.
        reference.layer = Layer::F_SILK;
        reference.thickness = Some(usual_width(Layer::F_SILK));
    }
    reference.visible = true;
    c.board.footprints.push(f);
    Converted { board: c.board, rules: Rules::default(), models: c.models, report: c.report }
}
