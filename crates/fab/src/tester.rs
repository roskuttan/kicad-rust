//! The file for the electrical test of bare boards, in the form IPC-D-356A: where a tester can touch
//! each net.

use crate::{File, Job, copper_number};
use ecad_board::{Board, Layer, LayerSet, NetId, Pad, PadKind, PadShape, Via};
use ecad_geom::{Nm, Pt};
use std::cmp::min;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

/// How places without a net are named.
const NO_NET: &str = "N/C";
/// The longest name of a net that fits into a record.
const NAME: usize = 14;

/// A place where the tester can touch a net.
struct Point<'a> {
    net: &'a str,
    part: String,
    pin: String,
    /// Between the ends of a net.
    is_middle: bool,
    kind: Kind,
    drill: Option<Nm>,
    /// Number of the layer it can be reached from, 0 for both sides.
    access: usize,
    at: Pt,
    /// Without a height if it is round.
    size: Pt,
    angle: i32,
    /// Sides where solder mask covers it: 1 is the front, 2 the back.
    covered: u8,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Surface,
    Plated,
    Bare,
    /// A via that ends inside the board, with the numbers of its first and last layer.
    Partial(usize, usize),
}

/// Lists where each net can be touched, for the test that finds broken and joined tracks. The
/// origin has to be that of the other files.
pub fn test_points(job: &Job, origin: Pt) -> File {
    let board = job.board;
    let vias = board.vias.iter().map(|v| of_via(board, v));
    let pads = board.footprints.iter().flat_map(|f| {
        let front = if f.side == Layer::B_CU { Layer::B_CU } else { Layer::F_CU };
        f.pads.iter().filter_map(move |p| of_pad(board, f.reference(), p, front))
    });
    let mut points: Vec<Point> = vias.chain(pads).collect();
    for p in &mut points {
        p.at = Pt { x: p.at.x - origin.x, y: origin.y - p.at.y };
    }

    let mut text = String::new();
    // Each record is 80 columns wide, and what it says ends at column 72.
    let mut record = |s: &str| _ = writeln!(text, "{:<80}", fit(s, 72));
    record(&format!("P  JOB   {}", job.name));
    for line in ["CODE  00", "UNITS CUST 0", "arrayDim   N", "VER   IPC-D-356A", "IMAGE PRIMARY"] {
        record(&format!("P  {line}"));
    }
    let (names, aliases) = names(points.iter().map(|p| p.net));
    for (alias, net) in aliases {
        // The end of a long name says more than its beginning.
        let net = plain(net);
        let net = &net[net.len().saturating_sub(58)..];
        _ = writeln!(text, "P  NNAME{alias:<5} {net:<66}");
    }
    let name = |p: &Point| names.get(p.net).map_or(NO_NET, String::as_str);
    points.sort_by(|a, b| name(a).cmp(name(b)));
    let layers = copper_number(board, Layer::B_CU);
    points.iter().for_each(|p| p.write(&mut text, name(p), layers));
    _ = writeln!(text, "{:<80}", "999");
    File { name: format!("{}.d356", job.name), text }
}

impl Point<'_> {
    fn write(&self, out: &mut String, net: &str, layers: usize) {
        let code = match self.kind {
            Kind::Surface => 327,
            Kind::Bare => 367,
            Kind::Partial(..) => 307,
            Kind::Plated => 317,
        };
        let head = |code: usize, end: char| {
            let dash = if self.pin.is_empty() { ' ' } else { '-' };
            let (net, part, pin) = (fit(net, NAME), fit(&self.part, 6), fit(&self.pin, 4));
            format!("{code:03}{net:<14}   {part:<6}{dash}{pin:<4}{end}")
        };
        let place = format!(
            "A{:02}X{:+07}Y{:+07}",
            self.access,
            tenths(self.at.x, 999_999),
            tenths(self.at.y, 999_999)
        );
        let size = format!(
            "X{:04}Y{:04}R{:03}",
            tenths(self.size.x, 9_999),
            tenths(self.size.y, 9_999),
            self.angle
        );
        let covered = self.covered;
        let hole = self.drill.map_or(String::new(), |d| {
            let plating = if self.kind == Kind::Bare { 'U' } else { 'P' };
            format!("D{:04}{plating}", tenths(d, 9_999))
        });
        let head_here = head(code, if self.is_middle { 'M' } else { ' ' });
        let Kind::Partial(first, last) = self.kind else {
            _ = writeln!(out, "{head_here}{hole:<6}{place}{size} S{covered}      ");
            return;
        };
        _ = writeln!(out, "{head_here}{hole:<6}{place}{:14} S{covered}L{first:02}L{last:02}", "");
        // Its size belongs to the end that can be seen.
        if first == 1 || last == layers {
            _ = writeln!(out, "{}      {place}{size} S{covered}      ", head(27, ' '));
        }
    }
}

fn of_pad<'a>(board: &'a Board, part: &str, p: &Pad, side: Layer) -> Option<Point<'a>> {
    let copper = p.layers & LayerSet::ALL_COPPER;
    let access = match (copper.contains(Layer::F_CU), copper.contains(Layer::B_CU)) {
        (true, true) => 0,
        (true, false) => 1,
        (false, true) => copper_number(board, Layer::B_CU),
        // A pad without copper is none that could be touched.
        _ => crate::copper_layers(board)
            .find(|l| copper.contains(*l))
            .map(|l| copper_number(board, l))?,
    };
    let c = p.stack.on(side);
    let is_round = matches!(c.shape, PadShape::Circle);
    let angle = -p.angle.normalized().0 as i32;
    // A hole without copper is no pin, even if it has a number.
    let number = if p.kind == PadKind::Mechanical { "" } else { &p.number };
    let covered = |mask, bit| if p.layers.contains(mask) { 0 } else { bit };
    Some(Point {
        net: net(board, p.net),
        part: plain(part),
        pin: plain(number),
        // Copper without a number is no end of a net.
        is_middle: number.is_empty(),
        kind: match p.kind {
            PadKind::Mechanical => Kind::Bare,
            PadKind::ThroughHole => Kind::Plated,
            PadKind::Smd | PadKind::Connector | PadKind::NonComponent => Kind::Surface,
        },
        drill: p.drill.map(|d| min(d.size.x, d.size.y)).filter(|d| *d != 0),
        access,
        at: p.position,
        size: Pt { x: c.size.x, y: if is_round { 0 } else { c.size.y } },
        angle: if angle < 0 { angle + 360 } else { angle },
        covered: covered(Layer::F_MASK, 1) | covered(Layer::B_MASK, 2),
    })
}

fn of_via<'a>(board: &'a Board, v: &Via) -> Point<'a> {
    let (first, last) = (copper_number(board, v.top), copper_number(board, v.bottom));
    let is_whole = v.top == Layer::F_CU && v.bottom == Layer::B_CU;
    let (front, back) = (v.size_on(Layer::F_CU), v.size_on(Layer::B_CU));
    let (access, size) = match () {
        _ if is_whole => (0, min(front, back)),
        _ if v.top == Layer::F_CU => (1, front),
        _ if v.bottom == Layer::B_CU => (last, back),
        _ => (first, min(front, back)),
    };
    let covered = |own: Option<bool>, all, bit| if own.unwrap_or(all) { bit } else { 0 };
    Point {
        net: net(board, v.net),
        part: "VIA".to_owned(),
        pin: String::new(),
        is_middle: true,
        kind: if is_whole { Kind::Plated } else { Kind::Partial(first, last) },
        drill: Some(v.drill),
        access,
        at: v.position,
        size: Pt { x: size, y: 0 },
        angle: 0,
        covered: covered(v.tented.0, board.tented.0, 1) | covered(v.tented.1, board.tented.1, 2),
    }
}

fn net(board: &Board, net: NetId) -> &str {
    board.nets.get(net.0 as usize).map_or("", String::as_str)
}

/// The name each net has in the records, and which of these had to be made up.
fn names<'a>(
    nets: impl Iterator<Item = &'a str>,
) -> (BTreeMap<&'a str, String>, Vec<(String, &'a str)>) {
    let nets: BTreeSet<&str> = nets.filter(|n| !n.is_empty()).collect();
    // Small letters are said to give problems.
    let short = |net: &str| plain(net).to_ascii_uppercase();
    let mut times: BTreeMap<String, usize> = BTreeMap::new();
    nets.iter().for_each(|n| *times.entry(short(n)).or_default() += 1);
    // If two nets come out the same, neither may keep the name.
    let fits = |s: &String| s.len() <= NAME && s != NO_NET && times[s] == 1;
    let mut made_up = (0usize..).map(alias).filter(|a| !times.contains_key(a));
    let mut aliases = Vec::new();
    let named = nets.iter().map(|&net| {
        let name = Some(short(net)).filter(fits).unwrap_or_else(|| {
            let name = made_up.next().expect("numbers do not end");
            aliases.push((name.clone(), net));
            name
        });
        (net, name)
    });
    (named.collect(), aliases)
}

/// `M0000`, `M0001` and so on, with letters after the nine.
fn alias(number: usize) -> String {
    let digit = |i: u32| {
        let d = (number / 36usize.pow(i) % 36) as u32;
        char::from_digit(d, 36).unwrap_or('0').to_ascii_uppercase()
    };
    format!("M{}{}{}{}", digit(3), digit(2), digit(1), digit(0))
}

/// Only what every tester can read.
fn plain(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_graphic() { c } else { '?' }).collect()
}

/// The first characters of a text.
fn fit(s: &str, most: usize) -> &str {
    s.char_indices().nth(most).map_or(s, |(i, _)| &s[..i])
}

/// In ten thousandths of an inch.
fn tenths(v: Nm, most: i32) -> i32 {
    ((f64::from(v) / 2_540.0).round() as i32).clamp(-most, most)
}
