//! Lines, areas and texts.

use super::Reader;
use super::lines::{Words, number};
use crate::design::*;
use ecad_geom::Vec2;

const STYLES: [&str; 4] = ["Regular", "Bold", "Italic", "Underline"];

/// How a font calls itself that is drawn with lines.
fn is_strokes(name: &str) -> bool {
    name.is_empty() || name.contains("Stroke Font") || name.eq_ignore_ascii_case("default")
}

/// The middle of a box that an arc's circle fits into, or none if the box is not a square.
fn middle(b: &[f64]) -> Vec2 {
    Vec2 { x: f64::midpoint(b[0], b[2]), y: f64::midpoint(b[1], b[3]) }
}

/// Which end of a text is at its place.
fn along(w: &mut Words) -> Along {
    let along = match w.peek() {
        Some("LEFT" | "DOWN") => Along::Start,
        Some("CENTER") => Along::Middle,
        Some("RIGHT" | "UP") => Along::End,
        _ => return Along::Start,
    };
    w.word();
    along
}

impl Reader {
    /// The corners of a line. An arc goes from the corner in its row to the next one.
    fn corners(&mut self, count: usize, origin: Vec2) -> Vec<Corner> {
        let mut out = Vec::new();
        for _ in 0..count {
            let Some(n) = self.lines.numbers(2) else { break };
            let at = origin + self.lines.point(n[0], n[1]);
            let arc = (n.len() >= 8).then(|| {
                let center = middle(&n[4..8]);
                let center = origin + self.lines.point(center.x, center.y);
                Arc { center, sweep: n[3] / 10.0 }
            });
            out.push(Corner { at, arc: arc.filter(|a| a.sweep != 0.0) });
        }
        out
    }

    /// A line that says what kind of piece follows, and the piece.
    pub fn piece(&mut self, origin: Vec2, tag: u32) -> Option<Piece> {
        let line = self.lines.peek()?.to_owned();
        let mut w = Words::new(&line);
        let name = w.word();
        let (kind, circle, closed) = match name {
            "OPEN" => (PieceKind::Line, false, false),
            "CLOSED" => (PieceKind::Line, false, true),
            "CIRCLE" => (PieceKind::Line, true, true),
            "COPOPN" => (PieceKind::Copper, false, false),
            "COPCLS" => (PieceKind::Copper, false, true),
            "COPCIR" => (PieceKind::Copper, true, true),
            "COPCUT" => (PieceKind::CopperHole, false, true),
            "COPCCO" => (PieceKind::CopperHole, true, true),
            "BRDCLS" | "BRDCUT" => (PieceKind::BoardHole, false, true),
            "BRDCIR" | "BRDCCO" => (PieceKind::BoardHole, true, true),
            "KPTCLS" => (PieceKind::Keepout, false, true),
            "KPTCIR" => (PieceKind::Keepout, true, true),
            "BASPNT" => (PieceKind::Base, false, false),
            "ARWLN1" | "ARWLN2" => (PieceKind::Arrow, false, false),
            "ARWHD1" | "ARWHD2" => (PieceKind::ArrowHead, false, false),
            "EXTLN1" | "EXTLN2" => (PieceKind::Extension, false, false),
            _ => return None,
        };
        let count = w.number()?;
        self.lines.next();
        let width = w.number().unwrap_or_default();
        let style = if self.styles { w.integer() } else { 0 };
        let layer = w.integer();
        let width = self.lines.length(width);
        let mut limits = Limits::default();
        let mut pin = None;
        if kind == PieceKind::Keepout {
            let letters = std::iter::from_fn(|| w.peek().is_some().then(|| w.word()));
            let letters: String = letters.collect();
            limits = if letters.is_empty() { Limits::all() } else { Limits::read(&letters, width) };
        } else {
            pin = w.number().filter(|n| *n >= 0.0).map(|n| n as usize);
        }
        // What the hatching of a keepout looks like.
        while self.lines.peek().is_some_and(|l| l.starts_with("KPTHATCHGRID")) {
            self.lines.next();
        }
        let corners = self.corners(count.clamp(0.0, 1e7) as usize, origin);
        while self.lines.peek().is_some_and(|l| l.starts_with("KPTHATCHGRID")) {
            self.lines.next();
        }
        let shape = match (circle, corners.as_slice()) {
            (true, [a, b, ..]) => {
                let center =
                    Vec2 { x: f64::midpoint(a.at.x, b.at.x), y: f64::midpoint(a.at.y, b.at.y) };
                Shape::Circle { center, radius: (b.at - a.at).length() / 2.0 }
            }
            _ => Shape::Path { corners, closed },
        };
        Some(Piece { kind, shape, width, style, layer, limits, pin, tag })
    }

    /// So many pieces, which can be in groups.
    pub fn pieces(&mut self, count: usize, origin: Vec2) -> Vec<Piece> {
        let mut out = Vec::new();
        let mut tag = 0;
        while out.len() < count || self.lines.peek().is_some_and(|l| l.starts_with("TAG ")) {
            let Some(line) = self.lines.peek() else { break };
            if line.starts_with("TAG ") {
                let opens = line.split_whitespace().nth(4) == Some("1");
                self.tags += u32::from(opens);
                tag = if opens { self.tags } else { 0 };
                self.lines.next();
                continue;
            }
            let Some(piece) = self.piece(origin, tag) else { break };
            out.push(piece);
        }
        out
    }

    /// What comes after the kind of an item: a place, and how many pieces it has.
    pub fn item(&mut self, name: &str, kind: &str, w: &mut Words) -> Option<Item> {
        let (x, y) = (w.number()?, w.number()?);
        let count = w.number()? as usize;
        let origin = self.lines.point(x, y);
        let mut rest = Vec::new();
        while w.peek().is_some() {
            rest.push(w.word());
        }
        let reuse = self.reuse();
        let kind_of = match kind {
            "BOARD" => ItemKind::Board,
            "COPPER" => ItemKind::Copper,
            "COPCUT" => ItemKind::CopperHole,
            k if k.contains("KEEPOUT") || k.starts_with("RESTRICT") => ItemKind::Keepout,
            _ => ItemKind::Lines,
        };
        let mut pieces = self.pieces(count, origin);
        if kind_of == ItemKind::Keepout {
            // Kinds of areas that have their own names forbid one thing only.
            let only = match kind {
                "RESTRICTVIA" => Limits { vias: true, ..Limits::default() },
                "RESTRICTROUTE" => Limits { tracks: true, copper: true, ..Limits::default() },
                "PLACEMENT_KEEPOUT" => Limits { parts: true, ..Limits::default() },
                _ => Limits::all(),
            };
            for p in &mut pieces {
                if p.kind != PieceKind::Keepout {
                    p.kind = PieceKind::Keepout;
                    p.limits = only;
                }
            }
        }
        let mut texts = Vec::new();
        while self.at_text() {
            texts.extend(self.text(origin));
        }
        // The last word is the net, unless it is the number of texts.
        let net = rest.last().filter(|_| rest.len() > 1 && kind_of != ItemKind::Lines);
        let net = net.filter(|n| number(n) != Some(texts.len() as f64)).map(|n| (*n).to_owned());
        Some(Item { name: name.to_owned(), kind: kind_of, pieces, texts, net, reuse })
    }

    /// The name of the copy of a reused circuit that a thing belongs to.
    pub fn reuse(&mut self) -> Option<String> {
        if !self.lines.peek()?.starts_with(".REUSE.") {
            return None;
        }
        let line = self.lines.next()?;
        Some(line.split_whitespace().nth(1)?.to_owned())
    }

    /// Whether the next line is the place and look of a text.
    pub fn at_text(&mut self) -> bool {
        let line = self.lines.peek().unwrap_or_default();
        let mut words = line.split_whitespace();
        (0..6).all(|_| words.next().and_then(number).is_some())
    }

    /// The place and the look of a text or label, without the font and the text.
    fn look(&mut self, w: &mut Words, origin: Vec2) -> Option<(Text, bool)> {
        let at = (w.number()?, w.number()?);
        let angle = w.number()?;
        let layer = w.number()? as i32;
        let height = w.number()?;
        let width = w.number().unwrap_or_default();
        let mut out = Text {
            at: origin + self.lines.point(at.0, at.1),
            angle,
            layer,
            height: self.lines.length(height),
            width: self.lines.length(width),
            ..Text::default()
        };
        out.mirrored = !w.is("N") && w.is("M");
        out.across = along(w);
        out.up = along(w);
        let upright = matches!(w.peek(), Some("ORTHO" | "ANGLED"));
        Some((out, upright))
    }

    /// The font of a text, if the next line says one.
    fn font(&mut self, text: &mut Text) {
        let line = self.lines.peek().unwrap_or_default().to_owned();
        let word = line.split([' ', ',']).next().unwrap_or_default();
        let styled = word.split(['+', '|', '-']).any(|w| STYLES.contains(&w));
        if !styled || (!self.fonts && !line.contains('<')) {
            return;
        }
        self.lines.next();
        let name = line.split_once(' ').map_or("", |l| l.1);
        let name = match (name.find('<'), name.rfind('>')) {
            (Some(a), Some(b)) if a < b => &name[a + 1..b],
            _ => name,
        };
        text.bold = line.contains("Bold");
        text.italic = line.contains("Italic");
        text.font = (!is_strokes(name.trim())).then(|| name.trim().to_owned());
    }

    /// A text with its place, look and font.
    pub fn text(&mut self, origin: Vec2) -> Option<Text> {
        let line = self.lines.next()?;
        let (mut text, _) = self.look(&mut Words::new(&line), origin)?;
        self.reuse();
        self.font(&mut text);
        let raw = self.lines.raw();
        // EasyEDA writes line breaks in this way.
        text.text = raw.replace("\\n", "\n").trim_end().to_owned();
        Some(text)
    }

    /// Where an attribute is written.
    pub fn label(&mut self) -> Option<Label> {
        let line = self.lines.peek()?.to_owned();
        let mut w = Words::new(&line);
        let show = match w.word() {
            "NONE" => Show::Nothing,
            "VALUE" => Show::Value,
            "NAME" | "FULL_NAME" => Show::Name,
            "FULL" | "BOTH" | "FULL_BOTH" | "NAME_VALUE" => Show::Both,
            _ => return None,
        };
        let (mut look, upright) = self.look(&mut w, Vec2::default())?;
        self.lines.next();
        self.font(&mut look);
        look.text = self.lines.raw().trim().to_owned();
        Some(Label { look, show, upright })
    }
}
