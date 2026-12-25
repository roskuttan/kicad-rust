use super::parts::reference;
use super::{Converter, Owner, angle};
use crate::names;
use crate::records::{self, TextKind};
use ecad_geom::{HAlign, Nm, Pt, VAlign, pt};
use ecad_import::Level;
use ecad_import::board::*;

/// Windows measures letters from the top of the tallest one to the bottom of the lowest one,
/// KiCad by a part of the size of the font. This says how large the font has to be for a line of
/// the given height, for some common fonts.
pub fn font_scale(font: &str) -> f64 {
    let font = font.to_lowercase();
    let known = [
        ("arial narrow", 0.63),
        ("arial black", 0.507),
        ("arial", 0.63),
        ("times new roman", 0.645),
        ("courier new", 0.63),
        ("verdana", 0.588),
        ("tahoma", 0.592),
        ("segoe ui", 0.537),
        ("calibri", 0.585),
        ("consolas", 0.61),
        ("microsoft sans serif", 0.63),
        ("trebuchet", 0.615),
        ("georgia", 0.629),
    ];
    known.iter().find(|k| font.contains(k.0)).map_or(0.6, |k| k.1)
}

pub fn scaled(v: Nm, k: f64) -> Nm {
    (v as f64 * k).round() as Nm
}

/// The text without its variables, as nobody knows how long they become.
fn without_variables(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(start) = rest.find("${") {
        out += &rest[..start];
        rest = rest[start..].split_once('}').map_or("", |r| r.1);
    }
    out + rest
}

impl Converter<'_> {
    pub fn read_texts(&mut self) {
        let doc = self.doc;
        for t in &doc.texts {
            let owner = self.owner(t.head.component);
            if let (Owner::Part(i), true) = (owner, t.is_designator || t.is_comment) {
                self.part_text(t, i);
                continue;
            }
            if t.text.trim().is_empty() {
                continue;
            }
            for l in self.layers_of(t.head.layer, "Texts") {
                if let TextKind::Barcode { code39 } = t.kind {
                    self.barcode(t, owner, l, code39);
                    continue;
                }
                let content = self.content(&t.text, owner);
                let text = self.text(t, owner, l, content);
                match owner {
                    Owner::Board => self.board.texts.push(text),
                    Owner::Part(i) => self.board.footprints[i].texts.push(text),
                }
            }
        }
    }

    /// The texts that show the reference and the value of a part.
    fn part_text(&mut self, t: &records::Text, part: usize) {
        let place = self.layers.get(t.head.layer);
        let layer = place.unwrap_or(if self.board.footprints[part].back {
            Layer::B_FAB
        } else {
            Layer::F_FAB
        });
        let key = if t.is_designator { "NAMEON" } else { "COMMENTON" };
        let shown = place.is_some() && self.doc.components[part].yes(key);
        let content = if t.is_designator { reference(&t.text) } else { self.value(&t.text, part) };
        let mut text = self.text(t, Owner::Part(part), layer, content);
        text.visible = shown;
        // These can not have a box.
        text.frame = None;
        self.board.footprints[part].fields[if t.is_designator { 0 } else { 1 }].text = text;
    }

    /// Comments may name a parameter of the part instead of saying something themselves.
    fn value(&mut self, text: &str, part: usize) -> String {
        if let Some(name) = text.strip_prefix('=') {
            let fields = &self.board.footprints[part].fields;
            let field = fields.iter().skip(2).find(|f| f.name.eq_ignore_ascii_case(name.trim()));
            if let Some(f) = field {
                return f.text.text.clone();
            }
        }
        self.content(text, Owner::Part(part))
    }

    fn content(&mut self, text: &str, owner: Owner) -> String {
        let variables = &mut self.variables;
        names::special_strings(text, owner != Owner::Board, |name| {
            if !variables.iter().any(|v| v.eq_ignore_ascii_case(name)) {
                variables.push(name.to_owned());
            }
        })
    }

    fn text(&self, t: &records::Text, owner: Owner, layer: Layer, content: String) -> Text {
        let outline_font = t.kind == TextKind::TrueType;
        let size =
            if outline_font { scaled(t.height, font_scale(&t.font)) } else { t.height }.max(1_000);
        let turned = angle(t.angle);
        let margin = if t.offset_border { t.offset } else { t.border };
        // Altium's box of the text hangs over its lower left corner, or lower right if mirrored.
        let mut at = t.position;
        let (mut width, mut height) = (t.size.x, t.height);
        if t.in_frame {
            at += pt(if t.mirrored { -margin } else { margin }, -margin);
            (width, height) = (t.size.x - 2 * margin, t.size.y - 2 * margin);
        } else if !outline_font {
            // The box is around the lines, the text is placed by their middle.
            width -= 2 * t.stroke_width;
        }
        // Most texts fit into a line of their box. The others need the box to break them.
        let fits = |line: &str| ecad_text::advance(line, pt(size, size)) <= width;
        let boxed = t.in_frame
            && !t.inverted
            && t.size.x > 0
            && t.size.y > 0
            && !without_variables(&content).lines().all(fits);
        if t.mirrored {
            width = -width;
        }
        let (column, row) = ((t.justification - 1) / 3, (t.justification - 1) % 3);
        let h_align = [HAlign::Left, HAlign::Center, HAlign::Right][column as usize];
        let v_align = [VAlign::Top, VAlign::Center, VAlign::Bottom][row as usize];
        at.x += [0, width / 2, width][column as usize];
        at.y -= [height, height / 2, 0][row as usize];
        // The two programs put the lines of a text in slightly different places.
        let shift = if outline_font { [-0.016, 0.085, 0.17] } else { [-0.0407, 0.0355, 0.1225] };
        at.y += scaled(size, shift[row as usize]);
        let turn = |p: Pt| self.local(owner, (p - t.position).rotated(turned) + t.position);

        let frame = boxed.then(|| {
            let left = t.position.x - if t.mirrored { t.size.x } else { 0 };
            let (top, right, bottom) = (t.position.y - t.size.y, left + t.size.x, t.position.y);
            let corners =
                [pt(left, top), pt(right, top), pt(right, bottom), pt(left, bottom)].map(turn);
            Frame { corners, margin, border: None }
        });
        Text {
            angle: turned,
            knockout: t.inverted,
            size: pt(size, size),
            thickness: (!outline_font && t.stroke_width > 0).then_some(t.stroke_width),
            bold: outline_font && t.bold,
            italic: outline_font && t.italic,
            mirror: t.mirrored,
            h_align,
            v_align: if boxed { VAlign::Top } else { v_align },
            font: (outline_font && !t.font.is_empty()).then(|| t.font.clone()),
            frame,
            locked: t.head.locked(),
            ..Text::new(content, turn(at), layer)
        }
    }

    fn barcode(&mut self, t: &records::Text, owner: Owner, layer: Layer, code39: bool) {
        if t.size.x <= 0 || t.size.y <= 0 {
            self.report.item(Level::Lost, "Barcodes without a size", t.text.as_str());
            return;
        }
        let turned = angle(t.angle);
        let half = pt(if t.mirrored { -t.size.x / 2 } else { t.size.x / 2 }, -t.size.y / 2);
        let middle = half.rotated(turned) + t.position;
        let text = self.content(&t.text, owner);
        let b = Barcode {
            kind: if code39 { BarcodeKind::Code39 } else { BarcodeKind::Code128 },
            text,
            text_height: t.height.max(100_000),
            show_text: false,
            position: self.local(owner, middle),
            angle: (turned - self.part_angle(owner)).normalized(),
            size: t.size,
            layer,
            knockout: t.barcode_inverted,
            margin: t.barcode_margin,
        };
        match owner {
            Owner::Board => self.board.barcodes.push(b),
            Owner::Part(i) => self.board.footprints[i].barcodes.push(b),
        }
    }
}
