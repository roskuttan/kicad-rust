//! Puts shapes into the words of the Gerber format.

use super::aperture::{Apertures, Kind, OutlineKind};
use super::attribute::{Current, Function, Meta};
use ecad_geom::{Arc, Chain, Nm, Pt, pt, round};
use ecad_poly::{Ring, angle, arc_center, arc_sweep};

/// A line of corners. Some of the edges between them may be arcs.
#[derive(Clone, Copy)]
pub struct Path<'a> {
    points: &'a [Pt],
    /// `(i, mid)`: the edge from point `i` to the next one is an arc through `mid`.
    arcs: &'a [(u32, Pt)],
    closed: bool,
    /// Where drawing begins.
    start: usize,
}

impl<'a> Path<'a> {
    pub fn open(points: &'a [Pt]) -> Path<'a> {
        Path { points, arcs: &[], closed: false, start: 0 }
    }

    /// Closed, with arcs as in [`Chain::arcs`].
    pub fn new(points: &'a [Pt], arcs: &'a [(u32, Pt)]) -> Path<'a> {
        // An arc that ends at the first point is drawn first, as in KiCad.
        let last = points.len().saturating_sub(1);
        let start = if arcs.last().is_some_and(|a| a.0 as usize == last) { last } else { 0 };
        Path { points, arcs, closed: true, start }
    }

    pub fn closed(points: &'a [Pt]) -> Path<'a> {
        Path { points, arcs: &[], closed: true, start: 0 }
    }

    /// The first and the last point. `None` if there is only one.
    fn ends(&self) -> Option<(Pt, Pt)> {
        let n = self.points.len();
        (n > 1).then(|| (self.points[self.start], self.points[(self.start + n - 1) % n]))
    }
}

impl<'a> From<&'a Chain> for Path<'a> {
    fn from(c: &'a Chain) -> Path<'a> {
        let points = match c.points() {
            [first, rest @ .., last] if first == last && !rest.is_empty() => {
                &c.points()[..=rest.len()]
            }
            points => points,
        };
        Path::new(points, c.arcs())
    }
}

#[derive(Default)]
pub struct Writer {
    /// Subtracted from every position.
    origin: Pt,
    body: String,
    apertures: Apertures,
    owner: Current,
    pen: Nm,
}

/// Appends a whole number. This is most of the work for a large board.
fn int(v: i64, out: &mut String) {
    let mut digits = [0u8; 20];
    let mut at = digits.len();
    let mut rest = v.unsigned_abs();
    loop {
        at -= 1;
        digits[at] = b'0' + (rest % 10) as u8;
        rest /= 10;
        if rest == 0 {
            break;
        }
    }
    if v < 0 {
        out.push('-');
    }
    out.extend(digits[at..].iter().map(|&d| d as char));
}

/// Appends a length in millimetres, always with six decimals.
pub fn mm(v: Nm, out: &mut String) {
    let abs = v.unsigned_abs();
    if v < 0 {
        out.push('-');
    }
    int((abs / 1_000_000) as i64, out);
    out.push('.');
    let mut unit = 100_000;
    while unit > 0 {
        out.push((b'0' + (abs / unit % 10) as u8) as char);
        unit /= 10;
    }
}

impl Writer {
    pub fn new(origin: Pt) -> Writer {
        Writer { origin, ..Writer::default() }
    }

    /// The whole file: `header`, the apertures and then what was drawn.
    pub fn finish(self, mut header: String) -> String {
        header.reserve(self.body.len() + 1024);
        header.push_str("G04 APERTURE LIST*\n");
        self.apertures.write(&mut header);
        header.push_str("G04 APERTURE END LIST*\n");
        header.push_str(&self.body);
        header.push_str("M02*\n");
        header
    }

    fn position(&mut self, p: Pt) {
        self.body.push('X');
        int(p.x as i64 - self.origin.x as i64, &mut self.body);
        self.body.push('Y');
        // Up is positive in the file.
        int(self.origin.y as i64 - p.y as i64, &mut self.body);
    }

    fn move_to(&mut self, p: Pt) {
        self.position(p);
        self.body.push_str("D02*\n");
    }

    fn line_to(&mut self, p: Pt) {
        self.position(p);
        self.body.push_str("D01*\n");
    }

    fn arc_to(&mut self, start: Pt, end: Pt, center: Pt, clockwise: bool) {
        self.body.push_str(if clockwise { "G75*\nG02*\n" } else { "G75*\nG03*\n" });
        self.position(end);
        self.body.push('I');
        int(center.x as i64 - start.x as i64, &mut self.body);
        self.body.push('J');
        int(start.y as i64 - center.y as i64, &mut self.body);
        self.body.push_str("D01*\nG01*\n");
    }

    /// The next object belongs to nobody until it says otherwise.
    pub fn forget_owner(&mut self) {
        self.owner.clear(&mut self.body);
    }

    /// Forgets the owner even if there is none, as KiCad does after each part.
    pub fn end_part(&mut self) {
        self.owner = Current::default();
        self.body.push_str("%TD*%\n");
    }

    /// The next pads belong to the current part.
    pub fn name_pads(&mut self) {
        self.owner.name_pads();
    }

    fn select(&mut self, number: Option<usize>) {
        if let Some(n) = number {
            self.body.push('D');
            int(n as i64, &mut self.body);
            self.body.push_str("*\n");
        }
    }

    pub fn pen(&mut self, width: Nm, function: Function) {
        let number = self.apertures.select(Kind::Pen, pt(width, width), 0, 0.0, function);
        self.select(number);
        self.pen = width;
    }

    fn start(&mut self, width: Nm, meta: &Meta) {
        self.owner.set(&meta.owner, &mut self.body);
        self.pen(width, meta.function);
    }

    pub fn segment(&mut self, a: Pt, b: Pt, width: Nm, meta: &Meta) {
        self.start(width, meta);
        self.stroke(a, b);
    }

    /// A line with the current pen.
    pub fn stroke(&mut self, a: Pt, b: Pt) {
        self.move_to(a);
        self.line_to(b);
    }

    pub fn ring(&mut self, center: Pt, diameter: Nm, width: Nm, meta: &Meta) {
        self.start(width, meta);
        self.full_circle(center, diameter);
    }

    /// A disc is a ring whose pen covers the middle.
    pub fn disc(&mut self, center: Pt, diameter: Nm, meta: &Meta) {
        self.start(diameter / 2, meta);
        self.full_circle(center, diameter / 2);
    }

    fn full_circle(&mut self, center: Pt, diameter: Nm) {
        let radius = (diameter / 2) as f64;
        self.curve(center, 0.0, 180.0, radius);
        self.curve(center, 180.0, 180.0, radius);
    }

    /// Angles are in degrees and grow clockwise on screen.
    pub fn arc(&mut self, center: Pt, from: f64, sweep: f64, radius: f64, width: Nm, meta: &Meta) {
        self.start(width, meta);
        self.curve(center, from, sweep, radius);
    }

    fn curve(&mut self, center: Pt, from: f64, sweep: f64, radius: f64) {
        let at = |a: f64| {
            let (x, y) = (radius * angle::cos(a), radius * angle::sin(a));
            pt(round(center.x as f64 + x), round(center.y as f64 + y))
        };
        let to = from + sweep;
        if (radius * sweep.to_radians()).abs() >= 100.0 && sweep.abs() >= 0.1 {
            self.move_to(at(from));
            return self.arc_to(at(from), at(to), center, from <= to);
        }
        // Programs that read Gerber files have trouble with arcs this small.
        let (from, to) = if sweep < 0.0 { (to, from) } else { (from, to) };
        self.pen(self.pen, Function::None);
        self.move_to(at(from));
        let mut a = from + 5.0;
        while a < to {
            self.line_to(at(a));
            a += 5.0;
        }
        self.line_to(at(to));
    }

    /// Goes through all points but does not close the line.
    fn follow(&mut self, path: Path) {
        let n = path.points.len();
        let split = path.arcs.len() - usize::from(path.start > 0);
        let mut arcs = path.arcs[split..].iter().chain(&path.arcs[..split]).peekable();
        let mut done = 0;
        for i in 0..n {
            let at = (path.start + i) % n;
            let p = path.points[at];
            let Some(&(_, mid)) = arcs.next_if(|a| a.0 as usize == at) else {
                if i > done {
                    self.line_to(p);
                }
                continue;
            };
            self.line_to(p);
            let end = path.points[(at + 1) % n];
            let center = arc_center(p, mid, end);
            // Seen from above with y up, so the direction is the other way round.
            let up = |p: Pt| pt(p.x, -p.y);
            let sweep = arc_sweep(&Arc { start: up(p), mid: up(mid), end: up(end) });
            self.arc_to(p, end, center, sweep < 0.0);
            done = i + 1;
        }
    }

    pub fn outline<'p>(&mut self, path: impl Into<Path<'p>>, width: Nm, meta: &Meta) {
        let path = path.into();
        let Some((first, last)) = path.ends() else { return };
        self.owner.set(&meta.owner, &mut self.body);
        if width == 0 {
            return;
        }
        self.pen(width, meta.function);
        self.move_to(first);
        self.follow(path);
        if first != last && path.closed {
            self.line_to(first);
        }
    }

    /// A filled area that does not say what it is for.
    pub fn area<'p>(&mut self, path: impl Into<Path<'p>>, meta: &Meta) {
        let path = path.into();
        let Some((first, last)) = path.ends() else { return };
        self.owner.set(&meta.owner, &mut self.body);
        self.body.push_str("G36*\n");
        self.move_to(first);
        self.body.push_str("G01*\n");
        self.follow(path);
        if first != last {
            self.line_to(first);
        }
        self.body.push_str("G37*\n");
    }

    /// A filled area.
    pub fn region<'p>(&mut self, path: impl Into<Path<'p>>, meta: &Meta) {
        let path = path.into();
        if path.points.len() <= 2 && path.arcs.is_empty() {
            return;
        }
        if meta.function == Function::None {
            return self.area(path, meta);
        }
        self.body.push_str("%TA.AperFunction,");
        self.body.push_str(meta.function.name());
        self.body.push_str("*%\n");
        self.area(path, meta);
        self.body.push_str("%TD.AperFunction*%\n");
    }

    fn flash_here(&mut self, number: Option<usize>, at: Pt, meta: &Meta) {
        self.select(number);
        self.owner.set(&meta.owner, &mut self.body);
        self.position(at);
        self.body.push_str("D03*\n");
    }

    pub fn flash(&mut self, at: Pt, kind: Kind, size: Pt, radius: Nm, turn: f64, meta: &Meta) {
        let number = self.apertures.select(kind, size, radius, turn, meta.function);
        self.flash_here(number, at, meta);
    }

    /// The middle of a part. `details` are more lines about it.
    pub fn flash_part(&mut self, at: Pt, size: Nm, meta: &Meta, details: &str) {
        let size = pt(size, size);
        let number = self.apertures.select(Kind::Circle, size, 0, 0.0, meta.function);
        self.select(number);
        self.owner.set(&meta.owner, &mut self.body);
        self.body.push_str(details);
        self.position(at);
        self.body.push_str("D03*\n");
    }

    /// `corners` are relative to `at` and not turned yet.
    pub fn flash_outline(
        &mut self,
        at: Pt,
        kind: OutlineKind,
        corners: Ring,
        turn: f64,
        meta: &Meta,
    ) {
        let number = self.apertures.select_outline(kind, corners, turn, meta.function);
        self.flash_here(number, at, meta);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths() {
        let text = |v| {
            let mut out = String::new();
            mm(v, &mut out);
            out
        };
        assert_eq!(text(1_234_567), "1.234567");
        assert_eq!(text(-20), "-0.000020");
        assert_eq!(text(0), "0.000000");
        assert_eq!(text(Nm::MIN), "-2147.483648");
    }
}
