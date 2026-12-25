//! The silkscreen that the program makes for the films: a copy of the drawings and texts of all
//! layers for it, cut where pads are, with texts moved aside. Only one of the two can stay.

use super::Converter;
use super::layers::AUTOSILK;
use crate::allegro::blocks::{Block, On};
use ecad_geom::Pt;
use ecad_import::Level;
use ecad_import::board::{Layer, Text};

/// Texts are not moved further than this.
const REACH: f64 = 10e6;

#[derive(Debug, Default)]
pub struct Silk {
    texts: Vec<Text>,
    lines: usize,
}

impl Converter<'_> {
    /// Puts something aside that is on such a layer. `false` if it is on another one.
    pub fn is_silk_copy(&mut self, on: On, b: &Block) -> bool {
        let side = AUTOSILK.iter().position(|own| *own == on);
        let Some(side) = side.filter(|i| self.layers.autosilk[*i]) else { return false };
        match b {
            Block::Text(t) => {
                let text = self.text(t, [Layer::F_SILK, Layer::B_SILK][side]);
                self.silk.texts.extend(text);
            }
            _ => self.silk.lines += 1,
        }
        true
    }

    /// References go where the program has put them, and texts that nothing else has stay.
    pub fn silk_copies(&mut self) {
        let silk = std::mem::take(&mut self.silk);
        if silk.lines + silk.texts.len() == 0 {
            return;
        }
        let near = |a: Pt, b: Pt| (a - b).vec().length() < REACH;
        for t in silk.texts {
            let mut found = false;
            for f in &mut self.board.footprints {
                let at = f.local(t.position);
                let fields = f.fields.iter_mut().map(|f| &mut f.text);
                let mut own = fields.chain(&mut f.texts).filter(|o| {
                    o.visible && o.layer == t.layer && o.text == t.text && near(o.position, at)
                });
                if let Some(o) = own.next() {
                    // All that tell which part it is have only one place.
                    if own.next().is_none() && o.text.chars().any(|c| c.is_ascii_digit()) {
                        (o.position, o.angle, o.size) = (at, t.angle, t.size);
                        (o.h_align, o.v_align, o.mirror) = (t.h_align, t.v_align, t.mirror);
                    }
                    found = true;
                    break;
                }
            }
            let same =
                |o: &Text| o.layer == t.layer && o.text == t.text && near(o.position, t.position);
            if !found && !self.board.texts.iter().any(same) {
                self.board.texts.push(t);
            }
        }
        let text = "The copy of the silkscreen that the program makes for the films (AUTOSILK) is left out, as the drawings it was made of are here";
        self.report.add(Level::Info, text);
    }
}
