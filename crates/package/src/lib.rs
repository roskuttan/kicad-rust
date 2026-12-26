//! Makes the footprint of any common package from the dimensions in its datasheet, and the symbol
//! of a part from its table of pins ([`PinTable`], [`Symbol`]).
//!
//! ```
//! use ecad_package::{Package, Pins};
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let made = Package::GullWing {
//!     name: "SOIC".to_owned(),
//!     body: ["3.9".parse()?, "4.9".parse()?],
//!     span: ["5.8..6.2".parse()?; 2],
//!     lead_length: "0.4..1.27".parse()?,
//!     lead_width: "0.31..0.51".parse()?,
//!     pitch: 1.27,
//!     pins: Pins { rows: 4, ..Pins::default() },
//!     middle: None,
//!     is_flat: false,
//!     first: None,
//! }
//! .footprint(Default::default())?;
//! assert_eq!(made.name, "SOIC-8_3.9x4.9mm_P1.27mm");
//! # Ok(())
//! # }
//! ```
//!
//! Pads have the same places and sizes as those that KiCad's library team makes for the same
//! dimensions, and names follow their rules, so that a part that the library has already is found.

mod draw;
mod drawn;
mod form;
mod names;
mod pins;
mod size;
mod solder;
mod symbol;

pub use draw::Area;
pub use drawn::Inside;
pub use form::{Field, Form, Mistake, Unmatched, match_pads};
pub use names::plain_pin_name;
pub use pins::{Kind, Pin, PinTable, Side};
pub use size::{NotASize, Size};
pub use solder::Density;
pub use symbol::{MadeSymbol, Symbol};

use draw::{Drawing, Pad, Shape};
use ecad_sexpr::{Doc, Style};
use solder::{Lead, Rows, Solder, ball_pad};
use std::fmt;

/// How many pins there are at each side.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Pins {
    /// At the left, and the same at the right.
    pub rows: u32,
    /// At the bottom, and the same at the top. 0 for a part with pins at two sides.
    pub columns: u32,
    /// Places without a pin, counted from 1 like pins: a SOT-23-5 has 3 rows and nothing at 5.
    pub gaps: Vec<u32>,
    /// The number of a gap is left out too. Otherwise the pins after it have the numbers from
    /// there on.
    pub keeps_numbers: bool,
}

impl Pins {
    fn places(&self) -> u64 {
        2 * self.rows as u64 + 2 * self.columns as u64
    }
}

/// A package with its dimensions in millimetres. The first pin is at the top left.
#[derive(Clone, PartialEq, Debug)]
pub enum Package {
    /// Leads that stand out at the sides: SOIC, SSOP, TSSOP, SOT-23, QFP.
    GullWing {
        /// Such as `SOIC`.
        name: String,
        /// Width and height.
        body: [Size; 2],
        /// From the tip of a lead to that of the one on the other side, across and down.
        span: [Size; 2],
        /// The part of a lead that lies on the board.
        lead_length: Size,
        lead_width: Size,
        pitch: f64,
        pins: Pins,
        /// The size of the metal area under the part.
        middle: Option<[Size; 2]>,
        /// The leads leave the body flat on the board, without a bend.
        is_flat: bool,
        /// The width of the first lead where it is wider than the others, and how far it stands
        /// nearer to the middle: SOT-143.
        first: Option<(Size, f64)>,
    },
    /// Contacts under the edge of the body: QFN, DFN, SON.
    NoLead {
        name: String,
        body: [Size; 2],
        /// Of the contacts at the left and right, and of those at the top and bottom.
        lead_length: [Size; 2],
        lead_width: Size,
        /// From the edge of the body to the contact. Mostly 0.
        inset: Size,
        pitch: f64,
        pins: Pins,
        middle: Option<[Size; 2]>,
        /// The metal in the middle is turned by 45°, and the contacts have a corner less to make
        /// room for it: DFN of 1 × 1 mm with 4 contacts.
        is_turned: bool,
    },
    /// Contacts under two edges, and a metal area that is one with those of the second row:
    /// PowerPAK, TDSON, WPAK.
    Joined {
        name: String,
        /// Across, and along the contacts.
        body: [Size; 2],
        lead_length: Size,
        lead_width: Size,
        pitch: f64,
        /// In each of the two rows.
        rows: u32,
        /// From the contacts of the second row inwards, and along them.
        metal: [Size; 2],
        /// The number of all that is one with the metal. `None` if the second row counts on, and
        /// the metal has the first number of it.
        joined: Option<u32>,
    },
    /// Balls in a grid: BGA, CSP.
    Balls {
        name: String,
        body: [Size; 2],
        ball: Size,
        /// Across and down.
        pitch: [f64; 2],
        columns: u32,
        rows: u32,
        /// Places without a ball, such as `A1`.
        without: Vec<String>,
    },
    /// Two contacts at the ends: resistors, capacitors.
    Chip {
        name: String,
        /// Along the part.
        length: Size,
        width: Size,
        /// Of one contact, along the part.
        contact: Size,
        /// Whether it matters which way round it is, as for diodes.
        has_first: bool,
    },
    /// Leads through the board in one or two rows: DIP, SIP, pin headers.
    Through {
        name: String,
        body: [Size; 2],
        /// The thickest a lead gets, corner to corner.
        lead: f64,
        pitch: f64,
        /// Pins in one row.
        rows: u32,
        /// From one row to the other. `None` for a single row.
        between: Option<f64>,
        /// Counts across the rows, as pin headers do, and not around the part.
        in_pairs: bool,
    },
    /// Leads at the left and a wide metal tab at the right: TO-252, TO-263, SOT-223, SOT-89.
    Tab {
        name: String,
        /// Away from the leads, and along them.
        body: [Size; 2],
        /// From the tips of the leads to the end of the tab.
        span: Size,
        /// How far the tab stands out of the body.
        out: Size,
        lead_length: Size,
        lead_width: Size,
        pitch: f64,
        /// `rows` with the leads that are cut short. These are the `gaps` too and keep their
        /// numbers.
        pins: Pins,
        /// What of the tab lies on the board, away from the leads and along them.
        tab: [Size; 2],
        /// The number of its pad. `None` for that of a lead that is cut short, or the next one.
        tab_pin: Option<u32>,
    },
    /// A body that stands on a row of leads: TO-220, TO-247, TO-92.
    Upright {
        name: String,
        /// Along the leads, and from the front to the back.
        body: [Size; 2],
        /// The thickest a lead gets, corner to corner.
        lead: f64,
        pitch: f64,
        rows: u32,
        /// From the middle of the leads to the back.
        behind: f64,
    },
}

/// A footprint that was made.
#[derive(Clone, PartialEq, Debug)]
pub struct Made {
    /// By the rules of KiCad's library, such as `SOIC-8_3.9x4.9mm_P1.27mm`.
    pub name: String,
    pub description: String,
    /// The file, which KiCad 8 and later reads.
    pub text: String,
    /// The number of each pad, and where it is.
    pub pads: Vec<(String, Area)>,
}

impl Made {
    /// Writes down how high the part is, in millimetres. The 3D view shows it so, as long as there
    /// is no model.
    pub fn with_height(self, height: f64) -> Result<Made, Wrong> {
        if !(0.05..200.0).contains(&height) {
            return wrong("The height must be between 0.05 and 200 mm.");
        }
        Ok(self.with_field("Height", &format!("{}mm", short(height))))
    }

    /// Adds a hidden field to the footprint.
    pub fn with_field(mut self, name: &str, value: &str) -> Made {
        let quoted = |t: &str| t.replace('\\', "\\\\").replace('"', "\\\"");
        let field = format!(
            "(property \"{}\" \"{}\" (at 0 0 0) (unlocked yes) (layer \"F.Fab\") (hide yes) \
             (effects (font (size 1 1) (thickness 0.15))))",
            quoted(name),
            quoted(value)
        );
        // After the other fields.
        let at = self.text.find("(fp_text user").expect("each footprint has one");
        self.text.insert_str(at, &field);
        let doc = Doc::parse(self.text).expect("it was written here");
        self.text = doc.write(Style::Normal);
        self
    }
}

/// What is wrong with the dimensions, in words for the person who typed them.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Wrong(pub String);

impl fmt::Display for Wrong {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Wrong {}

/// How many pins there are, if the gaps make sense.
fn check_gaps(pins: &Pins) -> Result<u64, Wrong> {
    let places = pins.places();
    for (i, gap) in pins.gaps.iter().enumerate() {
        if !(1..=places).contains(&(*gap as u64)) {
            return wrong(format!("Place {gap} cannot be empty: there are only {places} places."));
        }
        if pins.gaps[..i].contains(gap) {
            return wrong(format!("Place {gap} is named twice."));
        }
    }
    Ok(places - pins.gaps.len() as u64)
}

fn wrong<T>(why: impl Into<String>) -> Result<T, Wrong> {
    Err(Wrong(why.into()))
}

/// Between metal that is turned and the contacts around it.
const TURNED: f64 = 0.15;

/// The usual width of the leads.
fn lead_width(package: &Package) -> f64 {
    match package {
        Package::GullWing { lead_width, .. } | Package::NoLead { lead_width, .. } => {
            lead_width.nominal
        }
        _ => 0.0,
    }
}

/// More pins than any package has.
const MOST: u32 = 5000;

/// Letters for the rows of a grid. Those that look like digits are left out.
const LETTERS: &[u8] = b"ABCDEFGHJKLMNPRTUVWY";

/// `A` for 0, `Y` for 19 and `AA` for 20.
pub fn row_name(mut row: u32) -> String {
    let n = LETTERS.len() as u32;
    let mut name = Vec::new();
    loop {
        name.insert(0, LETTERS[(row % n) as usize]);
        match (row / n).checked_sub(1) {
            Some(next) => row = next,
            None => return String::from_utf8_lossy(&name).into_owned(),
        }
    }
}

/// Without zeros at the end.
fn short(value: f64) -> String {
    let text = format!("{value:.3}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

fn two(size: [Size; 2]) -> String {
    format!("{}x{}", short(size[0].nominal), short(size[1].nominal))
}

/// What all kinds have in common once their pads are known.
struct Plan {
    name: String,
    what: String,
    body: Area,
    pads: Vec<Pad>,
    room: f64,
    has_first: bool,
}

impl Package {
    pub fn footprint(&self, density: Density) -> Result<Made, Wrong> {
        self.check()?;
        let plan = match self {
            Package::GullWing { .. } | Package::NoLead { .. } => self.leads(density)?,
            Package::Balls { .. } => self.balls(density)?,
            Package::Chip { .. } => self.chip(density),
            Package::Through { .. } => self.through()?,
            Package::Joined { .. } => self.joined(density)?,
            Package::Tab { .. } => self.tab(density)?,
            Package::Upright { .. } => self.upright()?,
        };
        plan.check(match self {
            Package::Joined { rows, .. } => *rows as usize,
            _ => usize::MAX,
        })?;
        let description = format!("{}, made from its dimensions with pads by IPC-7351B", plan.what);
        let drawing = Drawing {
            name: &plan.name,
            description: &description,
            tags: self.kind(),
            body: plan.body,
            pads: &plan.pads,
            room: plan.room,
            has_first: plan.has_first,
        };
        let text = drawing.write();
        let pads = plan.pads.into_iter().map(|p| (p.number, p.area)).collect();
        Ok(Made { name: plan.name, description, text, pads })
    }

    fn kind(&self) -> &str {
        match self {
            Package::GullWing { name, .. }
            | Package::NoLead { name, .. }
            | Package::Balls { name, .. }
            | Package::Chip { name, .. }
            | Package::Through { name, .. }
            | Package::Joined { name, .. }
            | Package::Tab { name, .. }
            | Package::Upright { name, .. } => name,
        }
    }

    fn check(&self) -> Result<(), Wrong> {
        let mut sizes: Vec<(&str, Size)> = Vec::new();
        let (count, pitch) = match self {
            Package::GullWing {
                body,
                span,
                lead_length,
                lead_width,
                pitch,
                pins,
                middle,
                first,
                ..
            } => {
                sizes.extend(first.map(|f| ("width of the first lead", f.0)));
                if first.is_some_and(|f| !(0.0..*pitch).contains(&f.1)) {
                    return wrong("The first lead can only stand nearer to the middle.");
                }
                sizes.extend([("body width", body[0]), ("body height", body[1])]);
                sizes.extend([("lead length", *lead_length), ("lead width", *lead_width)]);
                if pins.rows > 0 {
                    sizes.push(("width over the leads", span[0]));
                    if span[0].max < body[0].min {
                        return wrong("The width over the leads is smaller than the body.");
                    }
                }
                if pins.columns > 0 {
                    sizes.push(("height over the leads", span[1]));
                    if span[1].max < body[1].min {
                        return wrong("The height over the leads is smaller than the body.");
                    }
                }
                let middle = middle.iter().flatten().map(|m| ("pad in the middle", *m));
                sizes.extend(middle);
                (check_gaps(pins)?, [*pitch; 2])
            }
            Package::NoLead {
                body,
                lead_length,
                lead_width,
                pitch,
                pins,
                middle,
                is_turned,
                ..
            } => {
                if *is_turned && (pins.rows != 2 || pins.columns != 0 || middle.is_none()) {
                    return wrong("Metal that is turned needs 4 contacts, one at each corner.");
                }
                sizes.extend([("body width", body[0]), ("body height", body[1])]);
                sizes.extend([("contact width", *lead_width), ("contact length", lead_length[0])]);
                sizes.push(("contact length", lead_length[1]));
                let middle = middle.iter().flatten().map(|m| ("pad in the middle", *m));
                sizes.extend(middle);
                (check_gaps(pins)?, [*pitch; 2])
            }
            Package::Joined { body, lead_length, lead_width, pitch, rows, metal, .. } => {
                sizes.extend([("body width", body[0]), ("body height", body[1])]);
                sizes.extend([("contact width", *lead_width), ("contact length", *lead_length)]);
                sizes.extend(metal.iter().map(|m| ("metal area", *m)));
                if metal[0].nominal + 2.0 * lead_length.nominal >= body[0].nominal {
                    return wrong("The metal area reaches the contacts of the first row.");
                }
                (*rows as u64 * 2, [*pitch; 2])
            }
            Package::Balls { body, ball, pitch, columns, rows, .. } => {
                sizes.extend([("body width", body[0]), ("body height", body[1]), ("ball", *ball)]);
                (*columns as u64 * *rows as u64, *pitch)
            }
            Package::Chip { length, width, contact, .. } => {
                sizes.extend([("length", *length), ("width", *width), ("contact", *contact)]);
                if contact.nominal * 2.0 >= length.nominal {
                    return wrong("The two contacts together are longer than the part.");
                }
                (2, [1.0; 2])
            }
            Package::Through { body, lead, pitch, rows, between, .. } => {
                sizes.extend([("body width", body[0]), ("body height", body[1])]);
                sizes.push(("lead", Size::exact(*lead)));
                sizes.extend(between.map(|b| ("distance of the rows", Size::exact(b))));
                (*rows as u64 * if between.is_some() { 2 } else { 1 }, [*pitch; 2])
            }
            Package::Tab { body, span, out, lead_length, lead_width, pitch, pins, tab, .. } => {
                sizes.extend([("body width", body[0]), ("body height", body[1])]);
                sizes.extend([("lead length", *lead_length), ("lead width", *lead_width)]);
                sizes.extend([("length with the leads", *span)]);
                sizes.extend([("tab length", tab[0]), ("tab width", tab[1])]);
                if span.nominal <= body[0].nominal + out.nominal {
                    return wrong(
                        "The length with leads and tab is smaller than the body and the tab.",
                    );
                }
                if pins.gaps.iter().any(|g| *g == 0 || *g > pins.rows) {
                    return wrong(format!("There are only {} places for leads.", pins.rows));
                }
                let left = pins.rows as u64 - (pins.gaps.len() as u64).min(pins.rows as u64);
                (left, [*pitch; 2])
            }
            Package::Upright { body, lead, pitch, rows, behind, .. } => {
                sizes.extend([("body width", body[0]), ("body thickness", body[1])]);
                sizes.push(("lead", Size::exact(*lead)));
                if !(0.0..body[1].max).contains(behind) {
                    return wrong(
                        "The leads have to be between the front and the back of the body.",
                    );
                }
                (*rows as u64, [*pitch; 2])
            }
        };
        for (what, size) in sizes {
            if !size.is_real() || size.nominal <= 0.0 {
                return wrong(format!("The {what} has to be more than 0 and at most 500 mm."));
            }
        }
        if !pitch.iter().all(|p| p.is_finite() && (0.05..=100.0).contains(p)) {
            return wrong("The pitch has to be between 0.05 and 100 mm.");
        }
        if count == 0 || count > MOST as u64 {
            return wrong(format!("There have to be 1 to {MOST} pins."));
        }
        Ok(())
    }

    /// Pads in rows at two or four sides, counted from the top left against the clock.
    fn leads(&self, density: Density) -> Result<Plan, Wrong> {
        let (mut wide, mut turned) = (None, false);
        let (name, body, pitch, pins, middle, solder, across, down) = match self {
            Package::GullWing {
                name,
                body,
                span,
                lead_length,
                lead_width,
                pitch,
                pins,
                middle,
                is_flat,
                first,
            } => {
                wide = *first;
                let lead =
                    if *is_flat { Lead::Flat } else { Lead::GullWing { is_fine: *pitch < 0.625 } };
                let solder = Solder::of(lead, density);
                let rows = |i: usize| {
                    let gap = span[i] - *lead_length * 2.0;
                    Rows::new(&solder, span[i], gap, *lead_width)
                };
                (name, body, *pitch, pins, middle, solder, rows(0), rows(1))
            }
            Package::NoLead {
                name,
                body,
                lead_length,
                lead_width,
                inset,
                pitch,
                pins,
                middle,
                is_turned,
            } => {
                turned = *is_turned;
                let lead = if inset.nominal > 0.0 { Lead::NonePulledBack } else { Lead::None };
                let solder = Solder::of(lead, density);
                let rows = |i: usize| {
                    let span = body[i] - *inset * 2.0;
                    Rows::new(&solder, span, span - lead_length[i] * 2.0, *lead_width)
                };
                (name, body, *pitch, pins, middle, solder, rows(0), rows(1))
            }
            _ => unreachable!("only these two have leads in rows"),
        };
        for (count, side) in [(pins.rows, body[1]), (pins.columns, body[0])] {
            let long = (count.max(1) - 1) as f64 * pitch;
            if long > side.max {
                return wrong(format!(
                    "{count} pins with a pitch of {} mm are {} mm long, but the body has only {} mm.",
                    short(pitch),
                    short(long),
                    short(side.max)
                ));
            }
        }
        let size = middle.map(|m| [m[0].nominal, m[1].nominal]).unwrap_or_default();
        let (across, down) = if turned {
            (across, down)
        } else {
            (across.clear_of(size[0]), down.clear_of(size[1]))
        };
        let mut pads = Vec::new();
        let mut last = 0;
        let mut side = |count: u32, place: &dyn Fn(f64) -> Area| {
            for i in 0..count {
                last += 1;
                if pins.gaps.contains(&last) {
                    continue;
                }
                let along = (i as f64 - (count - 1) as f64 / 2.0) * pitch;
                let number = if pins.keeps_numbers { last as usize } else { pads.len() + 1 };
                let number = number.to_string();
                let shape = Shape::Rounded;
                pads.push(Pad { number, area: place(along), shape, drill: None, paste: None });
            }
        };
        let upright = (across.length(), across.width);
        let flat = (down.width, down.length());
        side(pins.rows, &|v| Area { at: (-across.at(), v), size: upright });
        side(pins.columns, &|v| Area { at: (v, down.at()), size: flat });
        side(pins.rows, &|v| Area { at: (across.at(), -v), size: upright });
        side(pins.columns, &|v| Area { at: (-v, -down.at()), size: flat });
        if let (Some((width, shift)), Some(first)) = (wide, pads.first_mut()) {
            first.area.at.1 += shift;
            first.area.size.1 += width.nominal - lead_width(self);
        }
        if turned {
            // How far the turned metal reaches along x + y, and the space beside it.
            let reach = (size[0].max(size[1]) + 2.0 * TURNED) / 2f64.sqrt();
            for p in &mut pads {
                let ((x, y), (w, h)) = (p.area.at, p.area.size);
                let corner = x.abs() - w / 2.0 + y.abs() - h / 2.0;
                let cut = (reach - corner).max(0.0);
                if cut > (0.8 * w.min(h)).min(0.45 * w.max(h)) {
                    return wrong("The metal in the middle leaves no room for the contacts.");
                }
                p.shape = Shape::Cut(cut);
            }
        }
        let count = pads.len();
        // `SOT-23-5` has the number in its name already.
        let family = name.strip_suffix(&format!("-{count}")).unwrap_or(name);
        let mut full = format!("{family}-{count}");
        if middle.is_some() {
            // One opening for paste in each 1.5 mm.
            let parts = |v: f64| (v / 1.5).ceil().clamp(1.0, 20.0) as u32;
            pads.push(Pad {
                number: (if pins.keeps_numbers { last as usize } else { count } + 1).to_string(),
                area: Area::centred(size[0], size[1]),
                shape: if turned { Shape::Turned } else { Shape::Rect },
                drill: None,
                paste: Some((parts(size[0]), parts(size[1]))),
            });
            full.push_str("-1EP");
        }
        full.push_str(&format!("_{}mm_P{}mm", two(*body), short(pitch)));
        if let Some(m) = middle {
            full.push_str(&format!("_EP{}mm", two(*m)));
        }
        Ok(Plan {
            what: format!("{name}, {count} pins, {} mm, pitch {} mm", two(*body), short(pitch)),
            name: full,
            body: Area::centred(body[0].nominal, body[1].nominal),
            pads,
            room: solder.courtyard,
            has_first: true,
        })
    }

    fn joined(&self, density: Density) -> Result<Plan, Wrong> {
        let Package::Joined { name, body, lead_length, lead_width, pitch, rows, metal, joined } =
            self
        else {
            unreachable!("only called for these")
        };
        let solder = Solder::of(Lead::None, density);
        let across = Rows::new(&solder, body[0], body[0] - *lead_length * 2.0, *lead_width);
        let size = [metal[0].nominal, metal[1].nominal];
        let right = body[0].nominal / 2.0 - lead_length.nominal;
        let left = right - size[0];
        // The first row keeps its distance to the metal, on whichever side of the middle it ends.
        const APART: f64 = 0.2;
        let outer = across.at() + across.length() / 2.0;
        let inner = (across.at() - across.length() / 2.0).max(APART - left);
        // Those of the second row reach a little into the metal, so that all is one copper.
        let first = Area { at: (-(outer + inner) / 2.0, 0.0), size: (outer - inner, across.width) };
        let start = right - 0.1;
        let second = Area { at: ((outer + start) / 2.0, 0.0), size: (outer - start, across.width) };
        if first.size.0 < 0.2 || (*rows - 1) as f64 * pitch > body[1].max {
            return wrong("The contacts do not fit under the body.");
        }
        let mut pads = Vec::new();
        for i in 0..rows * 2 {
            let along = ((i % rows) as f64 - (rows - 1) as f64 / 2.0) * pitch;
            let area = match i < *rows {
                true => Area { at: (first.at.0, along), ..first },
                false => Area { at: (second.at.0, -along), ..second },
            };
            let number = joined.filter(|_| i >= *rows).unwrap_or(i + 1).to_string();
            pads.push(Pad { number, area, shape: Shape::Rounded, drill: None, paste: None });
        }
        let parts = |v: f64| (v / 1.5).ceil().clamp(1.0, 20.0) as u32;
        pads.push(Pad {
            number: joined.unwrap_or(rows + 1).to_string(),
            area: Area { at: ((left + right) / 2.0, 0.0), size: (size[0], size[1]) },
            shape: Shape::Rect,
            drill: None,
            paste: Some((parts(size[0]), parts(size[1]))),
        });
        let count = rows * 2;
        let family = name.strip_suffix(&format!("-{count}")).unwrap_or(name);
        Ok(Plan {
            what: format!("{name}, {count} pins, {} mm, pitch {} mm", two(*body), short(*pitch)),
            name: format!(
                "{family}-{count}-1EP_{}mm_P{}mm_EP{}mm",
                two(*body),
                short(*pitch),
                two(*metal)
            ),
            body: Area::centred(body[0].nominal, body[1].nominal),
            pads,
            room: solder.courtyard,
            has_first: true,
        })
    }

    fn balls(&self, density: Density) -> Result<Plan, Wrong> {
        let Package::Balls { name, body, ball, pitch, columns, rows, without } = self else {
            unreachable!("only called for these")
        };
        // Flat contacts have pads as large as they are.
        let is_flat = name.to_uppercase().contains("LGA");
        let size = if is_flat { ball.nominal } else { ball_pad(ball.nominal, density) };
        let mut pads = Vec::new();
        for (row, column) in (0..*rows).flat_map(|r| (0..*columns).map(move |c| (r, c))) {
            let number = format!("{}{}", row_name(row), column + 1);
            if without.iter().any(|w| w.trim().eq_ignore_ascii_case(&number)) {
                continue;
            }
            let along = |i: u32, n: u32, pitch: f64| (i as f64 - (n - 1) as f64 / 2.0) * pitch;
            let at = (along(column, *columns, pitch[0]), along(row, *rows, pitch[1]));
            let area = Area { at, size: (size, size) };
            pads.push(Pad { number, area, shape: Shape::Round, drill: None, paste: None });
        }
        let count = pads.len();
        let step = match pitch {
            [x, y] if x == y => short(*x),
            [x, y] => format!("{}x{}", short(*x), short(*y)),
        };
        Ok(Plan {
            name: format!("{name}-{count}_{}mm_Layout{columns}x{rows}_P{step}mm", two(*body)),
            what: format!("{name}, {count} balls, {} mm, pitch {step} mm", two(*body)),
            body: Area::centred(body[0].nominal, body[1].nominal),
            pads,
            // Room for the tool that takes the part off again.
            room: [0.5, 1.0, 2.0][density as usize],
            has_first: true,
        })
    }

    fn chip(&self, density: Density) -> Plan {
        let Package::Chip { name, length, width, contact, has_first } = self else {
            unreachable!("only called for these")
        };
        let solder = Solder::of(Lead::Chip { is_small: length.nominal < 1.6 }, density);
        let rows = Rows::new(&solder, *length, *length - *contact * 2.0, *width);
        let pad = |number: &str, at: f64| Pad {
            number: number.to_owned(),
            area: Area { at: (at, 0.0), size: (rows.length(), rows.width) },
            shape: Shape::Rounded,
            drill: None,
            paste: None,
        };
        let size = two([*length, *width]);
        Plan {
            name: format!("{name}_{size}mm"),
            what: format!("{name}, 2 contacts, {size} mm"),
            body: Area::centred(length.nominal, width.nominal),
            pads: vec![pad("1", -rows.at()), pad("2", rows.at())],
            room: solder.courtyard,
            has_first: *has_first,
        }
    }

    fn tab(&self, density: Density) -> Result<Plan, Wrong> {
        let Package::Tab {
            name,
            body,
            span,
            out,
            lead_length,
            lead_width,
            pitch,
            pins,
            tab,
            tab_pin,
        } = self
        else {
            unreachable!("only called for these")
        };
        // Small ones lie flat on the board with all of their leads: SOT-89.
        let is_flat = body[0].nominal < 3.0 && tab[0].nominal > out.nominal;
        let lead = if is_flat { Lead::Flat } else { Lead::GullWing { is_fine: false } };
        let solder = Solder::of(lead, density);
        let step = |v: f64| (v / 0.05).round() * 0.05;
        let end = body[0].nominal / 2.0 + out.nominal;
        // Each end takes a part of what the length differs.
        let toe = solder.toe + (span.max - span.min) / 4.0;
        let length = step(lead_length.max + solder.heel + toe);
        let width = Rows::new(&solder, *span, *span, *lead_width).width;
        let left = step(end - span.nominal - toe);
        let mut pads: Vec<Pad> = Vec::new();
        for i in (0..pins.rows).filter(|i| !pins.gaps.contains(&(i + 1))) {
            let along = (i as f64 - (pins.rows - 1) as f64 / 2.0) * pitch;
            let area = Area { at: (left + length / 2.0, along), size: (length, width) };
            let number = (i + 1).to_string();
            pads.push(Pad { number, area, shape: Shape::Rounded, drill: None, paste: None });
        }
        let outer = step(end + toe);
        // Under the body it needs no more than the tab, and stays clear of the leads.
        let long = step(tab[0].max + solder.heel + toe).min(outer - left - length - 0.5);
        let size = (long, step(tab[1].max + 2.0 * solder.side + 0.1));
        let own = tab_pin.or(pins.gaps.first().copied()).unwrap_or(pins.rows + 1);
        // One opening for paste in each 3 mm, so that gas gets out of a large one.
        let parts = |v: f64| (v / 3.2).ceil().clamp(1.0, 20.0) as u32;
        let paste = (size.0.min(size.1) > 2.5).then(|| (parts(size.0), parts(size.1)));
        pads.push(Pad {
            number: own.to_string(),
            area: Area { at: (outer - long / 2.0, 0.0), size },
            shape: if paste.is_some() { Shape::Rect } else { Shape::Rounded },
            drill: None,
            paste,
        });
        let count = pads.len() - 1;
        let family = name.strip_suffix(&format!("-{count}")).unwrap_or(name);
        let mut full = format!("{family}-{count}_{}mm_P{}mm", two(*body), short(*pitch));
        // As in KiCad's library: with a lead cut short nobody asks.
        if pins.gaps.is_empty() {
            full.push_str(&format!("_TabPin{own}"));
        }
        Ok(Plan {
            what: format!(
                "{name}, {count} leads and a tab, {} mm, pitch {} mm",
                two(*body),
                short(*pitch)
            ),
            name: full,
            body: Area::centred(body[0].nominal, body[1].nominal),
            pads,
            room: solder.courtyard,
            has_first: true,
        })
    }

    fn upright(&self) -> Result<Plan, Wrong> {
        let Package::Upright { name, body, lead, pitch, rows, behind } = self else {
            unreachable!("only called for these")
        };
        // With little room between the leads, as in TO-92, the hole is only as large as it has to
        // be, and the pads are longer than wide.
        let is_close = *rows > 1 && *pitch < 2.0;
        let drill = match is_close {
            true => ((lead + 0.1) * 20.0 - 1e-6).ceil() / 20.0,
            false => ((lead + 0.2) * 10.0 - 1e-6).ceil() / 10.0,
        };
        // Where there is room, more copper holds a heavy part and leads its current.
        let is_wide = *rows > 1 && *pitch > 4.0;
        let long = drill
            + match () {
                _ if is_close => 0.75,
                _ if is_wide => 2.9,
                _ => 1.0,
            };
        let wide =
            if *rows > 1 { long.min(pitch - if is_close { 0.2 } else { 0.6 }) } else { long };
        let wide = if is_wide { drill + 1.0 } else { wide };
        if wide < drill + 0.25 {
            return wrong(
                "The leads are too thick for this pitch: no copper is left around the holes.",
            );
        }
        let pad = |i: u32| Pad {
            number: (i + 1).to_string(),
            area: Area { at: (i as f64 * pitch, 0.0), size: (wide, long) },
            shape: if i == 0 { Shape::Rect } else { Shape::Round },
            drill: Some(drill),
            paste: None,
        };
        let middle = ((rows - 1) as f64 * pitch / 2.0, body[1].nominal / 2.0 - behind);
        let family = name.strip_suffix(&format!("-{rows}")).unwrap_or(name);
        Ok(Plan {
            name: format!("{family}-{rows}_{}mm_P{}mm_Vertical", two(*body), short(*pitch)),
            what: format!("{name}, {rows} leads, upright, pitch {} mm", short(*pitch)),
            body: Area { at: middle, size: (body[0].nominal, body[1].nominal) },
            pads: (0..*rows).map(pad).collect(),
            room: 0.25,
            has_first: true,
        })
    }

    fn through(&self) -> Result<Plan, Wrong> {
        let Package::Through { name, body, lead, pitch, rows, between, in_pairs } = self else {
            unreachable!("only called for these")
        };
        // 0.2 mm more than the lead, so that it goes in easily, in steps of 0.1 mm as drills are.
        let drill = ((lead + 0.2) * 10.0 - 1e-6).ceil() / 10.0;
        // The ring is 0.4 mm, or less where pads would come closer than 0.25 mm.
        let nearest = between.map_or(*pitch, |b| b.min(*pitch));
        let size = (drill + 0.8).min(nearest - 0.25);
        if size < drill + 0.3 {
            return wrong(
                "The leads are too thick for this pitch: no copper is left around the holes.",
            );
        }
        let count = rows * if between.is_some() { 2 } else { 1 };
        let across = between.unwrap_or(0.0);
        let pad = |i: u32| {
            let (row, is_right) = match between {
                None => (i, false),
                Some(_) if *in_pairs => (i / 2, i % 2 == 1),
                Some(_) if i < *rows => (i, false),
                Some(_) => (count - 1 - i, true),
            };
            // The first pin is the origin, as in KiCad's library.
            let at = (if is_right { across } else { 0.0 }, row as f64 * pitch);
            let shape = if i == 0 { Shape::Rect } else { Shape::Round };
            let area = Area { at, size: (size, size) };
            Pad { number: (i + 1).to_string(), area, shape, drill: Some(drill), paste: None }
        };
        let middle = (across / 2.0, (rows - 1) as f64 * pitch / 2.0);
        let row = between.map_or(String::new(), |b| format!("_W{}mm", short(b)));
        Ok(Plan {
            name: format!("{name}-{count}_{}mm_P{}mm{row}", two(*body), short(*pitch)),
            what: format!("{name}, {count} pins through the board, pitch {} mm", short(*pitch)),
            body: Area { at: middle, size: (body[0].nominal, body[1].nominal) },
            pads: (0..count).map(pad).collect(),
            room: 0.5,
            has_first: true,
        })
    }
}

impl Plan {
    /// Finds dimensions that cannot belong to one part, which are mostly slips. The pads from `one`
    /// on are one piece of copper.
    fn check(&self, one: usize) -> Result<(), Wrong> {
        for p in &self.pads {
            if p.area.size.0 <= 0.0 || p.area.size.1 <= 0.0 {
                return wrong(
                    "The leads leave no room for a pad. Please check their length and width.",
                );
            }
        }
        // From left to right, only near ones have to be compared.
        let mut order: Vec<(usize, &Pad)> = self.pads.iter().enumerate().collect();
        let left = |p: &Pad| p.area.at.0 - p.area.size.0 / 2.0;
        order.sort_by(|a, b| left(a.1).total_cmp(&left(b.1)));
        for (i, (at, a)) in order.iter().enumerate() {
            let right = a.area.at.0 + a.area.size.0 / 2.0;
            let next = order[i + 1..].iter().take_while(|b| left(b.1) < right - 1e-6);
            for (_, b) in next.filter(|b| b.0.min(*at) < one) {
                // Its room was made by cutting the corners of the others.
                if a.shape == Shape::Turned || b.shape == Shape::Turned {
                    continue;
                }
                let apart =
                    (a.area.at.1 - b.area.at.1).abs() - (a.area.size.1 + b.area.size.1) / 2.0;
                if apart < -1e-6 {
                    return wrong(format!(
                        "Pads {} and {} would touch. Please check the pitch, the lead width and the number of pins.",
                        a.number, b.number
                    ));
                }
            }
        }
        Ok(())
    }
}
