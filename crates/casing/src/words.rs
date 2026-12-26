//! A casing as one line of text, which a footprint keeps in a field:
//!
//! `gull body=3.9x4.9 span=6x6 height=1.75 standoff=0.15 lead=0.42x0.7x0.21 pitch=1.27 pins=4x0`

use crate::{Antenna, Balls, Casing, Chip, ChipKind, Dual, GullWing, Header, Mask, NoLead, Pins};
use crate::{Back, Radio, Strip, Tab, Upright};
use std::collections::HashMap;
use std::fmt;
use std::str::FromStr;

/// The field of a footprint that has this text.
pub const FIELD: &str = "Body";

fn short(v: f32) -> String {
    let text = format!("{v:.3}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

const ANTENNAS: [(&str, Antenna); 5] = [
    ("pin", Antenna::Pin),
    ("printed", Antenna::Printed),
    ("chip", Antenna::Chip),
    ("patch", Antenna::Patch),
    ("socket", Antenna::Socket),
];
const BACKS: [(&str, Back); 4] = [
    ("tab", Back::Tab),
    ("plastic", Back::Plastic),
    ("plate", Back::Plate),
    ("round", Back::Round),
];
const MASKS: [(&str, Mask); 3] =
    [("black", Mask::Black), ("blue", Mask::Blue), ("green", Mask::Green)];

fn list(values: &[f32]) -> String {
    values.iter().map(|v| short(*v)).collect::<Vec<_>>().join("x")
}

impl fmt::Display for Pins {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "pitch={} pins={}x{}", short(self.pitch), self.rows, self.columns)?;
        if !self.gaps.is_empty() {
            let gaps: Vec<String> = self.gaps.iter().map(u32::to_string).collect();
            write!(f, " gaps={}", gaps.join(","))?;
        }
        Ok(())
    }
}

impl fmt::Display for Casing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let middle =
            |m: &Option<[f32; 2]>| m.map_or(String::new(), |m| format!(" middle={}", list(&m)));
        match self {
            Casing::GullWing(p) => write!(
                f,
                "gull body={} span={} height={} standoff={} lead={} {}{}{}",
                list(&p.body),
                list(&p.span),
                short(p.height),
                short(p.standoff),
                list(&[p.lead_width, p.lead_length, p.lead_thickness]),
                p.pins,
                middle(&p.middle),
                p.first.map_or(String::new(), |f| format!(" first={}", list(&f)))
            ),
            Casing::NoLead(p) => write!(
                f,
                "flat body={} height={} lead={} {}{}{}{}",
                list(&p.body),
                short(p.height),
                list(&[p.lead_width, p.lead_length, p.lead_thickness]),
                p.pins,
                middle(&p.middle),
                if p.is_joined { " joined=1" } else { "" },
                if p.is_turned { " turned=1" } else { "" }
            ),
            Casing::Balls(p) => {
                write!(
                    f,
                    "balls body={} height={} standoff={} ball={} pitch={} pins={}x{}",
                    list(&p.body),
                    short(p.height),
                    short(p.standoff),
                    short(p.ball),
                    list(&p.pitch),
                    p.rows,
                    p.columns
                )?;
                if !p.without.is_empty() {
                    let all: Vec<String> =
                        p.without.iter().map(|(c, r)| format!("{c}.{r}")).collect();
                    write!(f, " without={}", all.join(","))?;
                }
                Ok(())
            }
            Casing::Chip(p) => write!(
                f,
                "{} size={} contact={}",
                if p.kind == ChipKind::Resistor { "resistor" } else { "capacitor" },
                list(&[p.length, p.width, p.height]),
                short(p.contact)
            ),
            Casing::Dual(p) => write!(
                f,
                "dual body={} between={} height={} standoff={} lead={} pitch={} pins={}",
                list(&p.body),
                short(p.between),
                short(p.height),
                short(p.standoff),
                list(&[p.lead_width, p.lead_thickness]),
                short(p.pitch),
                p.rows
            ),
            Casing::Header(p) => write!(
                f,
                "header height={} pin={} pitch={} pins={}x{}",
                short(p.height),
                short(p.pin),
                short(p.pitch),
                p.pins[0],
                p.pins[1]
            ),
            Casing::Strip(p) => write!(
                f,
                "socket height={} pin={} pitch={} pins={}x{}",
                short(p.height),
                short(p.pin),
                short(p.pitch),
                p.pins[0],
                p.pins[1]
            ),
            Casing::Tab(p) => {
                write!(
                    f,
                    "tab body={} span={} out={} height={} standoff={} lead={} pitch={} pins={} tab={}",
                    list(&p.body),
                    short(p.span),
                    short(p.out),
                    short(p.height),
                    short(p.standoff),
                    list(&p.lead),
                    short(p.pitch),
                    p.rows,
                    list(&p.tab)
                )?;
                if !p.cut.is_empty() {
                    let all: Vec<String> = p.cut.iter().map(u32::to_string).collect();
                    write!(f, " cut={}", all.join(","))?;
                }
                Ok(())
            }
            Casing::Upright(p) => write!(
                f,
                "upright back={} body={} height={} lead={} pitch={} pins={} behind={}",
                BACKS.iter().find(|b| b.1 == p.back).map_or("tab", |b| b.0),
                list(&p.body),
                short(p.height),
                list(&p.lead),
                short(p.pitch),
                p.rows,
                short(p.behind)
            ),
            Casing::Radio(p) => write!(
                f,
                "radio body={} height={} board={} antenna={} reach={} mask={}{}",
                list(&p.body),
                short(p.height),
                short(p.board),
                ANTENNAS.iter().find(|a| a.1 == p.antenna).map_or("pin", |a| a.0),
                short(p.reach),
                MASKS.iter().find(|m| m.1 == p.mask).map_or("black", |m| m.0),
                if p.is_open { " open=1" } else { "" },
            ),
        }
    }
}

/// The text does not describe a body that can be made.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct NotABody(pub String);

impl fmt::Display for NotABody {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "this is not the body of a part: {}", self.0)
    }
}

impl std::error::Error for NotABody {}

struct Words<'a>(HashMap<&'a str, &'a str>);

impl Words<'_> {
    fn numbers<const N: usize>(&self, key: &str) -> Result<[f32; N], NotABody> {
        let wrong = || NotABody(format!("{key} is missing or wrong"));
        let text = self.0.get(key).ok_or_else(wrong)?;
        let all: Option<Vec<f32>> = text.split('x').map(|n| n.parse().ok()).collect();
        let all: [f32; N] = all.and_then(|a| a.try_into().ok()).ok_or_else(wrong)?;
        // Nothing larger is soldered on a board, and nothing below zero is there.
        if all.iter().all(|v| (0.0..1000.0).contains(v)) { Ok(all) } else { Err(wrong()) }
    }

    fn middle(&self) -> Result<Option<[f32; 2]>, NotABody> {
        self.0.contains_key("middle").then(|| self.numbers("middle")).transpose()
    }

    fn pins(&self) -> Result<Pins, NotABody> {
        let [pitch] = self.numbers("pitch")?;
        let [rows, columns] = self.numbers("pins")?.map(|n: f32| n as u32);
        let gaps = self.0.get("gaps").into_iter().flat_map(|g| g.split(','));
        let gaps: Result<Vec<u32>, _> = gaps.map(str::parse).collect();
        Ok(Pins { rows, columns, pitch, gaps: gaps.map_err(|_| NotABody("gaps is wrong".into()))? })
    }
}

impl FromStr for Casing {
    type Err = NotABody;

    fn from_str(text: &str) -> Result<Casing, NotABody> {
        let mut words = text.split_whitespace();
        let kind = words.next().unwrap_or("");
        let w = Words(words.filter_map(|w| w.split_once('=')).collect());
        let casing = match kind {
            "gull" => {
                let [lead_width, lead_length, lead_thickness] = w.numbers("lead")?;
                let ([height], [standoff]) = (w.numbers("height")?, w.numbers("standoff")?);
                Casing::GullWing(GullWing {
                    body: w.numbers("body")?,
                    span: w.numbers("span")?,
                    height,
                    standoff,
                    lead_width,
                    lead_length,
                    lead_thickness,
                    pins: w.pins()?,
                    middle: w.middle()?,
                    first: w.0.contains_key("first").then(|| w.numbers("first")).transpose()?,
                })
            }
            "flat" => {
                let [lead_width, lead_length, lead_thickness] = w.numbers("lead")?;
                let [height] = w.numbers("height")?;
                Casing::NoLead(NoLead {
                    body: w.numbers("body")?,
                    height,
                    lead_width,
                    lead_length,
                    lead_thickness,
                    pins: w.pins()?,
                    middle: w.middle()?,
                    is_joined: w.0.get("joined").is_some_and(|j| *j == "1"),
                    is_turned: w.0.get("turned").is_some_and(|j| *j == "1"),
                })
            }
            "balls" => {
                let ([height], [standoff]) = (w.numbers("height")?, w.numbers("standoff")?);
                let [rows, columns] = w.numbers("pins")?.map(|n: f32| n as u32);
                let [ball] = w.numbers("ball")?;
                let place = |p: &str| {
                    let (c, r) = p.split_once('.')?;
                    Some((c.parse().ok()?, r.parse().ok()?))
                };
                let without = w.0.get("without").into_iter().flat_map(|t| t.split(','));
                let without: Option<Vec<(u32, u32)>> = without.map(place).collect();
                let without = without.ok_or_else(|| NotABody("without is wrong".into()))?;
                let (body, pitch) = (w.numbers("body")?, w.numbers("pitch")?);
                Casing::Balls(Balls { body, height, standoff, ball, pitch, columns, rows, without })
            }
            "resistor" | "capacitor" => {
                let resistor = kind == "resistor";
                let kind = if resistor { ChipKind::Resistor } else { ChipKind::Capacitor };
                let ([length, width, height], [contact]) =
                    (w.numbers("size")?, w.numbers("contact")?);
                Casing::Chip(Chip { kind, length, width, height, contact })
            }
            "dual" => {
                let [lead_width, lead_thickness] = w.numbers("lead")?;
                let ([height], [standoff]) = (w.numbers("height")?, w.numbers("standoff")?);
                let ([between], [pitch]) = (w.numbers("between")?, w.numbers("pitch")?);
                let [rows] = w.numbers("pins")?.map(|n: f32| n as u32);
                Casing::Dual(Dual {
                    body: w.numbers("body")?,
                    between,
                    height,
                    standoff,
                    lead_width,
                    lead_thickness,
                    pitch,
                    rows,
                })
            }
            "header" => {
                let ([height], [pin], [pitch]) =
                    (w.numbers("height")?, w.numbers("pin")?, w.numbers("pitch")?);
                let pins = w.numbers("pins")?.map(|n: f32| n as u32);
                Casing::Header(Header { height, pin, pitch, pins })
            }
            "socket" => {
                let ([height], [pin], [pitch]) =
                    (w.numbers("height")?, w.numbers("pin")?, w.numbers("pitch")?);
                let pins = w.numbers("pins")?.map(|n: f32| n as u32);
                Casing::Strip(Strip { height, pin, pitch, pins })
            }
            "tab" => {
                let ([span], [out], [height], [standoff], [pitch]) = (
                    w.numbers("span")?,
                    w.numbers("out")?,
                    w.numbers("height")?,
                    w.numbers("standoff")?,
                    w.numbers("pitch")?,
                );
                let [rows] = w.numbers("pins")?.map(|n: f32| n as u32);
                let cut = w.0.get("cut").into_iter().flat_map(|t| t.split(','));
                let cut: Result<Vec<u32>, _> = cut.map(str::parse).collect();
                Casing::Tab(Tab {
                    body: w.numbers("body")?,
                    span,
                    out,
                    height,
                    standoff,
                    lead: w.numbers("lead")?,
                    pitch,
                    rows,
                    cut: cut.map_err(|_| NotABody("cut is wrong".into()))?,
                    tab: w.numbers("tab")?,
                })
            }
            "upright" => {
                let ([height], [pitch], [behind]) =
                    (w.numbers("height")?, w.numbers("pitch")?, w.numbers("behind")?);
                let [rows] = w.numbers("pins")?.map(|n: f32| n as u32);
                let word = w.0.get("back").copied().unwrap_or("");
                let back = BACKS.iter().find(|b| b.0 == word);
                Casing::Upright(Upright {
                    back: back.ok_or_else(|| NotABody("back is not known".into()))?.1,
                    body: w.numbers("body")?,
                    height,
                    lead: w.numbers("lead")?,
                    pitch,
                    rows,
                    behind,
                })
            }
            "radio" => {
                let ([height], [board], [reach]) =
                    (w.numbers("height")?, w.numbers("board")?, w.numbers("reach")?);
                let word = |key: &str| w.0.get(key).copied().unwrap_or("");
                let antenna = ANTENNAS.iter().find(|a| a.0 == word("antenna"));
                let mask = MASKS.iter().find(|m| m.0 == word("mask"));
                let unknown = || NotABody("antenna or mask is not known".into());
                Casing::Radio(Radio {
                    body: w.numbers("body")?,
                    height,
                    board,
                    antenna: antenna.ok_or_else(unknown)?.1,
                    reach,
                    mask: mask.ok_or_else(unknown)?.1,
                    is_open: word("open") == "1",
                })
            }
            _ => return Err(NotABody(format!("{kind:?} is not known"))),
        };
        casing.check()?;
        Ok(casing)
    }
}

impl Casing {
    /// The same part, as high as a person says. `None` if that cannot be.
    pub fn with_height(mut self, to: f32) -> Option<Casing> {
        let height = match &mut self {
            Casing::GullWing(p) => &mut p.height,
            Casing::NoLead(p) => &mut p.height,
            Casing::Balls(p) => &mut p.height,
            Casing::Chip(p) => &mut p.height,
            Casing::Dual(p) => &mut p.height,
            Casing::Header(p) => &mut p.height,
            Casing::Strip(p) => &mut p.height,
            Casing::Radio(p) => &mut p.height,
            Casing::Tab(p) => &mut p.height,
            Casing::Upright(p) => &mut p.height,
        };
        *height = to;
        self.check().ok()?;
        Some(self)
    }

    /// Whether the dimensions go together.
    pub fn check(&self) -> Result<(), NotABody> {
        const MOST: u32 = 10_000;
        let need = |ok: bool, why: &str| if ok { Ok(()) } else { Err(NotABody(why.to_owned())) };
        let count = |p: &Pins| p.rows as u64 * 2 + p.columns as u64 * 2;
        let fits = |p: &Pins, body: [f32; 2], extra: f32| {
            let long = |n: u32| n.saturating_sub(1) as f32 * p.pitch;
            long(p.rows) <= body[1] + extra && long(p.columns) <= body[0] + extra
        };
        match self {
            Casing::GullWing(p) => {
                need(p.body.iter().all(|b| *b > 0.2), "the body is too small")?;
                need(p.height > p.standoff + 0.1, "it is not higher than its standoff")?;
                need(p.pins.rows == 0 || p.span[0] > p.body[0], "leads end inside the body")?;
                need(p.pins.columns == 0 || p.span[1] > p.body[1], "leads end inside the body")?;
                need(p.lead_thickness > 0.02 && p.lead_width > 0.02, "leads are too thin")?;
                need(p.lead_thickness < 0.6 * p.height, "leads are too thick")?;
                need((1..=MOST as u64).contains(&count(&p.pins)), "the number of pins is wrong")?;
                let is_near = |f: [f32; 2]| {
                    (0.02..p.body[1]).contains(&f[0]) && (0.0..p.pins.pitch).contains(&f[1])
                };
                need(p.first.is_none_or(is_near), "the first lead does not fit")?;
                need(fits(&p.pins, p.body, 0.5), "the pins do not fit along the body")
            }
            Casing::NoLead(p) => {
                need(p.body.iter().all(|b| *b > 0.2), "the body is too small")?;
                need(p.height > p.lead_thickness + 0.05, "it is not higher than its leads")?;
                need((1..=MOST as u64).contains(&count(&p.pins)), "the number of pins is wrong")?;
                need(p.lead_length > p.lead_width / 2.0, "the contacts are too short")?;
                need(fits(&p.pins, p.body, 0.0), "the pins do not fit along the body")
            }
            Casing::Balls(p) => {
                need(p.height > p.standoff + 0.1, "it is not higher than its balls")?;
                need(p.columns * p.rows > 0 && p.columns.max(p.rows) <= 100, "the grid is wrong")?;
                need(
                    p.ball > 0.02 && p.ball < p.pitch[0].min(p.pitch[1]),
                    "the balls are too large",
                )?;
                let long = [(p.columns - 1) as f32 * p.pitch[0], (p.rows - 1) as f32 * p.pitch[1]];
                need(long[0] < p.body[0] && long[1] < p.body[1], "the balls are outside the body")
            }
            Casing::Chip(p) => {
                need(p.length.min(p.width).min(p.height) > 0.05, "it is too small")?;
                need(p.contact > 0.02 && p.contact < 0.5 * p.length, "the contacts are wrong")
            }
            Casing::Dual(p) => {
                need(p.body.iter().all(|b| *b > 1.0), "the body is too small")?;
                need(p.height > p.standoff + 0.5, "it is not higher than its standoff")?;
                need(p.lead_thickness.min(p.lead_width) > 0.05, "leads are too thin")?;
                need(p.lead_width < 0.8 * p.pitch, "leads are too wide")?;
                need(p.between > p.body[0] / 2.0, "the rows are too close")?;
                need((1..=100).contains(&p.rows), "the number of pins is wrong")?;
                let long = (p.rows - 1) as f32 * p.pitch;
                need(long < p.body[1], "the pins do not fit along the body")
            }
            Casing::Header(p) => {
                need(p.pin > 0.1 && p.pin < 0.6 * p.pitch, "the pins are too thick")?;
                need(p.height > 1.2 * p.pitch, "it is too low")?;
                need((1..=8).contains(&p.pins[0]), "the number of rows is wrong")?;
                need((1..=200).contains(&p.pins[1]), "the number of pins is wrong")
            }
            Casing::Strip(p) => {
                need(p.pin > 0.1 && p.pin < 0.55 * p.pitch, "the pins are too thick")?;
                need(p.height > 1.3 * p.pitch, "it is too low")?;
                need((1..=8).contains(&p.pins[0]), "the number of rows is wrong")?;
                need((1..=200).contains(&p.pins[1]), "the number of pins is wrong")
            }
            Casing::Tab(p) => p.check().map_err(|e| NotABody(e.to_owned())),
            Casing::Upright(p) => p.check().map_err(|e| NotABody(e.to_owned())),
            Casing::Radio(p) => {
                need(p.body.iter().all(|b| *b > 3.0), "the module is too small")?;
                need(p.board > 0.1, "its board is too thin")?;
                need(p.height > p.board + 0.5, "it is not higher than its board")?;
                need(p.reach < 0.8 * p.body[1], "the antenna is too long")
            }
        }
    }
}
