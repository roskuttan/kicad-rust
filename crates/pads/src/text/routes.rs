//! Nets with their tracks, poured copper and test points.

use super::Reader;
use super::lines::{Words, number, section};
use crate::design::*;
use ecad_geom::Vec2;

/// A part of a track that nobody shall move.
const FIXED: i32 = 0x800;

impl Reader {
    /// The name of a net if the next line begins one.
    fn net_name(&mut self) -> Option<String> {
        let line = self.lines.peek()?;
        let rest = line.strip_prefix("*SIGNAL*").or_else(|| line.strip_prefix("*SIG*"))?;
        let name = rest.split_whitespace().next()?.to_owned();
        self.lines.any();
        Some(name)
    }

    fn net(&mut self, name: String) -> &mut Net {
        let i = self.nets.get(&name).copied().unwrap_or_else(|| {
            self.nets.insert(name.clone(), self.design.nets.len());
            self.design.nets.push(Net { name, ..Net::default() });
            self.design.nets.len() - 1
        });
        &mut self.design.nets[i]
    }

    /// Nets with their pins only.
    pub fn net_list(&mut self) {
        while let Some(line) = self.lines.peek() {
            if section(line).is_some() {
                break;
            }
            let Some(name) = self.net_name() else {
                self.lines.any();
                continue;
            };
            let mut pins = Vec::new();
            while let Some(line) = self.lines.peek().filter(|l| !l.starts_with('*')) {
                pins.extend(line.split_whitespace().filter_map(pin));
                self.lines.next();
            }
            self.net(name).pins.extend(pins);
        }
    }

    pub fn routes(&mut self) {
        while let Some(line) = self.lines.peek() {
            if section(line).is_some() {
                break;
            }
            let Some(name) = self.net_name() else {
                self.lines.any();
                continue;
            };
            let (mut pins, mut routes) = (Vec::new(), Vec::new());
            let mut points: Vec<Point> = Vec::new();
            while let Some(line) = self.lines.peek().filter(|l| !l.starts_with('*')) {
                let line = line.to_owned();
                self.lines.next();
                if let Some(point) = self.route_point(&line) {
                    points.push(point);
                    continue;
                }
                // Two pins, between them what their copies in a reused circuit are called.
                let words = line.split_whitespace().scan(0, |skip, w| {
                    if w == ".REUSE." {
                        *skip = 3;
                    }
                    *skip -= i32::from(*skip > 0);
                    Some((*skip == 0 && w != ".REUSE.").then_some(w))
                });
                let ends: Vec<_> = words.flatten().filter_map(pin).collect();
                if !points.is_empty() {
                    routes.push(std::mem::take(&mut points));
                }
                pins.extend(ends);
            }
            if !points.is_empty() {
                routes.push(points);
            }
            let net = self.net(name);
            for pin in pins {
                if !net.pins.contains(&pin) {
                    net.pins.push(pin);
                }
            }
            net.routes.extend(routes);
        }
    }

    fn route_point(&mut self, line: &str) -> Option<Point> {
        let mut w = Words::new(line);
        let (x, y) = (w.number()?, w.number()?);
        let layer = w.number()? as i32;
        let width = w.number()?;
        let flags = w.integer();
        let mut out = Point {
            at: self.lines.point(x, y),
            layer,
            width: self.lines.length(width),
            center: None,
            via: None,
            fixed: flags & FIXED != 0,
            drops: (None, None),
            jumper: None,
            reuse: None,
        };
        while let Some(word) = w.peek() {
            w.word();
            match word {
                "CW" => out.center = Some(false),
                "CCW" => out.center = Some(true),
                "THERMAL" | "POWER" => {}
                "TEARDROP" => loop {
                    let first = w.is("P");
                    if !first && !w.is("N") {
                        break;
                    }
                    let drop = (w.number(), w.number());
                    w.number();
                    let drop = drop.0.zip(drop.1).map(|(width, length)| Drop { width, length });
                    if first {
                        out.drops.0 = drop;
                    } else {
                        out.drops.1 = drop;
                    }
                },
                ".REUSE." => {
                    out.reuse = Some(w.word().to_owned());
                    w.word();
                }
                // The end of a jumper has its name and which end it is.
                _ if matches!(w.peek(), Some("S" | "E")) => {
                    w.word();
                    out.jumper = Some(word.to_owned());
                }
                _ if out.via.is_none() && number(word).is_none() => {
                    out.via = Some(word.to_owned());
                }
                _ => {}
            }
        }
        Some(out)
    }

    pub fn pours(&mut self) {
        while let Some(line) = self.lines.next() {
            let mut w = Words::new(&line);
            let name = w.word().to_owned();
            let kind = match w.word() {
                "POUROUT" => PourKind::Border,
                "HATOUT" => PourKind::Poured,
                "VOIDOUT" => PourKind::Hole,
                "PADTHERM" | "VIATHERM" => PourKind::Spokes,
                other => {
                    if !other.is_empty() && number(other).is_none() {
                        self.skip(&format!("areas of the kind {other}"));
                    }
                    continue;
                }
            };
            let (Some(x), Some(y)) = (w.number(), w.number()) else { continue };
            let count = w.integer();
            let flags = w.integer() as u32;
            let mut word = || Some(w.word()).filter(|w| !w.is_empty()).map(str::to_owned);
            let (owner, net) = (word(), word());
            let net = net.filter(|n| kind == PourKind::Border || number(n).is_none());
            let (grid, _smoothing) = (w.number().unwrap_or_default(), w.number());
            let priority = w.integer();
            self.reuse();
            let origin = self.lines.point(x, y);
            let mut pieces = Vec::new();
            for _ in 0..count {
                let Some(piece) = self.pour_piece(origin) else { break };
                pieces.push(piece);
            }
            let grid = self.lines.length(grid);
            self.design.pours.push(Pour { name, kind, pieces, owner, net, grid, priority, flags });
        }
    }

    fn pour_piece(&mut self, origin: Vec2) -> Option<Piece> {
        let line = self.lines.peek()?.to_owned();
        let mut w = Words::new(&line);
        let kind = w.word();
        if !matches!(kind, "POLY" | "SEG" | "CIRCLE") {
            return None;
        }
        self.lines.next();
        let count = w.number()?.clamp(0.0, 1e7) as usize + w.integer().max(0) as usize;
        let width = w.number()?;
        let layer = w.integer();
        let mut corners: Vec<Corner> = Vec::new();
        for _ in 0..count {
            let Some(n) = self.lines.numbers(2) else { break };
            let at = origin + self.lines.point(n[0], n[1]);
            match (n.len(), corners.last_mut()) {
                // The center of an arc from the last corner to the next one.
                (4.., Some(last)) => last.arc = Some(Arc { center: at, sweep: n[3] / 10.0 }),
                _ => corners.push(Corner { at, arc: None }),
            }
        }
        let shape = match corners.as_slice() {
            [a, b, ..] if kind == "CIRCLE" => {
                let center =
                    Vec2 { x: f64::midpoint(a.at.x, b.at.x), y: f64::midpoint(a.at.y, b.at.y) };
                Shape::Circle { center, radius: (b.at - a.at).length() / 2.0 }
            }
            _ => Shape::Path { corners, closed: kind != "SEG" },
        };
        Some(Piece {
            kind: PieceKind::Copper,
            shape,
            width: self.lines.length(width),
            style: 0,
            layer,
            limits: Limits::default(),
            pin: None,
            tag: 0,
        })
    }

    pub fn tests(&mut self) {
        while let Some(line) = self.lines.next() {
            let mut w = Words::new(&line);
            let via = w.word() == "VIA";
            let (Some(x), Some(y)) = (w.number(), w.number()) else { continue };
            // Which side the probe comes from.
            let back = w.integer() == 0;
            let (net, symbol) = (w.word().to_owned(), w.word().to_owned());
            let at = self.lines.point(x, y);
            self.design.tests.push(Test { at, via, back, net, symbol });
        }
    }

    pub fn jumpers(&mut self) {
        while let Some(line) = self.lines.next() {
            if number(line.split_whitespace().next().unwrap_or_default()).is_some() {
                continue;
            }
            let name = line.split_whitespace().next().unwrap_or_default().to_owned();
            let mut labels = Vec::new();
            while let Some(label) = self.label() {
                labels.push(label);
            }
            self.design.jumpers.push(Jumper { name, labels });
        }
    }
}

/// A part and its pin.
fn pin(word: &str) -> Option<(String, String)> {
    let (part, pin) = word.rsplit_once('.')?;
    (!part.is_empty() && !pin.is_empty()).then(|| (part.to_owned(), pin.to_owned()))
}
