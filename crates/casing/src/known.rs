//! Which body belongs on a footprint that says nothing about it: by the name of the part, and by the
//! places and sizes of its pads.

use crate::mesh::P2;
use crate::radio::{Antenna, Mask, Radio, turned};
use crate::{Casing, GullWing, Header, NoLead, Pins, Strip};
use ecad_solid::Solid;

/// A pad as seen from above the part.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Land {
    pub at: P2,
    pub half: P2,
    /// Of its hole. `None` for one that lies on the board.
    pub hole: Option<f32>,
}

/// What a footprint shows.
pub struct Footing<'a> {
    /// The name of the footprint and what stands on the part.
    pub names: &'a [&'a str],
    /// Around its body, as it is drawn.
    pub body: [P2; 2],
    pub pads: &'a [Land],
    /// Where the first pin is.
    pub first: Option<P2>,
}

/// A body and where it stands.
#[derive(Clone, PartialEq, Debug)]
pub struct Placed {
    pub casing: Casing,
    pub at: P2,
    /// Quarter turns against the clock.
    pub turns: u8,
    /// Its height comes from the maker, and is not only usual.
    pub is_sure: bool,
}

impl Placed {
    /// Soldered to these pads.
    pub fn solid(&self, marking: &[&str], pads: &[[P2; 2]]) -> Solid {
        let own: Vec<[P2; 2]> = pads.iter().map(|p| inside(self.at, self.turns, *p)).collect();
        let mut solid = self.casing.soldered(marking, &own);
        let turn = |p: &mut [f32; 3], shift: P2| {
            let [x, y] = turned([p[0], p[1]], self.turns);
            (p[0], p[1]) = (x + shift[0], y + shift[1]);
        };
        for piece in &mut solid.pieces {
            piece.points.iter_mut().for_each(|p| turn(p, self.at));
            piece.normals.iter_mut().for_each(|n| turn(n, [0.0; 2]));
        }
        solid
    }
}

/// An area of the board, given by its middle and half, as a part sees it that stands so.
fn inside(place: P2, turns: u8, [at, half]: [P2; 2]) -> [P2; 2] {
    let back = 4 - turns % 4;
    let at = turned([at[0] - place[0], at[1] - place[1]], back);
    [at, turned(half, back).map(f32::abs)]
}

/// A module that is made by the thousands. Sizes in millimetres, with the antenna at the top.
struct Known {
    /// Capital letters and digits only. The longest one that is in a name counts.
    name: &'static str,
    /// `None`: as the footprint draws it.
    body: Option<P2>,
    height: f32,
    antenna: Antenna,
    mask: Mask,
    /// Whether the height was read in what the maker publishes.
    is_sure: bool,
}

const fn row(name: &'static str, w: f32, l: f32, height: f32, antenna: Antenna) -> Known {
    Known { name, body: Some([w, l]), height, antenna, mask: Mask::Black, is_sure: true }
}

const fn usual(name: &'static str, height: f32, antenna: Antenna, mask: Mask) -> Known {
    Known { name, body: None, height, antenna, mask, is_sure: false }
}

use Antenna::{Chip, Patch, Pin, Printed, Socket};
use Mask::{Black, Blue, Green};

/// Those of Espressif as its list of modules and its data sheets have them, read on 2026-12-26 and
/// compared with a second list. For the others only the size of the footprint is certain.
const KNOWN: &[Known] = &[
    row("ESP32WROOM32", 18.0, 25.5, 3.1, Printed),
    row("ESP32WROOM32D", 18.0, 25.5, 3.1, Printed),
    row("ESP32WROOM32E", 18.0, 25.5, 3.1, Printed),
    row("ESP32WROOM32U", 18.0, 19.2, 3.2, Socket),
    row("ESP32WROOM32UE", 18.0, 19.2, 3.2, Socket),
    row("ESP32SOLO1", 18.0, 25.5, 3.1, Printed),
    row("ESP32WROVER", 18.0, 31.4, 3.3, Printed),
    row("ESP32MINI1", 13.2, 19.0, 2.4, Printed),
    row("ESP32MINI1U", 13.2, 13.5, 2.4, Socket),
    row("ESP32PICOMINI02", 13.2, 16.6, 2.4, Printed),
    row("ESP32S2WROOM", 18.0, 31.0, 3.3, Printed),
    row("ESP32S2WROVER", 18.0, 31.0, 3.3, Printed),
    row("ESP32S2SOLO", 18.0, 25.5, 3.1, Printed),
    row("ESP32S2SOLOU", 18.0, 19.2, 3.2, Socket),
    row("ESP32S2SOLO2U", 18.0, 19.2, 3.2, Socket),
    row("ESP32S2MINI1", 15.4, 20.0, 2.4, Printed),
    row("ESP32S2MINI1U", 15.4, 15.4, 2.4, Socket),
    row("ESP32S2MINI2", 15.4, 20.5, 2.4, Printed),
    row("ESP32S2MINI2U", 15.4, 15.4, 2.4, Socket),
    row("ESP32S3WROOM1", 18.0, 25.5, 3.1, Printed),
    row("ESP32S3WROOM1U", 18.0, 19.2, 3.2, Socket),
    row("ESP32S3WROOM2", 18.0, 25.5, 3.1, Printed),
    row("ESP32S3MINI1", 15.4, 20.5, 2.4, Printed),
    row("ESP32S3MINI1U", 15.4, 15.4, 2.4, Socket),
    row("ESP32S31WROOM1", 18.0, 25.5, 3.1, Printed),
    row("ESP32S31WROOM1U", 18.0, 20.5, 3.2, Socket),
    row("ESP32S31WROOM3", 22.0, 30.0, 3.5, Printed),
    row("ESP32S31WROOM3U", 22.0, 24.0, 3.5, Socket),
    row("ESP32C3WROOM02", 18.0, 20.0, 3.2, Printed),
    row("ESP32C3WROOM02U", 18.0, 14.3, 3.2, Socket),
    row("ESP32C3MINI1", 13.2, 16.6, 2.4, Printed),
    row("ESP32C3MINI1U", 13.2, 12.5, 2.4, Socket),
    row("ESP32C5WROOM1", 18.0, 27.5, 3.3, Printed),
    row("ESP32C5WROOM1U", 18.0, 21.2, 3.3, Socket),
    row("ESP32C5MINI1", 15.4, 21.3, 2.4, Printed),
    row("ESP32C5MINI1U", 15.4, 15.4, 2.4, Socket),
    row("ESP32C6WROOM1", 18.0, 25.5, 3.1, Printed),
    row("ESP32C6WROOM1U", 18.0, 19.2, 3.2, Socket),
    row("ESP32C6MINI1", 13.2, 16.6, 2.4, Printed),
    row("ESP32C6MINI1U", 13.2, 12.5, 2.4, Socket),
    row("ESP32C61WROOM1", 18.0, 25.5, 3.1, Printed),
    row("ESP32C61WROOM1U", 18.0, 19.2, 3.2, Socket),
    row("ESP32C61MINI1", 13.2, 16.6, 2.4, Printed),
    row("ESP32C61MINI1U", 13.2, 12.5, 2.4, Socket),
    row("ESP32H2MINI1", 13.2, 16.6, 2.4, Printed),
    row("ESP32H2MINI1U", 13.2, 12.5, 2.4, Socket),
    row("ESP32H2WROOM02C", 18.0, 20.0, 3.2, Printed),
    row("ESPWROOM02", 18.0, 20.0, 2.8, Printed),
    row("ESP8684WROOM01C", 16.0, 24.0, 3.1, Printed),
    row("ESP8684WROOM03", 15.0, 17.3, 2.8, Printed),
    usual("ESP8684MINI1", 2.4, Printed, Black),
    usual("ESP8684MINI1U", 2.4, Socket, Black),
    usual("ESP8684WROOM", 3.1, Printed, Black),
    usual("ESP8685WROOM", 3.1, Printed, Black),
    usual("ESP07", 3.0, Chip, Blue),
    usual("ESP12", 3.0, Printed, Blue),
    usual("RA01", 3.2, Pin, Blue),
    usual("RA02", 3.2, Socket, Blue),
    usual("RFM69", 1.8, Pin, Green),
    usual("RFM9", 1.8, Pin, Green),
    usual("CMWX1ZZABZ", 1.8, Pin, Green),
    usual("DWM1000", 2.9, Chip, Green),
    usual("DWM1001", 2.6, Printed, Green),
    usual("BLE112A", 2.3, Chip, Green),
    usual("BM78SPP", 2.4, Printed, Green),
    usual("BM83", 2.5, Printed, Green),
    usual("RN4871", 2.1, Chip, Green),
    usual("RN2483", 3.3, Pin, Green),
    usual("RN42", 2.4, Printed, Green),
    usual("RN42N", 2.4, Pin, Green),
    usual("BL652", 2.2, Chip, Green),
    usual("BL653", 2.2, Printed, Green),
    usual("E18MS1PCB", 2.6, Printed, Blue),
    usual("E732G4M04S", 2.6, Printed, Blue),
    usual("MDBT42Q", 2.2, Printed, Green),
    usual("MDBT50Q", 2.0, Printed, Green),
    usual("NINAB111", 2.2, Pin, Green),
    usual("SPBTLE", 2.0, Printed, Green),
    usual("RAK3172", 3.5, Pin, Black),
    usual("RAK4200", 3.5, Pin, Black),
    usual("RAK811", 1.7, Pin, Black),
    usual("SARA", 2.4, Pin, Green),
    usual("LENAR8", 2.5, Pin, Green),
    usual("UBLOXLEA", 2.4, Pin, Green),
    usual("UBLOXNEO", 2.4, Pin, Green),
    usual("UBLOXMAX", 2.5, Pin, Green),
    usual("UBLOXZED", 2.4, Pin, Green),
    usual("SAMM8Q", 6.3, Patch, Green),
    usual("QUECTELL70", 2.5, Pin, Green),
    usual("QUECTELL76", 2.5, Pin, Green),
    usual("QUECTELL80", 6.5, Patch, Green),
    usual("SIM28ML", 2.5, Pin, Green),
    usual("QUECTELM95", 2.7, Pin, Green),
    usual("QUECTELBC66", 2.0, Pin, Green),
    usual("QUECTELBC95", 2.2, Pin, Green),
    usual("QUECTELBG95", 2.2, Pin, Green),
    usual("QUECTELBG96", 2.3, Pin, Green),
    usual("SIM800C", 2.3, Pin, Green),
    usual("SIM900", 3.0, Pin, Green),
    usual("TELITXL865", 2.7, Pin, Green),
    usual("TELITSE150A4", 2.8, Pin, Green),
];

/// Those without a shield.
const OPEN: &[&str] = &["RFM69", "RFM9"];

/// `None` if nothing tells what it is.
pub fn recognize(f: &Footing) -> Option<Placed> {
    radio(f).or_else(|| strip(f)).or_else(|| chip(f))
}

/// Families of packages with the greatest height that their standard allows, and the space below
/// the body: JEDEC MS-012, MS-013, MO-150, MO-153, MO-187, MS-026, MO-178, MO-203, MO-220, MO-229.
/// Longer names come first where one starts like another.
const FAMILIES: &[(&str, f32, f32)] = &[
    ("HTSSOP", 1.2, 0.05),
    ("TSSOP", 1.2, 0.10),
    ("HVSSOP", 1.1, 0.05),
    ("VSSOP", 1.1, 0.10),
    ("HMSOP", 1.1, 0.05),
    ("MSOP", 1.1, 0.10),
    ("QSOP", 1.75, 0.15),
    ("SSOP", 2.0, 0.10),
    ("SOIC", 1.75, 0.17),
    ("HSOP", 1.75, 0.05),
    ("LQFP", 1.6, 0.10),
    ("HTQFP", 1.2, 0.05),
    ("TQFP", 1.2, 0.10),
    ("SOT23", 1.45, 0.08),
    ("SOT353", 1.1, 0.05),
    ("SOT363", 1.1, 0.05),
    ("VQFN", 1.0, 0.0),
    ("WQFN", 0.8, 0.0),
    ("UQFN", 0.6, 0.0),
    ("QFN", 0.9, 0.0),
    ("VDFN", 1.0, 0.0),
    ("WDFN", 0.8, 0.0),
    ("UDFN", 0.6, 0.0),
    ("DFN", 0.9, 0.0),
    ("WSON", 0.8, 0.0),
    ("VSON", 1.0, 0.0),
];

/// The true leads of a moulded package, whose footprint has a usual name but no model. The name has
/// to start with the family, as `SOIC-8-1EP_3.9x4.9mm_P1.27mm_EP2.41x3.3mm` does.
fn chip(f: &Footing) -> Option<Placed> {
    let name = plain(f.names.first()?);
    let (family, mut height, standoff) = *FAMILIES.iter().find(|k| name.starts_with(k.0))?;
    let [low, high] = f.body;
    let body = [high[0] - low[0], high[1] - low[1]];
    let middle = [0, 1].map(|i| (low[i] + high[i]) / 2.0);
    if ["SOIC", "SSOP"].contains(&family) && body[0].min(body[1]) > 7.0 {
        // The wide ones are higher.
        height = 2.65;
    }
    if f.pads.iter().any(|p| p.hole.is_some()) {
        return None;
    }
    let is_flat = standoff == 0.0;
    // The pads of each side, from the right against the clock: how far along, how far out, and
    // their halves in both ways.
    let mut sides: [Vec<[f32; 4]>; 4] = Default::default();
    let mut below: Option<P2> = None;
    for p in f.pads {
        let at = [p.at[0] - middle[0], p.at[1] - middle[1]];
        let out = |t: u8| {
            let [x, _] = turned(at, 4 - t);
            let i = usize::from(t % 2);
            x + p.half[i] - body[i] / 2.0
        };
        let side = (0..4u8).max_by(|a, b| out(*a).total_cmp(&out(*b)))?;
        if out(side) < -0.15 {
            // The metal area, which can have several pads.
            let far = below.get_or_insert([0.0; 2]);
            for i in 0..2 {
                far[i] = far[i].max(at[i].abs() + p.half[i]);
            }
            continue;
        }
        let i = usize::from(side % 2);
        let [x, y] = turned(at, 4 - side);
        sides[usize::from(side)].push([y, x, p.half[i], p.half[1 - i]]);
    }
    for own in &mut sides {
        own.sort_by(|a, b| a[0].total_cmp(&b[0]));
    }
    let steps = sides.iter().flat_map(|s| s.windows(2).map(|w| w[1][0] - w[0][0]));
    let pitch = steps.fold(f32::INFINITY, f32::min);
    if !(0.3..=2.6).contains(&pitch) {
        return None;
    }
    // Opposite sides have the same places, though not all of them need to have a lead.
    let places = |a: usize| {
        let all = sides[a].iter().chain(&sides[a + 2]);
        all.map(|p| (2.0 * p[0].abs() / pitch).round() as u32 + 1).max().unwrap_or(0)
    };
    let (rows, columns) = (places(0), places(1));
    let mut gaps = Vec::new();
    let mut number = 0;
    let mut met = 0;
    for (side, count) in [(2, rows), (3, columns), (0, rows), (1, columns)] {
        for i in 0..count {
            number += 1;
            let along = (i as f32 - (count as f32 - 1.0) / 2.0) * pitch;
            if sides[side].iter().any(|p| (p[0] - along).abs() < 0.12 * pitch) {
                met += 1;
            } else {
                gaps.push(number);
            }
        }
    }
    // Leads of another width or at another place are a part of their own.
    let all: Vec<&[f32; 4]> = sides.iter().flatten().collect();
    let wide = all.first()?[3];
    if met != all.len() || all.iter().any(|p| (p[3] - wide).abs() > 0.03) {
        return None;
    }
    // Usual widths of a lead for its pitch, but never wider than the pad.
    let usual = [(1.27, 0.41), (0.95, 0.40), (0.8, 0.37), (0.65, 0.25), (0.5, 0.22), (0.4, 0.18)];
    let near = |p: &(f32, f32)| (p.0 - pitch).abs();
    let usual = usual.iter().min_by(|a, b| near(a).total_cmp(&near(b)))?.1;
    let lead_width = usual.min(1.9 * wide);
    let pins = Pins { rows, columns, pitch, gaps };
    let end = |a: usize| {
        let out = sides[a].iter().chain(&sides[a + 2]).map(|p| p[1] + p[2]);
        out.fold(0.0, f32::max)
    };
    let long = 2.0 * all.first()?[2];
    let casing = if is_flat {
        let inner = all.iter().map(|p| p[1] - p[2]).fold(f32::INFINITY, f32::min);
        let i = if sides[0].is_empty() { 1 } else { 0 };
        let lead_length = (body[i] / 2.0 - inner - 0.02).clamp(0.6 * lead_width, 1.2);
        Casing::NoLead(NoLead {
            body,
            height,
            lead_width,
            lead_length,
            lead_thickness: 0.2,
            pins,
            middle: below,
            is_joined: false,
            is_turned: false,
        })
    } else {
        // The pad goes on by about 0.4 mm beyond the tip and behind the heel.
        let toe = if pitch > 1.0 { 0.45 } else { 0.40 };
        let span = [0, 1].map(|i| if places(i) > 0 { 2.0 * (end(i) - toe) } else { body[i] });
        let i = if rows > 0 { 0 } else { 1 };
        let lead_length = (long - 2.0 * toe).clamp(0.3, 0.8).min(0.42 * (span[i] - body[i]));
        let lead_thickness = if pitch > 1.0 { 0.21 } else { 0.15 };
        Casing::GullWing(GullWing {
            body,
            span,
            height,
            standoff,
            lead_width,
            lead_length,
            lead_thickness,
            pins,
            middle: below,
            first: None,
        })
    };
    casing.check().ok()?;
    // Bodies have their mark at the upper left, so the first pin has to be there.
    let turns = f.first.map_or(0, |p| {
        let at = [p[0] - middle[0], p[1] - middle[1]];
        (0..4u8)
            .max_by(|a, b| {
                let score = |t: u8| {
                    let [x, y] = turned(at, 4 - t);
                    y - x
                };
                score(*a).total_cmp(&score(*b))
            })
            .unwrap_or(0)
    });
    if turns % 4 != 0 {
        return None;
    }
    Some(Placed { casing, at: middle, turns: 0, is_sure: true })
}

fn plain(name: &str) -> String {
    let name = name.chars().filter(char::is_ascii_alphanumeric);
    name.map(|c| c.to_ascii_uppercase()).collect()
}

fn around(pads: &[Land]) -> [P2; 2] {
    let (mut low, mut high) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
    for p in pads {
        for i in 0..2 {
            low[i] = low[i].min(p.at[i] - p.half[i]);
            high[i] = high[i].max(p.at[i] + p.half[i]);
        }
    }
    [low, high]
}

/// Millimetres by which a drawn body may differ from the true one.
const LOOSE: f32 = 0.35;

fn radio(f: &Footing) -> Option<Placed> {
    let lying: Vec<Land> = f.pads.iter().copied().filter(|p| p.hole.is_none()).collect();
    // Boards with pins, and what has only a few pads, are something else.
    if lying.len() < 8 || lying.len() < f.pads.len() * 3 / 4 {
        return None;
    }
    let [low, high] = f.body;
    let drawn = [high[0] - low[0], high[1] - low[1]];
    let fits = |k: &Known, by: f32| {
        k.body.is_some_and(|b| {
            let same = |a: P2| (a[0] - b[0]).abs() < by && (a[1] - b[1]).abs() < by;
            same(drawn) || same([drawn[1], drawn[0]])
        })
    };
    let named = f.names.iter().find_map(|n| {
        let n = plain(n);
        KNOWN.iter().filter(|k| n.contains(k.name)).max_by_key(|k| k.name.len())
    });
    // Without a name the size has to be right, with places for pins as only such parts have them.
    let by_size = || KNOWN.iter().find(|k| lying.len() >= 16 && fits(k, 0.12));
    let known = named.or_else(by_size)?;
    let pads = around(&lying);
    // How far it is from the pads to each edge of the body, from the right against the clock.
    let free = |t: u8| {
        let i = usize::from(t % 2);
        if t < 2 { high[i] - pads[1][i] } else { pads[0][i] - low[i] }
    };
    let has_end = matches!(known.antenna, Printed | Chip);
    let body = known.body.unwrap_or(drawn);
    let is_drawn = known.body.is_none() || fits(known, LOOSE);
    let far = (0..4u8).max_by(|a, b| free(*a).total_cmp(&free(*b)))?;
    let (side, middle) = if has_end && is_drawn {
        // Where pads go on beside the antenna, its end is the one that no pad reaches over.
        let is_free = |t: &u8| free(*t) > -0.05;
        let is_long = |t: &u8| (drawn[usize::from(t % 2)] - body[1]).abs() < 0.5;
        let end = if free(far) > 1.5 { Some(far) } else { None };
        let end = end.or_else(|| (0..4).find(|t| is_free(t) && is_long(t)));
        (end?, [0, 1].map(|i| (low[i] + high[i]) / 2.0))
    } else if is_drawn {
        (by_first(f, pads, body, Some(drawn)), [0, 1].map(|i| (low[i] + high[i]) / 2.0))
    } else {
        // The drawing is of something else, so the pads have to tell where it is.
        let size = [pads[1][0] - pads[0][0], pads[1][1] - pads[0][1]];
        let side = by_first(f, pads, body, None);
        let i = usize::from(side % 2);
        if (size[1 - i] - body[0]).abs() > 2.6 {
            return None;
        }
        let sign = if side < 2 { 1.0 } else { -1.0 };
        let mut at = [0, 1].map(|i| (pads[0][i] + pads[1][i]) / 2.0);
        // As much is left at the end without an antenna as at the sides.
        let back = (body[0] - size[1 - i]) / 2.0;
        let end = if side < 2 { pads[0][i] } else { pads[1][i] };
        at[i] = end + sign * (body[1] / 2.0 - back);
        (side, at)
    };
    // From the right side to the top one it is a quarter turn back.
    let turns = (side + 3) % 4;
    let upright = if turns % 2 == 0 { body } else { [body[1], body[0]] };
    let body = if known.body.is_some() { body } else { upright };
    let own: Vec<[P2; 2]> = lying.iter().map(|p| inside(middle, turns, [p.at, p.half])).collect();
    let is_cut = own.iter().any(|[at, half]| at[0].abs() + half[0] > body[0] / 2.0 + 0.15);
    let reach = if has_end {
        let top = own.iter().map(|[at, half]| at[1] + half[1]).fold(f32::NEG_INFINITY, f32::max);
        let left = body[1] / 2.0 - top;
        let left = left - if is_cut { 0.9 } else { 0.35 };
        if left > 1.0 { left.min(0.6 * body[1]) } else { 0.26 * body[1] }
    } else {
        0.0
    };
    let board = 0.8f32.min(0.4 * known.height);
    let (height, antenna, mask) = (known.height, known.antenna, known.mask);
    let is_open = OPEN.contains(&known.name);
    let casing = Casing::Radio(Radio { body, height, board, antenna, reach, mask, is_open });
    casing.check().ok()?;
    Some(Placed { casing, at: middle, turns, is_sure: known.is_sure })
}

/// The side at the top of a part, whose first pin is at its upper left.
fn by_first(f: &Footing, pads: [P2; 2], body: P2, drawn: Option<P2>) -> u8 {
    let middle = [0, 1].map(|i| (pads[0][i] + pads[1][i]) / 2.0);
    let from = f.first.map_or([-1.0, 1.0], |p| [p[0] - middle[0], p[1] - middle[1]]);
    let is_long = (body[0] - body[1]).abs() > 0.5;
    let drawn = drawn.filter(|_| is_long);
    let fits = |t: u8| drawn.is_none_or(|d| (t % 2 == 1) == ((d[0] - body[0]).abs() < 0.5));
    // How far the pin is to the left and up, if this side were the top.
    let score = |t: u8| {
        let [x, y] = turned(from, 4 - (t + 3) % 4);
        let is_there = x <= 0.0 && y >= 0.0;
        y - x + if is_there { 100.0 } else { 0.0 } + if fits(t) { 200.0 } else { 0.0 }
    };
    (0..4).max_by(|a, b| score(*a).total_cmp(&score(*b))).unwrap_or(1)
}

/// Pin headers and sockets: one or two rows of pins with the same distance everywhere.
fn strip(f: &Footing) -> Option<Placed> {
    if f.pads.len() < 2 || f.pads.iter().any(|p| p.hole.is_none()) {
        return None;
    }
    let name = plain(&f.names.join(" "));
    let is_socket = ["SOCKET", "FEMALE", "RECEPTACLE"].iter().any(|w| name.contains(w));
    let is_known =
        is_socket || ["HEADER", "PINHDR", "PINHD", "STRIP"].iter().any(|w| name.contains(w));
    let is_other = ["SHROUD", "BOX", "IDC", "JST", "MOLEX", "HORIZONTAL", "ANGLE"];
    if is_other.iter().any(|w| name.contains(w)) {
        return None;
    }
    let mut across: Vec<f32> = f.pads.iter().map(|p| p.at[0]).collect();
    let mut along: Vec<f32> = f.pads.iter().map(|p| p.at[1]).collect();
    for all in [&mut across, &mut along] {
        all.sort_by(f32::total_cmp);
        all.dedup_by(|a, b| (*a - *b).abs() < 0.02);
    }
    let is_lying = across.len() > along.len();
    let (few, many) = if is_lying { (&along, &across) } else { (&across, &along) };
    if few.len() > 2 || few.len() * many.len() != f.pads.len() {
        return None;
    }
    let steps = || few.windows(2).chain(many.windows(2)).map(|w| w[1] - w[0]);
    let pitch = many.windows(2).map(|w| w[1] - w[0]).next()?;
    let is_even = steps().all(|s| (s - pitch).abs() < 0.03);
    let is_usual = [2.54, 2.0, 1.27, 1.0].iter().any(|p| (p - pitch).abs() < 0.02);
    // Its plastic has just the size of its pins, or it is another kind of connector.
    let drawn = [f.body[1][0] - f.body[0][0], f.body[1][1] - f.body[0][1]];
    let pins = [few.len(), many.len()];
    let own = pins.map(|n| n as f32 * pitch);
    let own = if is_lying { [own[1], own[0]] } else { own };
    let fits = (0..2).all(|i| (drawn[i] - own[i]).abs() < 0.26 * pitch);
    if !is_even
        || !is_usual
        || !fits && !is_known
        || drawn[0].max(drawn[1]) > own[0].max(own[1]) + 1.5 * pitch
    {
        return None;
    }
    let pins = pins.map(|n| n as u32);
    // It looks the same from both ends. One corner is at the origin, and the others go down and to
    // the right from there.
    let (turns, y) = if is_lying { (1, along[0]) } else { (0, along[along.len() - 1]) };
    let corner = [across[0], y];
    let hole = f.pads[0].hole.unwrap_or(1.0);
    // The usual ones: 0.64 mm pins at 2.54 mm, 0.5 mm at 2 mm, 0.4 mm below.
    let pin: f32 = if pitch > 2.3 {
        0.64
    } else if pitch > 1.6 {
        0.50
    } else {
        0.40
    };
    let pin = pin.min(hole * 0.75);
    let casing = if is_socket {
        // As high as the usual ones with this pitch.
        let height = match pins[0] {
            _ if pitch > 2.3 => 8.5,
            2 if pitch > 1.6 => 5.6,
            _ if pitch > 1.1 => 4.3,
            _ => 2.1,
        };
        Casing::Strip(Strip { height, pin, pitch, pins })
    } else {
        // 6 mm above the plastic, which is as high as the pitch.
        let height = pitch
            + match () {
                _ if pitch > 2.3 => 6.0,
                _ if pitch > 1.6 => 4.0,
                _ if pitch > 1.1 => 3.0,
                _ => 3.8,
            };
        Casing::Header(Header { height, pin, pitch, pins })
    };
    casing.check().ok()?;
    Some(Placed { casing, at: corner, turns, is_sure: is_known })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 13.2 x 16.6 mm with contacts below, and its antenna at the side after `turns`.
    fn mini(turns: u8, shift: P2) -> (Vec<Land>, [P2; 2], P2) {
        let mut pads = Vec::new();
        let mut put = |x: f32, y: f32, half: P2| {
            let at = turned([x, y], turns);
            let at = [at[0] + shift[0], at[1] + shift[1]];
            pads.push(Land { at, half: turned(half, turns).map(f32::abs), hole: None });
        };
        for i in 0..12 {
            let along = 1.75 - i as f32 * 0.8;
            put(-5.9, along, [0.4, 0.2]);
            put(5.9, along, [0.4, 0.2]);
            put(-4.4 + i as f32 * 0.8, -7.6, [0.2, 0.4]);
        }
        let first = pads[0].at;
        let half = turned([6.6, 8.3], turns).map(f32::abs);
        let body =
            [[shift[0] - half[0], shift[1] - half[1]], [shift[0] + half[0], shift[1] + half[1]]];
        (pads, body, first)
    }

    #[test]
    fn finds_modules_by_name_and_by_size_however_they_are_turned() {
        for turns in 0..4 {
            let (pads, body, first) = mini(turns, [3.0, -2.0]);
            for (name, is_named) in [("My_ESP32-C3-MINI-1-N4", true), ("U5 radio", false)] {
                let names = [name];
                let f = Footing { names: &names, body, pads: &pads, first: Some(first) };
                let found = recognize(&f).unwrap();
                assert_eq!(found.turns, turns, "{name}");
                assert!(found.is_sure && (found.at[0] - 3.0).hypot(found.at[1] + 2.0) < 1e-3);
                let Casing::Radio(r) = &found.casing else { panic!("{:?}", found.casing) };
                assert_eq!((r.body, r.height, r.antenna), ([13.2, 16.6], 2.4, Printed));
                assert!((5.5..6.5).contains(&r.reach), "{}", r.reach);
                if is_named {
                    // Drawn wrong, so its pads have to tell where it is.
                    let small = [first, [first[0] + 1.0, first[1] + 1.0]];
                    let found = recognize(&Footing { body: small, ..f }).unwrap();
                    assert_eq!(found.turns, turns);
                    let off = [found.at[0] - 3.0, found.at[1] + 2.0];
                    assert!(off[0].hypot(off[1]) < 0.5, "{turns}: {off:?}");
                }
            }
        }
    }

    #[test]
    fn a_longer_name_is_another_module() {
        let (pads, _, first) = mini(0, [0.0; 2]);
        let body = [[-6.6, -8.2], [6.6, 4.3]];
        let f = Footing { names: &["ESP32-C3-MINI-1U"], body, pads: &pads, first: Some(first) };
        let Casing::Radio(r) = recognize(&f).unwrap().casing else { panic!() };
        assert_eq!((r.body, r.antenna, r.reach), ([13.2, 12.5], Socket, 0.0));
    }

    fn row_of(n: u32, rows: u32, turns: u8, pitch: f32) -> (Vec<Land>, [P2; 2]) {
        let place = |x: f32, y: f32| turned([x * pitch, y * pitch], turns);
        let pads = (0..n).flat_map(|i| (0..rows).map(move |r| (r as f32, -(i as f32))));
        let land = |(x, y)| Land { at: place(x, y), half: [0.85; 2], hole: Some(1.0) };
        let (a, b) = (place(-0.5, 0.5), place(rows as f32 - 0.5, 0.5 - n as f32));
        let body = [[a[0].min(b[0]), a[1].min(b[1])], [a[0].max(b[0]), a[1].max(b[1])]];
        (pads.map(land).collect(), body)
    }

    #[test]
    fn finds_headers_by_their_pins() {
        for turns in 0..4 {
            for rows in [1, 2] {
                let (pads, body) = row_of(6, rows, turns, 2.54);
                let f = Footing { names: &["J6"], body, pads: &pads, first: None };
                let found = recognize(&f).unwrap();
                assert_eq!(found.turns, turns % 2);
                // Each pin goes through its hole.
                let solid = found.solid(&[], &[]);
                let gold = solid.pieces.iter().find(|p| p.material == crate::GOLD).unwrap();
                for land in &pads {
                    let near = |p: &[f32; 3]| (0..2).all(|i| (p[i] - land.at[i]).abs() < 0.33);
                    assert!(
                        gold.points.iter().any(|p| p[2] < -3.0 && near(p)),
                        "{turns}: {land:?}"
                    );
                }
                let Casing::Header(h) = &found.casing else { panic!() };
                assert_eq!(h.pins, [rows, 6]);
                assert!(!found.is_sure);
                let f = Footing { names: &["PinSocket_1x06"], ..f };
                assert!(matches!(recognize(&f).unwrap().casing, Casing::Strip(_)));
                // A box around the pins is another kind.
                let wide =
                    [[body[0][0] - 2.0, body[0][1] - 2.0], [body[1][0] + 2.0, body[1][1] + 2.0]];
                assert_eq!(recognize(&Footing { names: &["J6"], body: wide, ..f }), None);
            }
        }
    }

    #[test]
    fn others_stay_what_they_are() {
        let (pads, body, first) = mini(0, [0.0; 2]);
        let body = [body[0], [body[1][0] + 2.0, body[1][1]]];
        assert_eq!(
            recognize(&Footing { names: &["QFN"], body, pads: &pads, first: Some(first) }),
            None
        );
        let few = &pads[..4];
        assert_eq!(
            recognize(&Footing { names: &["ESP32-C3-MINI-1"], body, pads: few, first: None }),
            None
        );
    }
}
