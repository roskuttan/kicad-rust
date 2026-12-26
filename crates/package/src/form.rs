//! The questions that have to be answered to make a footprint, and the package that follows from
//! the answers. A window shows them as fields, a command takes them as `key=value`.

use crate::{Density, Made, Package, Pin, Pins, Size, Wrong};
use std::collections::HashSet;
use std::fmt;

/// The kinds of packages, by what one sees.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Form {
    #[default]
    TwoSides,
    FourSides,
    NoLeadTwo,
    NoLeadFour,
    Balls,
    Chip,
    Through,
    Header,
    Tab,
    Upright,
    Joined,
}

/// One dimension that a footprint needs.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Field {
    /// The word for it in commands.
    pub key: &'static str,
    pub label: &'static str,
    /// A usual answer. All examples of a shape together are a real part.
    pub example: &'static str,
    /// Whether it cannot be left empty.
    pub is_needed: bool,
}

/// An answer that is missing or wrong.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Mistake {
    /// The key of the field. `None` if several do not go together.
    pub field: Option<&'static str>,
    /// A whole sentence.
    pub why: String,
}

impl fmt::Display for Mistake {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.field {
            Some(key) => write!(f, "{key}: {}", self.why),
            None => f.write_str(&self.why),
        }
    }
}

impl std::error::Error for Mistake {}

const fn needed(key: &'static str, label: &'static str, example: &'static str) -> Field {
    Field { key, label, example, is_needed: true }
}

const fn free(key: &'static str, label: &'static str, example: &'static str) -> Field {
    Field { key, label, example, is_needed: false }
}

const HEIGHT: Field = free("height", "Height of the part", "1.75");
const GAP: Field = free("gap", "Gap between board and body", "0.1..0.25");
const THICK: Field = free("thick", "Thickness of the leads", "0.17..0.25");
const WITHOUT: Field = free("without", "Places without a pin, counted like pins", "");
const SKIP: Field = free("skip", "Pin numbers skip these places too", "");

impl Form {
    pub const ALL: [Form; 11] = [
        Form::TwoSides,
        Form::FourSides,
        Form::NoLeadTwo,
        Form::NoLeadFour,
        Form::Balls,
        Form::Chip,
        Form::Through,
        Form::Header,
        Form::Tab,
        Form::Upright,
        Form::Joined,
    ];

    /// The word for it in commands. Also what names of such footprints start with, if nothing
    /// else is given.
    pub fn name(self) -> &'static str {
        match self {
            Form::TwoSides => "SOIC",
            Form::FourSides => "QFP",
            Form::NoLeadTwo => "DFN",
            Form::NoLeadFour => "QFN",
            Form::Balls => "BGA",
            Form::Chip => "Chip",
            Form::Through => "DIP",
            Form::Header => "Header",
            Form::Tab => "TO-252",
            Form::Upright => "TO-220",
            Form::Joined => "PDFN",
        }
    }

    /// What it looks like.
    pub fn about(self) -> &'static str {
        match self {
            Form::TwoSides => "Leads at two sides: SOIC, TSSOP, SOT-23",
            Form::FourSides => "Leads at four sides: QFP, LQFP, TQFP",
            Form::NoLeadTwo => "Contacts under two edges: DFN, SON",
            Form::NoLeadFour => "Contacts under four edges: QFN",
            Form::Balls => "Balls in a grid: BGA, LGA, CSP",
            Form::Chip => "Two contacts at the ends: resistors, capacitors",
            Form::Through => "Leads through the board in two rows: DIP",
            Form::Header => "Pins through the board in one or two rows: headers",
            Form::Tab => "Leads and a wide metal tab: TO-252, TO-263, SOT-223",
            Form::Upright => "Upright on a row of leads: TO-220, TO-247, TO-92",
            Form::Joined => "Metal joined to one row: PowerPAK, TDSON, power MOSFETs of 5 × 6 mm",
        }
    }

    /// Finds a shape by its name, or by that of a package that looks like it.
    pub fn named(name: &str) -> Option<Form> {
        let name = name.to_uppercase();
        // With the number of pins or without.
        let small =
            ["SOT23", "SOT143", "SOT323", "SOT353", "SOT363", "TSOT", "SC70", "SC74", "SC88"];
        let plain = name.replace('-', "");
        let ends = |all: &[&str]| all.iter().any(|e| name.ends_with(e));
        let starts = |all: &[&str]| all.iter().any(|s| plain.starts_with(s));
        let with_tab =
            ["TO252", "TO263", "TO268", "SOT223", "SOT89", "DPAK", "D2PAK", "DDPAK", "LFPAK"];
        let upright = ["TO220", "TO247", "TO264", "TO3P", "TO92", "TO126", "TO262", "IPAK"];
        let joined = ["POWERPAK", "SUPERSO8", "TDSON", "TSDSON", "PDFN", "WPAK", "PQFN5X6"];
        Some(match () {
            _ if starts(&joined) => Form::Joined,
            _ if starts(&with_tab) => Form::Tab,
            _ if starts(&upright) => Form::Upright,
            _ if ends(&["QFP"]) => Form::FourSides,
            _ if ends(&["QFN", "MLF", "LCC"]) => Form::NoLeadFour,
            _ if ends(&["DFN", "SON"]) => Form::NoLeadTwo,
            _ if ends(&["BGA", "LGA", "CSP"]) => Form::Balls,
            _ if ends(&["SOIC", "SOP", "SO", "SOT", "SOJ"]) => Form::TwoSides,
            _ if small.iter().any(|s| plain.starts_with(s)) => Form::TwoSides,
            _ if ends(&["CHIP"]) => Form::Chip,
            _ if ends(&["DIP"]) => Form::Through,
            _ if ends(&["HEADER", "SIP"]) => Form::Header,
            _ => return None,
        })
    }

    pub fn fields(self) -> &'static [Field] {
        match self {
            Form::TwoSides => {
                const {
                    &[
                        needed("pins", "Pins", "8"),
                        needed("body", "Body, across × along the pins", "3.9 x 4.9"),
                        needed("span", "Across, from lead tip to lead tip", "5.8..6.2"),
                        needed("lead", "Lead length on the board", "0.4..1.27"),
                        needed("width", "Lead width", "0.31..0.51"),
                        needed("pitch", "Pitch", "1.27"),
                        free("pad", "Metal area below, across × along", ""),
                        free("first", "First lead, if it is wider: width × moved inwards", ""),
                        WITHOUT,
                        SKIP,
                        HEIGHT,
                        GAP,
                        THICK,
                    ]
                }
            }
            Form::FourSides => {
                const {
                    &[
                        needed("pins", "Pins, or left × top", "48"),
                        needed("body", "Body, across × down", "7 x 7"),
                        needed("span", "From lead tip to lead tip, across × down", "8.8..9.2"),
                        needed("lead", "Lead length on the board", "0.45..0.75"),
                        needed("width", "Lead width", "0.17..0.27"),
                        needed("pitch", "Pitch", "0.5"),
                        free("pad", "Metal area below, across × down", ""),
                        WITHOUT,
                        SKIP,
                        free("height", "Height of the part", "1.6"),
                        free("gap", "Gap between board and body", "0.05..0.15"),
                        free("thick", "Thickness of the leads", "0.09..0.2"),
                    ]
                }
            }
            Form::NoLeadTwo => {
                const {
                    &[
                        needed("pins", "Pins", "8"),
                        needed("body", "Body, across × along the pins", "3 x 3"),
                        needed("lead", "Contact length", "0.3..0.5"),
                        needed("width", "Contact width", "0.18..0.3"),
                        needed("pitch", "Pitch", "0.5"),
                        free("pad", "Metal area below, across × along", "1.5 x 2.4"),
                        free("turned", "The metal area is turned by 45°", ""),
                        WITHOUT,
                        SKIP,
                        free("height", "Height of the part", "0.8"),
                    ]
                }
            }
            Form::NoLeadFour => {
                const {
                    &[
                        needed("pins", "Pins, or left × top", "32"),
                        needed("body", "Body, across × down", "5 x 5"),
                        needed("lead", "Contact length", "0.3..0.5"),
                        needed("width", "Contact width", "0.18..0.3"),
                        needed("pitch", "Pitch", "0.5"),
                        free("pad", "Metal area below, across × down", "3.1 x 3.1"),
                        WITHOUT,
                        SKIP,
                        free("height", "Height of the part", "0.9"),
                    ]
                }
            }
            Form::Balls => {
                const {
                    &[
                        needed("pins", "Balls, across × down", "8 x 8"),
                        needed("body", "Body, across × down", "5 x 5"),
                        needed("ball", "Ball diameter", "0.25..0.35"),
                        needed("pitch", "Pitch, or across × down", "0.5"),
                        free("without", "Places without a ball", ""),
                        free("height", "Height of the part", "0.8"),
                    ]
                }
            }
            Form::Chip => {
                const {
                    &[
                        needed("length", "Length", "1.5..1.7"),
                        needed("across", "Width", "0.7..0.9"),
                        needed("contact", "Contact length", "0.2..0.5"),
                        free("polar", "It matters which way round it is", ""),
                        free("height", "Height of the part", "0.45"),
                    ]
                }
            }
            Form::Through => {
                const {
                    &[
                        needed("pins", "Pins", "8"),
                        needed("body", "Body, across × along the pins", "6.35 x 9.8"),
                        needed("lead", "Thickest lead, corner to corner", "0.6"),
                        needed("pitch", "Pitch", "2.54"),
                        needed("between", "From row to row", "7.62"),
                        free("height", "Height of the part", "4"),
                    ]
                }
            }
            Form::Tab => {
                const {
                    &[
                        needed("pins", "Leads, with one that is cut short", "3"),
                        free("without", "Leads that are cut short", "2"),
                        free("joined", "Pin that the tab is joined to", ""),
                        needed("body", "Body, away from × along the leads", "6.1 x 6.6"),
                        needed("span", "From the lead tips to the end of the tab", "9.4..10.4"),
                        needed("out", "How far the tab stands out", "0.9..1.27"),
                        needed("tab", "Tab on the board, away from × along the leads", "5.4 x 5"),
                        needed("lead", "Lead length on the board", "1.4..1.78"),
                        needed("width", "Lead width", "0.64..0.89"),
                        needed("pitch", "Pitch", "2.286"),
                        free("height", "Height of the part", "2.3"),
                        GAP,
                        free("thick", "Thickness of the leads", "0.46..0.61"),
                    ]
                }
            }
            Form::Upright => {
                const {
                    &[
                        needed("pins", "Leads", "3"),
                        needed("body", "Body, along the leads × thickness", "10.2 x 4.5"),
                        needed("behind", "From the middle of the leads to the back", "2.6"),
                        needed("lead", "Thickest lead, corner to corner", "0.95"),
                        needed("pitch", "Pitch", "2.54"),
                        free("height", "Height above the board", "19"),
                        free("thick", "Thickness of the leads", "0.5"),
                    ]
                }
            }
            Form::Joined => {
                const {
                    &[
                        needed("pins", "Pins", "8"),
                        needed("body", "Body, across × along the pins", "6 x 5"),
                        needed("lead", "Contact length", "0.5..0.7"),
                        needed("width", "Contact width", "0.35..0.5"),
                        needed("pitch", "Pitch", "1.27"),
                        needed("pad", "Metal without its contacts, across × along", "3.6 x 3.9"),
                        free("joined", "Number of the whole metal, if not 5, 6, 7, 8", ""),
                        free("height", "Height of the part", "1"),
                    ]
                }
            }
            Form::Header => {
                const {
                    &[
                        needed("pins", "Pins, or rows × pins in a row", "2 x 5"),
                        needed("lead", "Thickest pin, corner to corner", "0.9"),
                        needed("pitch", "Pitch", "2.54"),
                        free("body", "Body, across × along the pins", "5.08 x 12.7"),
                        free("height", "Height of the part", "8.5"),
                    ]
                }
            }
        }
    }

    /// The package that these answers describe. `family` is what the name starts with, such as
    /// `TSSOP`. An empty one means the usual name of the shape.
    pub fn package<'a>(
        self,
        family: &str,
        answer: impl Fn(&str) -> &'a str,
    ) -> Result<Package, Mistake> {
        let a = Answers { form: self, get: &answer };
        let family = family.trim();
        let name = if family.is_empty() { self.name() } else { family }.to_owned();
        let half = |key| {
            let n = a.count(key)?;
            if n % 2 == 1 {
                return a.wrong(key, "Two sides with the same number of pins need an even one");
            }
            Ok(n / 2)
        };
        // Places without a pin, and whether they have a number all the same.
        let empty = || -> Result<Vec<u32>, Mistake> {
            let all = a.places("without").map(|p| match p.parse() {
                Ok(n) => Ok(n),
                Err(_) => a.wrong("without", format!("'{p}' is not a number. Write such as 5, 7")),
            });
            all.collect()
        };
        let gaps = || -> Result<(Vec<u32>, bool), Mistake> { Ok((empty()?, a.yes("skip")?)) };
        // `48` or `8 x 16`
        let four = || {
            let ((n, other), (gaps, keeps_numbers)) = (a.counts("pins")?, gaps()?);
            let places = n + gaps.len() as u32;
            let (rows, columns) = match other {
                Some(columns) => (n, columns),
                None if places % 4 == 0 => (places / 4, places / 4),
                None => {
                    let why = "Four equal sides need a number that 4 divides. \
                               Otherwise write left x top, such as 10 x 6";
                    return a.wrong("pins", why);
                }
            };
            Ok(Pins { rows, columns, gaps, keeps_numbers })
        };
        let two = || {
            let (n, (mut gaps, keeps_numbers)) = (a.count("pins")?, gaps()?);
            if gaps.is_empty() {
                // As all packages with so few pins are: SOT-23, SC-70, SOT-353.
                match n {
                    3 => gaps = vec![2, 4, 6],
                    5 => gaps = vec![5],
                    _ => {}
                }
            }
            let places = n + gaps.len() as u32;
            if places % 2 == 1 {
                let why = "One side has fewer pins, so say which places are without a pin";
                return a.wrong("pins", why);
            }
            Ok(Pins { rows: places / 2, columns: 0, gaps, keeps_numbers })
        };
        let lead = |pins| {
            Ok(Package::GullWing {
                name: name.clone(),
                body: a.pair("body")?,
                span: a.pair("span")?,
                lead_length: a.size("lead")?,
                lead_width: a.size("width")?,
                pitch: a.number("pitch")?,
                pins,
                middle: a.maybe("pad", |k| a.pair(k))?,
                is_flat: false,
                first: match self {
                    Form::TwoSides => a.maybe("first", |k| a.pair(k))?,
                    _ => None,
                }
                .map(|[wide, shift]| (wide, shift.nominal)),
            })
        };
        let no_lead = |pins| {
            Ok(Package::NoLead {
                name: name.clone(),
                body: a.pair("body")?,
                lead_length: a.pair("lead")?,
                lead_width: a.size("width")?,
                inset: Size::exact(0.0),
                pitch: a.number("pitch")?,
                pins,
                middle: a.maybe("pad", |k| a.pair(k))?,
                is_turned: self == Form::NoLeadTwo && a.yes("turned")?,
            })
        };
        match self {
            Form::Tab => {
                let gaps = empty()?;
                let joined = a.maybe("joined", |k| a.count(k))?;
                Ok(Package::Tab {
                    name,
                    body: a.pair("body")?,
                    span: a.size("span")?,
                    out: a.size("out")?,
                    lead_length: a.size("lead")?,
                    lead_width: a.size("width")?,
                    pitch: a.number("pitch")?,
                    pins: Pins { rows: a.count("pins")?, columns: 0, gaps, keeps_numbers: true },
                    tab: a.pair("tab")?,
                    tab_pin: joined,
                })
            }
            Form::Upright => Ok(Package::Upright {
                name,
                body: a.pair("body")?,
                lead: a.number("lead")?,
                pitch: a.number("pitch")?,
                rows: a.count("pins")?,
                behind: a.number("behind")?,
            }),
            Form::Joined => Ok(Package::Joined {
                name,
                body: a.pair("body")?,
                lead_length: a.size("lead")?,
                lead_width: a.size("width")?,
                pitch: a.number("pitch")?,
                rows: half("pins")?,
                metal: a.pair("pad")?,
                joined: a.maybe("joined", |k| a.count(k))?,
            }),
            Form::TwoSides => lead(two()?),
            Form::FourSides => lead(four()?),
            Form::NoLeadTwo => no_lead(two()?),
            Form::NoLeadFour => no_lead(four()?),
            Form::Balls => {
                let (columns, rows) = a.counts("pins")?;
                let pitch = a.pair("pitch")?.map(|p| p.nominal);
                Ok(Package::Balls {
                    name,
                    body: a.pair("body")?,
                    ball: a.size("ball")?,
                    pitch,
                    columns,
                    rows: rows.unwrap_or(columns),
                    without: a.places("without").map(str::to_uppercase).collect(),
                })
            }
            Form::Chip => Ok(Package::Chip {
                name,
                length: a.size("length")?,
                width: a.size("across")?,
                contact: a.size("contact")?,
                has_first: a.yes("polar")?,
            }),
            Form::Through => Ok(Package::Through {
                name,
                body: a.pair("body")?,
                lead: a.number("lead")?,
                pitch: a.number("pitch")?,
                rows: half("pins")?,
                between: Some(a.number("between")?),
                in_pairs: false,
            }),
            Form::Header => {
                let (rows, along) = match a.counts("pins")? {
                    (n, None) => (1, n),
                    (rows @ 1..=2, Some(n)) => (rows, n),
                    _ => return a.wrong("pins", "There can be one row or two, such as 2 x 5"),
                };
                let pitch = a.number("pitch")?;
                let usual = [rows, along].map(|n| Size::exact(n as f64 * pitch));
                Ok(Package::Through {
                    name,
                    body: a.maybe("body", |k| a.pair(k))?.unwrap_or(usual),
                    lead: a.number("lead")?,
                    pitch,
                    rows: along,
                    between: (rows == 2).then_some(pitch),
                    in_pairs: rows == 2,
                })
            }
        }
    }

    /// The footprint that follows from the answers.
    pub fn footprint<'a>(
        self,
        family: &str,
        density: Density,
        answer: impl Fn(&str) -> &'a str,
    ) -> Result<Made, Mistake> {
        let all = |w: Wrong| Mistake { field: None, why: w.0 };
        let made = self.package(family, &answer)?.footprint(density).map_err(all)?;
        let a = Answers { form: self, get: &answer };
        match a.maybe("height", |k| a.number(k))? {
            Some(h) => made.with_height(h).map_err(|w| Mistake { field: Some("height"), why: w.0 }),
            None => Ok(made),
        }
    }
}

struct Answers<'f, F> {
    form: Form,
    get: &'f F,
}

impl<'a, F: Fn(&str) -> &'a str> Answers<'_, F> {
    fn wrong<T>(&self, key: &str, why: impl Into<String>) -> Result<T, Mistake> {
        let field = self.form.fields().iter().find(|f| f.key == key).map(|f| f.key);
        Err(Mistake { field, why: why.into() })
    }

    fn text(&self, key: &str) -> &'a str {
        (self.get)(key).trim()
    }

    fn yes(&self, key: &str) -> Result<bool, Mistake> {
        match self.text(key).to_lowercase().as_str() {
            "" | "no" | "0" => Ok(false),
            "yes" | "1" => Ok(true),
            _ => self.wrong(key, "Write yes or no"),
        }
    }

    /// The names in `A1, B2`.
    fn places(&self, key: &str) -> impl Iterator<Item = &'a str> + use<'a, F> {
        self.text(key).split([',', ' ', ';']).filter(|p| !p.is_empty())
    }

    /// The parts of `3.9 x 4.9`.
    fn parts(&self, key: &str) -> Result<(&'a str, Option<&'a str>), Mistake> {
        let text = self.text(key);
        if text.is_empty() {
            let example = self.form.fields().iter().find(|f| f.key == key);
            let example = example.map_or("", |f| f.example);
            return self.wrong(key, format!("This is missing. It looks like {example}"));
        }
        Ok(match text.split_once(['x', 'X', '×', '*']) {
            Some((a, b)) => (a, Some(b)),
            None => (text, None),
        })
    }

    fn read(&self, key: &str, text: &str) -> Result<Size, Mistake> {
        text.parse().or_else(|e: crate::NotASize| self.wrong(key, e.to_string()))
    }

    fn pair(&self, key: &str) -> Result<[Size; 2], Mistake> {
        let (a, b) = self.parts(key)?;
        let a = self.read(key, a)?;
        Ok([a, b.map_or(Ok(a), |b| self.read(key, b))?])
    }

    fn size(&self, key: &str) -> Result<Size, Mistake> {
        self.parts(key)?;
        self.read(key, self.text(key))
    }

    fn number(&self, key: &str) -> Result<f64, Mistake> {
        self.size(key).map(|s| s.nominal)
    }

    fn counts(&self, key: &str) -> Result<(u32, Option<u32>), Mistake> {
        let (a, b) = self.parts(key)?;
        let read = |t: &str| match t.trim().parse::<u32>() {
            Ok(n @ 1..=5000) => Ok(n),
            _ => self.wrong(key, format!("'{}' is not a number of pins", t.trim())),
        };
        Ok((read(a)?, b.map(read).transpose()?))
    }

    fn count(&self, key: &str) -> Result<u32, Mistake> {
        match self.counts(key)? {
            (n, None) => Ok(n),
            _ => self.wrong(key, "Write how many there are in all"),
        }
    }

    fn maybe<T>(
        &self,
        key: &str,
        read: impl Fn(&str) -> Result<T, Mistake>,
    ) -> Result<Option<T>, Mistake> {
        if self.text(key).is_empty() { Ok(None) } else { read(key).map(Some) }
    }
}

/// What does not match between the pins of a part and the pads that were made for it.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Unmatched {
    pub pins: Vec<String>,
    pub pads: Vec<String>,
}

/// Compares numbers. Datasheets call the metal area below a part `EP`, while its pad has the number
/// after the last one: that pin gets the number of the pad.
pub fn match_pads(pins: &mut [Pin], made: &Made) -> Unmatched {
    let mut pads: Vec<String> = Vec::new();
    for (pad, _) in made.pads.iter().filter(|p| !p.0.is_empty()) {
        if !pads.contains(pad) {
            pads.push(pad.clone());
        }
    }
    let lone = |pins: &[Pin]| -> Vec<String> {
        pads.iter().filter(|p| !pins.iter().any(|pin| pin.number == **p)).cloned().collect()
    };
    if let [pad] = &lone(pins)[..] {
        let is_metal = |p: &&mut Pin| {
            ["EP", "PAD", "EPAD", "TAB", "MP"].contains(&p.number.to_uppercase().as_str())
        };
        if let Some(pin) = pins.iter_mut().find(is_metal) {
            pin.number.clone_from(pad);
        }
    }
    let known: HashSet<&String> = pads.iter().collect();
    Unmatched {
        pins: pins
            .iter()
            .filter(|p| !known.contains(&p.number))
            .map(|p| p.number.clone())
            .collect(),
        pads: lone(pins),
    }
}
