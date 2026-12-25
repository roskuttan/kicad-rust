//! The shapes a Gerber file draws and flashes with, numbered in the order of first use.

use super::attribute::Function;
use super::writer::mm;
use ecad_geom::{Nm, Pt, pt};
use ecad_poly::{Ring, angle};
use std::collections::HashMap;
use std::fmt::Write;

/// The first number a file may use.
const FIRST: usize = 10;
/// Outlines count as the same if no corner is further away than this.
const SAME: Nm = 2;
/// Smallest distance between the corners of a rounded rectangle, halved.
const MIN_CORE: Nm = 10;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Kind {
    /// For drawing lines. Prints like `Circle`, but they never share a number.
    Pen,
    Circle,
    /// A square that stands on a corner.
    Diamond,
    Rect,
    Oval,
    TurnedRect,
    TurnedOval,
    RoundRect,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum OutlineKind {
    /// Three to eight corners.
    Simple,
    /// Any number of corners. Each shape gets a macro of its own.
    Free,
}

#[derive(Debug)]
enum Shape {
    Plain { kind: Kind, size: Pt, radius: Nm },
    Outline { kind: OutlineKind, corners: Ring, macro_number: usize },
}

#[derive(Debug)]
struct Aperture {
    shape: Shape,
    /// Counter-clockwise in degrees.
    turn: f64,
    function: Function,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct PlainKey(Kind, Pt, Nm, u64, Function);

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct OutlineKey(OutlineKind, usize, u64, Function);

#[derive(Default)]
pub struct Apertures {
    list: Vec<Aperture>,
    current: Option<usize>,
    plain: HashMap<PlainKey, usize>,
    outlines: HashMap<OutlineKey, Vec<usize>>,
    /// The outlines of the free macros, and which there are for each number of corners.
    macros: Vec<Ring>,
    macros_by_size: HashMap<usize, Vec<usize>>,
}

fn key(turn: f64) -> u64 {
    // Makes both zeroes the same.
    (turn + 0.0).to_bits()
}

fn alike(a: &[Pt], b: &[Pt]) -> bool {
    a.iter().zip(b).all(|(a, b)| a.x.abs_diff(b.x).max(a.y.abs_diff(b.y)) <= SAME as u32)
}

impl Apertures {
    /// Makes this the current aperture and returns its number if it was not before.
    pub fn select(
        &mut self,
        kind: Kind,
        size: Pt,
        radius: Nm,
        turn: f64,
        function: Function,
    ) -> Option<usize> {
        let key = PlainKey(kind, size, radius, key(turn), function);
        let index = *self.plain.entry(key).or_insert_with(|| {
            let shape = Shape::Plain { kind, size, radius };
            self.list.push(Aperture { shape, turn, function });
            self.list.len() - 1
        });
        self.change(index)
    }

    pub fn select_outline(
        &mut self,
        kind: OutlineKind,
        corners: Ring,
        turn: f64,
        function: Function,
    ) -> Option<usize> {
        let same = self.outlines.entry(OutlineKey(kind, corners.len(), key(turn), function));
        let same = same.or_default();
        let list = &mut self.list;
        let known = |i: &&usize| match &list[**i].shape {
            Shape::Outline { corners: c, .. } => alike(c, &corners),
            Shape::Plain { .. } => false,
        };
        if let Some(&index) = same.iter().find(known) {
            // KiCad compares with the current aperture more strictly, and names it again.
            let exact = matches!(&list[index].shape,
                Shape::Outline { corners: c, .. } if *c == corners);
            if !exact {
                self.current = None;
            }
            return self.change(index);
        }
        let mut macro_number = 0;
        if kind == OutlineKind::Free {
            let sizes = self.macros_by_size.entry(corners.len()).or_default();
            let known = sizes.iter().find(|&&m| alike(&self.macros[m], &corners));
            macro_number = known.copied().unwrap_or(self.macros.len());
            if macro_number == self.macros.len() {
                sizes.push(macro_number);
                self.macros.push(corners.clone());
            }
        }
        let shape = Shape::Outline { kind, corners, macro_number };
        list.push(Aperture { shape, turn, function });
        let index = list.len() - 1;
        same.push(index);
        self.change(index)
    }

    fn change(&mut self, index: usize) -> Option<usize> {
        (self.current.replace(index) != Some(index)).then_some(index + FIRST)
    }

    pub fn write(&self, out: &mut String) {
        self.write_macros(out);
        for (i, a) in self.list.iter().enumerate() {
            if a.function.is_slot() {
                out.push_str("G04 aperture for slot hole*\n");
            }
            if a.function != Function::None {
                let _ = writeln!(out, "%TA.AperFunction,{}*%", a.function.name());
            }
            let _ = write!(out, "%ADD{}", i + FIRST);
            a.write(out);
            out.push_str("*%\n");
            if a.function != Function::None {
                out.push_str("%TD*%\n");
            }
        }
    }

    fn write_macros(&self, out: &mut String) {
        let plain = |wanted| {
            self.list.iter().any(|a| matches!(a.shape, Shape::Plain { kind, .. } if kind == wanted))
        };
        let simple = |corners: fn(usize) -> bool| {
            self.list.iter().any(|a| {
                matches!(&a.shape, Shape::Outline { kind: OutlineKind::Simple, corners: c, .. }
                    if corners(c.len()))
            })
        };
        let mut text = String::new();
        if plain(Kind::RoundRect) {
            text.push_str(ROUND_RECT);
        }
        if plain(Kind::TurnedOval) {
            text.push_str(TURNED_OVAL);
        }
        if plain(Kind::TurnedRect) {
            text.push_str(TURNED_RECT);
        }
        if simple(|n| n == 4) {
            outline_macro(4, &mut text);
        }
        if simple(|n| n != 4) {
            [3, 5, 6, 7, 8].into_iter().for_each(|n| outline_macro(n, &mut text));
        }
        for (i, corners) in self.macros.iter().enumerate() {
            let _ = write!(text, "%AMFreePoly{i}*\n4,1,{},", corners.len());
            for (i, p) in corners.iter().chain(&corners[..1]).enumerate() {
                mm(p.x, &mut text);
                text.push(',');
                mm(-p.y, &mut text);
                text.push(',');
                if i % 20 == 19 {
                    text.push('\n');
                }
            }
            text.push_str("$1*%\n");
        }
        if !text.is_empty() {
            out.push_str("G04 Aperture macros list*\n");
            out.push_str(&text);
            out.push_str("G04 Aperture macros list end*\n");
        }
    }
}

impl Aperture {
    fn write(&self, out: &mut String) {
        let mut lengths = |name: &str, lengths: &[Nm]| {
            out.push_str(name);
            for (i, &l) in lengths.iter().enumerate() {
                out.push(if i == 0 { ',' } else { 'X' });
                mm(l, out);
            }
        };
        match &self.shape {
            Shape::Plain { kind, size: Pt { x, y }, radius } => match kind {
                Kind::Pen | Kind::Circle => lengths("C", &[*x]),
                Kind::Diamond => {
                    lengths("P", &[*x]);
                    let _ = write!(out, "X4X{:.6}", self.turn);
                }
                Kind::Rect => lengths("R", &[*x, *y]),
                Kind::Oval => lengths("O", &[*x, *y]),
                Kind::TurnedRect => {
                    lengths("RotRect", &[*x, *y]);
                    let _ = write!(out, "X{:.6}", self.turn);
                }
                Kind::TurnedOval => {
                    let half = (x - y) / 2;
                    let a = angle::rotated(pt(half, 0), self.turn);
                    let b = angle::rotated(pt(-half, 0), self.turn);
                    lengths("HorizOval", &[*y, a.x, -a.y, b.x, -b.y]);
                    out.push_str("X0");
                }
                Kind::RoundRect => {
                    let w = (x / 2 - radius).max(MIN_CORE);
                    let h = (y / 2 - radius).max(MIN_CORE);
                    let [a, b, c, d] = [pt(-w, -h), pt(w, -h), pt(w, h), pt(-w, h)]
                        .map(|p| angle::rotated(p, -self.turn));
                    let corners = [*radius, a.x, a.y, b.x, b.y, c.x, c.y, d.x, d.y];
                    lengths("RoundRect", &corners);
                    out.push_str("X0");
                }
            },
            Shape::Outline { kind: OutlineKind::Simple, corners, .. } => {
                let _ = write!(out, "Outline{}P,", corners.len());
                for p in corners {
                    mm(p.x, out);
                    out.push('X');
                    mm(-p.y, out);
                    out.push('X');
                }
                let _ = write!(out, "{:.6}", self.turn);
            }
            Shape::Outline { macro_number, .. } => {
                let _ = write!(out, "FreePoly{macro_number},{:.6}", self.turn);
            }
        }
    }
}

const ROUND_RECT: &str = "%AMRoundRect*
0 Rectangle with rounded corners*
0 $1 Rounding radius*
0 $2 $3 $4 $5 $6 $7 $8 $9 X,Y pos of 4 corners*
0 Add a 4 corners polygon primitive as box body*
4,1,4,$2,$3,$4,$5,$6,$7,$8,$9,$2,$3,0*
0 Add four circle primitives for the rounded corners*
1,1,$1+$1,$2,$3*
1,1,$1+$1,$4,$5*
1,1,$1+$1,$6,$7*
1,1,$1+$1,$8,$9*
0 Add four rect primitives between the rounded corners*
20,1,$1+$1,$2,$3,$4,$5,0*
20,1,$1+$1,$4,$5,$6,$7,0*
20,1,$1+$1,$6,$7,$8,$9,0*
20,1,$1+$1,$8,$9,$2,$3,0*%
";

const TURNED_RECT: &str = "%AMRotRect*
0 Rectangle, with rotation*
0 The origin of the aperture is its center*
0 $1 length*
0 $2 width*
0 $3 Rotation angle, in degrees counterclockwise*
0 Add horizontal line*
21,1,$1,$2,0,0,$3*%
";

const TURNED_OVAL: &str = "%AMHorizOval*
0 Thick line with rounded ends*
0 $1 width*
0 $2 $3 position (X,Y) of the first rounded end (center of the circle)*
0 $4 $5 position (X,Y) of the second rounded end (center of the circle)*
0 Add line between two ends*
20,1,$1,$2,$3,$4,$5,0*
0 Add two circle primitives to create the rounded ends*
1,1,$1,$2,$3*
1,1,$1,$4,$5*%
";

/// The macro for a polygon with `n` corners and a turn.
fn outline_macro(n: usize, out: &mut String) {
    let turn = 2 * n + 1;
    let _ = write!(
        out,
        "%AMOutline{n}P*
0 Free polygon, {n} corners , with rotation*
0 The origin of the aperture is its center*
0 number of corners: always {n}*
0 $1 to ${} corner X, Y*
0 ${turn} Rotation angle, in degrees counterclockwise*
0 create outline with {n} corners*
4,1,{n},",
        2 * n
    );
    for i in (1..turn).chain([1, 2]) {
        let _ = write!(out, "${i},");
    }
    let _ = writeln!(out, "${turn}*%");
}
