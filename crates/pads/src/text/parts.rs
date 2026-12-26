//! Footprints, part types and parts.

use super::Reader;
use super::lines::{Words, number};
use crate::design::*;
use ecad_geom::Vec2;

impl Reader {
    /// The shape of a pad on one layer. The first row also says what the hole is like.
    fn copper(&mut self, stack: &mut Stack, via: bool) -> Option<()> {
        let line = self.lines.peek()?.to_owned();
        let mut w = Words::new(&line);
        let layer = w.number()? as i32;
        let size = w.number()?;
        let name = w.word();
        if name.is_empty() || number(name).is_some() {
            return None;
        }
        self.lines.next();
        let first = stack.rows.is_empty();
        let mut n = Vec::new();
        while let Some(x) = w.number() {
            n.push(x);
        }
        let plated = w.peek();
        let at = |i: usize| n.get(i).copied().unwrap_or_default();
        let unit = self.lines.unit;
        let finger = |round, corner| Form::Finger {
            round,
            angle: at(0),
            length: at(1) * unit,
            offset: at(2) * unit,
            corner,
        };
        // How many numbers the shape needs. In the first row the last one is the drill.
        let mut own = n.len();
        let drill = first && !via && !matches!(name, "RT" | "ST" | "RA" | "SA");
        let least = if matches!(name, "RF" | "OF") { 3 } else { 0 };
        if drill && n.len() > least {
            own -= 1;
            stack.drill = at(own) * unit;
            stack.plated = plated != Some("N");
            if plated.is_some() {
                w.word();
                if let (Some(angle), Some(length), offset) = (w.number(), w.number(), w.number()) {
                    let offset = offset.unwrap_or_default() * unit;
                    stack.slot = Some(Slot { angle, length: length * unit, offset });
                }
            }
        }
        let thermal = |round| match via {
            // Those of vias have their columns in another order.
            true => (round, at(1), at(0), at(2), at(3)),
            false => (round, at(0), at(1), at(2), at(3)),
        };
        let form = match name {
            "R" => Form::Round,
            "A" => Form::Ring { inner: at(0) * unit },
            "S" => Form::Square { corner: if own > 0 { at(0) * unit } else { 0.0 } },
            "RF" => finger(false, if own > 3 { at(3) * unit } else { 0.0 }),
            "OF" => finger(true, 0.0),
            // Written by hand or by other programs.
            "O" | "OC" => Form::Round,
            "RT" | "ST" => {
                let (round, angle, outer, spoke, spokes) = thermal(name == "RT");
                let spokes = spokes.clamp(0.0, 64.0) as u32;
                Form::Thermal { round, angle, outer: outer * unit, spoke: spoke * unit, spokes }
            }
            "RA" | "SA" => Form::Anti { round: name == "RA" },
            _ => {
                self.skip(&format!("pads of the shape {name}"));
                Form::Odd
            }
        };
        stack.rows.push(Copper { layer, size: size * unit, form });
        Some(())
    }

    pub fn vias(&mut self) {
        while let Some(line) = self.lines.next() {
            let mut w = Words::new(&line);
            let name = w.word().to_owned();
            let Some(drill) = w.number() else { continue };
            let count = w.integer();
            let (from, to) = (w.integer(), w.integer());
            let mut stack =
                Stack { drill: self.lines.length(drill), plated: true, ..Stack::default() };
            for _ in 0..count {
                if self.copper(&mut stack, true).is_none() {
                    break;
                }
            }
            self.design.vias.push(ViaType { name, stack, from, to });
        }
    }

    pub fn decals(&mut self) {
        while let Some(line) = self.lines.next() {
            let mut w = Words::new(&line);
            let name = w.word().to_owned();
            let unit = w.word();
            let (Some(_), Some(_)) = (w.number(), w.number()) else { continue };
            let own = self.lines.unit;
            if !self.basic {
                self.lines.unit = match unit {
                    "I" => 25_400.0,
                    "M" => 1_000_000.0,
                    _ => own,
                };
            }
            let decal = self.decal(name, &mut w);
            self.lines.unit = own;
            self.design.decals.push(decal);
        }
    }

    fn decal(&mut self, name: String, w: &mut Words) -> Decal {
        let mut out = Decal { name, ..Decal::default() };
        let count = w.integer().max(0) as usize;
        let pins = w.integer().max(0) as usize;
        let stacks = w.integer();
        out.pieces = self.pieces(count, Vec2::default());
        while self.at_text() {
            out.texts.extend(self.text(Vec2::default()));
        }
        while let Some(label) = self.label() {
            out.labels.push(label);
        }
        while out.pins.len() < pins {
            let Some(pin) = self.pin(out.pins.len() + 1) else { break };
            out.pins.push(pin);
        }
        for _ in 0..stacks {
            let Some(line) = self.lines.peek().filter(|l| l.starts_with("PAD ")) else { break };
            let line = line.to_owned();
            self.lines.next();
            let mut w = Words::new(&line);
            w.word();
            let (index, count) = (w.integer().max(0) as usize, w.integer());
            let mut stack = Stack { plated: true, ..Stack::default() };
            for _ in 0..count {
                if self.copper(&mut stack, false).is_none() {
                    break;
                }
            }
            out.stacks.insert(index, stack);
        }
        out.values = self.values();
        out
    }

    fn pin(&mut self, index: usize) -> Option<Pin> {
        let line = self.lines.peek()?.strip_prefix('T')?.to_owned();
        let mut w = Words::new(&line);
        let (x, y) = (w.number()?, w.number()?);
        self.lines.next();
        let _place_of_the_number = (w.number(), w.number());
        let name = w.word();
        let name = if name.is_empty() { index.to_string() } else { name.to_owned() };
        Some(Pin { name, at: self.lines.point(x, y) })
    }

    /// Attributes in brackets behind a thing.
    pub fn values(&mut self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        if self.lines.peek() != Some("{") {
            return out;
        }
        self.lines.next();
        while let Some(line) = self.lines.next().filter(|l| l != "}") {
            let (key, value) = match line.strip_prefix('"').and_then(|l| l.split_once('"')) {
                Some(pair) => pair,
                None => line.split_once(' ').unwrap_or((&line, "")),
            };
            out.push((key.trim().to_owned(), value.trim().to_owned()));
        }
        out
    }

    pub fn types(&mut self) {
        while let Some(line) = self.lines.next() {
            let words: Vec<&str> = line.split_whitespace().collect();
            // The unit is not in all versions.
            let unit = usize::from(words.get(2).is_some_and(|w| matches!(*w, "I" | "M")));
            let count = |i: usize| {
                let n = words.get(i + unit).copied().and_then(number);
                n.map_or(0, |n| n.clamp(0.0, 1e6) as usize)
            };
            let (gates, signals, unused) = (count(3), count(4), count(5));
            let mut out = PartType {
                name: words[0].to_owned(),
                family: words.get(2 + unit).map(|w| (*w).to_owned()).unwrap_or_default(),
                ..PartType::default()
            };
            let decals = words.get(1).copied().unwrap_or_default();
            out.decals.extend(decals.split(':').filter(|d| !d.is_empty()).map(str::to_owned));
            // Other programs leave the counts away or write noughts.
            for _ in 0..gates {
                let Some(line) = self.lines.peek().filter(|l| l.starts_with("G ")) else { break };
                let count = line.split_whitespace().nth(2).and_then(number);
                self.lines.next();
                out.gates.push(self.gate(count.unwrap_or_default().clamp(0.0, 1e6) as usize));
            }
            for _ in 0..signals {
                let Some(line) = self.lines.peek().filter(|l| l.starts_with("SIGPIN")) else {
                    break;
                };
                let words: Vec<&str> = line.split_whitespace().collect();
                if let [_, pin, .., net] = words.as_slice() {
                    out.signals.push(((*pin).to_owned(), (*net).to_owned()));
                }
                self.lines.next();
            }
            while out.unused.len() < unused {
                let Some(line) = self.lines.next() else { break };
                out.unused.extend(line.split_whitespace().map(str::to_owned));
            }
            out.values = self.values();
            self.design.types.insert(out.name.clone(), out);
        }
    }

    /// The pins of a gate: number, swap, kind and name with points between them.
    fn gate(&mut self, count: usize) -> Vec<GatePin> {
        let mut out = Vec::new();
        while out.len() < count {
            let Some(line) = self.lines.peek().filter(|l| l.contains('.')) else { break };
            for word in line.split_whitespace() {
                let mut w = word.splitn(4, '.');
                let mut next = || w.next().unwrap_or_default();
                out.push(GatePin {
                    number: next().to_owned(),
                    swap: next().parse().unwrap_or_default(),
                    kind: next().chars().next().unwrap_or('U'),
                    name: next().to_owned(),
                });
            }
            self.lines.next();
        }
        out
    }

    pub fn parts(&mut self) {
        while let Some(line) = self.lines.next() {
            let mut w = Words::new(&line);
            let name = w.word();
            let kind = w.word();
            let place = (w.number(), w.number(), w.number());
            let (Some(x), Some(y), Some(angle)) = place else {
                self.skip("parts");
                continue;
            };
            let fixed = w.word() == "G";
            let back = w.word() == "M";
            let alternate = w.integer().max(0) as usize;
            let cluster = w.number().map(|n| n as i64).filter(|c| *c > 0);
            let reuse = self.reuse();
            let (kind, decal) = kind.split_once('@').map_or((kind, None), |k| (k.0, Some(k.1)));
            let mut out = Part {
                kind: kind.to_owned(),
                decal: decal.map(str::to_owned),
                alternate,
                at: self.lines.point(x, y),
                angle,
                fixed,
                back,
                cluster,
                reuse,
                ..Part::default()
            };
            while let Some(label) = self.label() {
                out.labels.push(label);
            }
            for name in names(name) {
                self.design.parts.push(Part { name, ..out.clone() });
            }
        }
    }
}

/// Parts of the same kind can be written as `C{2-20}`.
fn names(name: &str) -> Vec<String> {
    let range = || {
        let (prefix, rest) = name.split_once('{')?;
        let (a, b) = rest.strip_suffix('}')?.split_once('-')?;
        let (a, b): (u32, u32) = (a.parse().ok()?, b.parse().ok()?);
        (a <= b && b - a < 100_000).then(|| (a..=b).map(|n| format!("{prefix}{n}")).collect())
    };
    range().unwrap_or_else(|| vec![name.to_owned()])
}
