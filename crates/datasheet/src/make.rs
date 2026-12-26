//! From a data sheet to parts that can be placed: symbol, footprint and body.

use crate::book;
use crate::ends::{self, Order};
use crate::facts;
use crate::jeita;
use crate::outline::{self, Outline};
use crate::page::{Page, Word};
use crate::part::{self, Part, Sure};
use crate::pinout;
use crate::power;
use crate::sgmicro;
use crate::sold::{self, Sold};
use crate::standard;
use ecad_package::{Density, Form, Inside, Kind, Made, MadeSymbol, Pin, Symbol, match_pads};

/// A part that was made from a data sheet.
#[derive(Clone, PartialEq, Debug)]
pub struct Ready {
    /// Such as `HIP2100`.
    pub name: String,
    /// Such as `SOIC-8`.
    pub package: String,
    pub symbol: MadeSymbol,
    pub pins: Vec<Pin>,
    /// The transistor or diode it is.
    pub inside: Option<Inside>,
    /// `None` if the sizes of its package were not found.
    pub footprint: Option<Made>,
    /// What a person has to look at. Empty if everything was read twice and agrees.
    pub open: Vec<String>,
    /// Pages with the pins and the sizes, counted from 1.
    pub pages: Vec<usize>,
    /// The order numbers of the maker's list, if there is one.
    pub orders: Vec<String>,
    /// The maker still makes it, by that list.
    pub is_sold: bool,
    /// The size of its package is the one in that list.
    pub is_listed: bool,
    /// `L-Type`, where the maker sells one package with two orders of pins.
    pub variant: Option<String>,
}

/// How the note begins that tells two drawings of one package apart. It is nothing to look at, but
/// whoever takes the part has to know it.
pub const ORDERS: &str = "pin orders of this package:";

impl Ready {
    /// Gives the symbol another name.
    fn rename(&mut self, name: &str) {
        let old = std::mem::replace(&mut self.symbol.name, name.to_owned());
        let text = self.symbol.text.replace(&format!("\"{old}\""), &format!("\"{name}\""));
        self.symbol.text = text.replace(&format!("\"{old}_"), &format!("\"{name}_"));
    }
}

/// Whether it looks like the name of a part: `ISL6622A`, `74HC595`, not `10-LEAD` or `2012`.
fn is_name(word: &str) -> bool {
    let digits = word.bytes().filter(u8::is_ascii_digit).count();
    let letters = word.bytes().filter(u8::is_ascii_alphabetic).count();
    let is_plain =
        word.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b"-/".contains(&b));
    (4..=20).contains(&word.len())
        && digits >= 2
        && (letters >= 2
            || letters == 1 && digits >= 3 && word.starts_with(|c: char| c.is_ascii_alphabetic()))
        && is_plain
        && !["-BIT", "-PIN", "-PORT", "-CHANNEL", "MHZ", "KHZ"].iter().any(|s| word.ends_with(s))
        && outline::family(word).is_none()
        && !["VRMS", "VPK"].iter().any(|s| word.ends_with(s))
        && ![
            "AEC", "JESD", "FN", "REV", "MIL-", "RS-", "IEC", "ISO", "MO-", "TB3", "R01", "R10",
            "REJ",
        ]
        .iter()
        .any(|s| word.starts_with(s))
}

pub(crate) fn names_in(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for w in text.split(|c: char| c.is_whitespace() || ",;()[]™®".contains(c)) {
        let w = w.trim_matches(['-', '/', '.', ':']);
        // `TP5551/TP5552/TP5554` are three.
        let all: Vec<&str> = w.split('/').collect();
        let is_many =
            all.len() > 1 && all.iter().all(|a| a.len() > 5 && a.get(..2) == all[0].get(..2));
        let all = if is_many && all.iter().all(|a| is_name(a)) { all } else { vec![w] };
        for w in all {
            if is_name(w) && !out.iter().any(|o| o == w) {
                out.push(w.to_owned());
            }
        }
    }
    out
}

/// `TPT9L484L1-TSR` in a title is an order number of the TPT9L484L1.
fn product_of(orders: &[Order], name: &str) -> String {
    let is_order = |o: &&Order| o.order.starts_with(name) && name.len() > o.product.len();
    orders.iter().find(is_order).map_or_else(|| name.to_owned(), |o| o.product.clone())
}

/// The parts that the data sheet is about: from the top of its first page, or else what stands at
/// the top of most pages.
pub fn names(pages: &[Page]) -> Vec<String> {
    let mut all = named(pages);
    // `TPT773x` in the title is a TPT7730 or a TPT7731 in the table of order numbers.
    let mut orders = ends::orders(pages);
    // `TPV8368XXX` stands for all versions.
    orders.retain(|o| !o.product.ends_with("XXX"));
    for n in &mut all {
        *n = product_of(&orders, n);
    }
    if orders.is_empty() || all.iter().any(|n| orders.iter().any(|o| o.product.starts_with(n))) {
        return all;
    }
    let mut out: Vec<String> = Vec::new();
    for o in orders {
        if !out.contains(&o.product) {
            out.push(o.product);
        }
    }
    out
}

fn named(pages: &[Page]) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    for name in names_of_title(pages) {
        // `HD74AC107/HD74ACT107` are two, `RL78/G13` is one.
        let two: Vec<&str> = name.split('/').collect();
        let is_two =
            two.len() > 1 && two.iter().all(|t| t.len() > 5 && t.get(..3) == two[0].get(..3));
        let more = if is_two { two } else { vec![name.as_str()] };
        for one in more {
            if !all.iter().any(|a| a == one) {
                all.push(one.to_owned());
            }
        }
    }
    if !all.is_empty() {
        return all;
    }
    let mut seen: Vec<(String, usize)> = Vec::new();
    for page in pages {
        let top: Vec<&str> = page
            .words
            .iter()
            .filter(|w| w.turns == 0 && w.base < page.size.1 * 0.12)
            .map(|w| w.text.as_str())
            .collect();
        for name in names_in(&top.join(" ")) {
            match seen.iter_mut().find(|s| s.0 == name) {
                Some(s) => s.1 += 1,
                None => seen.push((name, 1)),
            }
        }
    }
    seen.retain(|s| s.1 * 2 >= pages.len());
    seen.into_iter().map(|s| s.0).collect()
}

fn names_of_title(pages: &[Page]) -> Vec<String> {
    let Some(page) = pages.first() else { return Vec::new() };
    let mut top: Vec<_> = page
        .words
        .iter()
        .filter(|w| w.turns == 0 && w.base < page.size.1 * 0.25 && w.size > 9.0)
        .collect();
    top.sort_by(|a, b| {
        b.size.total_cmp(&a.size).then(a.base.total_cmp(&b.base)).then(a.from.total_cmp(&b.from))
    });
    let Some(first) = top.iter().find(|w| !names_in(&w.text).is_empty()) else { return Vec::new() };
    let text: Vec<&str> =
        top.iter().filter(|w| (w.size - first.size).abs() < 0.5).map(|w| w.text.as_str()).collect();
    names_in(&text.join(" "))
}

/// Whether two names of packages can mean the same.
fn is_family(one: &str, other: &str) -> bool {
    const SAME: [&[&str]; 11] = [
        &["SOT-23", "SOT23", "TSOT-23"],
        &["SOT-143", "SOT143"],
        &["SC-70", "SC70"],
        &["TO-220", "TO-220F"],
        &["SOIC", "SOP", "HSOP"],
        &["QSOP", "SSOP"],
        &["MSOP", "VSSOP", "HVSSOP"],
        &["DFN", "TDFN", "WDFN", "UDFN", "ODFN", "WSON", "USON", "VSON"],
        &["QFN", "TQFN", "WQFN", "VQFN", "UQFN"],
        &["PDIP", "DIP", "CERDIP"],
        &["BGA", "LGA", "CSP"],
    ];
    let is_flat = |f: &str| f.contains("QFP");
    one == other
        || (is_flat(one) && is_flat(other))
        || SAME.iter().any(|s| s.contains(&one) && s.contains(&other))
}

/// The packages that a title such as `28 LD PDIP, SOIC` names.
fn families(package: &str) -> Vec<(&'static str, Form)> {
    let mut out: Vec<(&'static str, Form)> = Vec::new();
    for word in package.split([',', ' ', '/', '(', ')']) {
        if let Some(f) = outline::family(word)
            && !out.contains(&f)
        {
            out.push(f);
        }
    }
    // `SOT22 3-3` stood in two lines.
    if out.is_empty() && package.contains(' ') {
        out.extend(outline::family(&package.replace(' ', "")));
    }
    out
}

/// Columns and rows of a grid of balls, and the places without one.
fn grid(pins: &[Pin]) -> (String, String) {
    let place = |number: &str| -> Option<(u32, u32)> {
        let at = number.find(|c: char| c.is_ascii_digit())?;
        let row = (0..60).find(|r| ecad_package::row_name(*r) == number[..at])?;
        Some((row, number[at..].parse().ok()?))
    };
    let all: Vec<(u32, u32)> = pins.iter().filter_map(|p| place(&p.number)).collect();
    let rows = all.iter().map(|p| p.0 + 1).max().unwrap_or(0);
    let columns = all.iter().map(|p| p.1).max().unwrap_or(0);
    let every = (0..rows).flat_map(|r| (1..=columns).map(move |c| (r, c)));
    let empty: Vec<String> = every
        .filter(|p| !all.contains(p))
        .map(|(r, c)| format!("{}{c}", ecad_package::row_name(r)))
        .collect();
    (format!("{columns} x {rows}"), empty.join(" "))
}

fn doubts(part: &Part) -> Vec<String> {
    let mut out = Vec::new();
    let mut only = |sure: Sure, what: &str| {
        let count = part.pins.iter().filter(|(p, s)| *s == sure && p.number != "EP").count();
        if count > 0 {
            out.push(format!("{count} of {} pins were only found in {what}", part.pins.len()));
        }
    };
    only(Sure::OnlyDrawing, "the drawing of the pins");
    only(Sure::OnlyTable, "the table of pins");
    for (pin, sure) in &part.pins {
        if let Sure::Differ(other) = sure {
            out.push(format!(
                "pin {} is {} in the drawing and {other} in the table",
                pin.number, pin.name
            ));
        }
    }
    let unnamed: Vec<&str> = part
        .pins
        .iter()
        .filter(|(p, _)| p.name.is_empty())
        .map(|(p, _)| p.number.as_str())
        .collect();
    if !unnamed.is_empty() {
        out.push(format!("no name for {}", unnamed.join(", ")));
    }
    // `Q` and `~{Q}` look the same when the line above one of them was missed.
    let drawn = part.pins.iter().filter(|(_, s)| matches!(s, Sure::OnlyDrawing | Sure::Named));
    let signals: Vec<&Pin> = drawn
        .map(|(p, _)| p)
        .filter(|p| !p.name.is_empty() && !matches!(p.kind, Kind::PowerIn | Kind::NoConnect))
        .filter(|p| !p.name.to_uppercase().contains("REF"))
        .collect();
    let twice = signals.iter().enumerate().find_map(|(i, a)| {
        let same = |b: &&&Pin| a.name == b.name;
        // Some drawings give all inputs one name.
        let is_pair = signals.iter().filter(same).count() == 2;
        signals[i + 1..].iter().find(same).filter(|_| is_pair).map(|b| (a, b))
    });
    // Text that was cut off, a number, a remark, letters without a known shape.
    let is_odd = |p: &&Pin| {
        let n = p.name.trim();
        !n.is_empty()
            && (n.contains(['\u{fffd}', '[', ']'])
                || n.ends_with(" to")
                || n.contains(" to ")
                || n.starts_with('(') && n.ends_with(')')
                || !n.contains(char::is_alphanumeric)
                || n.contains(' ') && !n.contains(char::is_alphabetic))
    };
    if let Some(p) = part.pins.iter().map(|(p, _)| p).find(is_odd) {
        out.push(format!("{} is an odd name for pin {}", p.name, p.number));
    }
    // Of a transistor the metal is a pin of its own.
    if let Some((a, b)) = twice.filter(|_| part.inside.is_none()) {
        out.push(format!("pins {} and {} have the same name {}", a.number, b.number, a.name));
    }
    out
}

/// Whether the sheet has one drawing of the pins, which is then for all of its products.
fn has_one_pinout(pages: &[Page]) -> bool {
    let is_heading = |w: &&crate::Word| {
        let t = w.text.to_lowercase();
        let first = t.starts_with("pin") || t.starts_with("connection");
        let words = [
            "arrangement",
            "configuration",
            "assignment",
            "diagram",
            "connection",
            "pinout",
            "out",
        ];
        first && t.len() < 60 && words.iter().any(|w| t.contains(w)) && !t.contains("....")
    };
    let is_one = |p: &&Page| crate::pinout::phrases(p, &[]).iter().any(|w| is_heading(&w));
    pages.iter().filter(is_one).count() == 1
}

fn ready(
    name: &str,
    symbol: &str,
    part: &Part,
    sizes: Option<&Outline>,
    density: Density,
    figures: &str,
) -> Option<Ready> {
    let mut pins: Vec<Pin> = part.pins.iter().map(|(p, _)| p.clone()).collect();
    let mut open = doubts(part);
    let count = pins.iter().filter(|p| p.number != "EP").count();
    let mut package = match families(&part.package)[..] {
        [(family, _), ..] => format!("{family}-{count}"),
        [] => String::new(),
    };
    let mut footprint = None;
    let mut pages = part.pages.clone();
    if let Some(o) = sizes {
        package = match o.pins {
            2 => o.family.clone(),
            n => format!("{}-{n}", o.family),
        };
        pages.extend((o.page > 0).then_some(o.page));
        open.extend(o.doubts.iter().map(|d| format!("{package}: {d}")));
        // Parts with leads seldom have a metal area below, but their names say it.
        let all = format!("{} {} {}", part.package, o.family, o.title).to_uppercase();
        let is_said =
            ["HTSSOP", "HVSSOP", "HTQFP", "EPSOIC", "EPTSSOP", "EP-", "-EP", "EPAD", "HSOP"]
                .iter()
                .any(|w| all.contains(w))
                || all.contains("EXPOSED")
                || all.contains("HEAT");
        if is_said
            && matches!(o.form, Form::TwoSides | Form::FourSides)
            && !o.sizes.contains_key("pad")
        {
            open.push(format!("{package}: no size of a metal area below"));
        }
        let answers: Vec<(&str, String)> =
            o.form.fields().iter().map(|f| (f.key, o.answer(f.key))).collect();
        // Which places of a grid have a ball follows from the pins.
        let (grid, without) = grid(&pins);
        let get = |key: &str| match (o.form, key) {
            (Form::Balls, "pins") => grid.as_str(),
            (Form::Balls, "without") => without.as_str(),
            _ => answers.iter().find(|a| a.0 == key).map_or("", |a| a.1.as_str()),
        };
        match ecad_casing::footprint(o.form, &o.family, density, get) {
            Ok(made) => {
                // There the metal is one with the second row, and has its number.
                let is_joined = o.form == Form::Joined;
                if o.sizes.contains_key("pad")
                    && !is_joined
                    && !pins.iter().any(|p| p.number == "EP")
                {
                    let same = part.metal.as_ref().and_then(|m| pins.iter().find(|p| p.name == *m));
                    let kind = same.map_or(Kind::Passive, |p| p.kind);
                    let name = part.metal.as_deref().unwrap_or("EP");
                    pins.push(Pin::with_kind("EP", name, Some(kind)));
                    if part.metal.is_none() {
                        open.push("what the metal area below connects to was not found".to_owned());
                    }
                }
                if !o.sizes.contains_key("pad") || is_joined {
                    pins.retain(|p| p.number != "EP");
                }
                if has_tab(o) {
                    // The metal is the same as one of the leads, and is often not counted.
                    let is_pad = |p: &Pin| made.pads.iter().any(|q| q.0 == p.number);
                    let own: Vec<String> =
                        pins.iter().filter(|p| is_pad(p)).map(|p| p.name.clone()).collect();
                    pins.retain(|p| is_pad(p) || !own.contains(&p.name));
                }
                let lone = match_pads(&mut pins, &made);
                if !lone.pads.is_empty() || !lone.pins.is_empty() {
                    let (a, b) = (lone.pads.join(", "), lone.pins.join(", "));
                    open.push(format!("pads without a pin: {a}; pins without a pad: {b}"));
                }
                footprint = Some(made);
            }
            Err(e) => open.push(format!("{package}: {}", e.why)),
        }
    } else {
        open.push("the sizes of its package were not found".to_owned());
    }
    // A symbol names one footprint, so each package has its own.
    let symbol = Symbol {
        name: symbol.to_owned(),
        pins,
        footprint: footprint.as_ref().map(|f| f.name.clone()).unwrap_or_default(),
        figures: figures.to_owned(),
        inside: part.inside,
        description: part.inside.map_or("", Inside::about).to_owned(),
        ..Symbol::default()
    };
    let pins = symbol.pins.clone();
    let inside = symbol.inside;
    let symbol = symbol.make().ok()?;
    Some(Ready {
        name: name.to_owned(),
        package,
        symbol,
        pins,
        inside,
        footprint,
        open,
        pages,
        orders: Vec::new(),
        is_sold: false,
        is_listed: false,
        variant: None,
    })
}

fn has_tab(o: &Outline) -> bool {
    matches!(o.form, Form::Tab | Form::Upright)
}

/// The last pin of a transistor can be its metal, which is joined to one of the others.
fn is_metal_last(part: &Part) -> bool {
    let names: Vec<&str> = part.pins.iter().map(|(p, _)| p.name.as_str()).collect();
    names.split_last().is_some_and(|(last, rest)| rest.contains(last))
}

/// The packages that the text beside the pins of a transistor names, or else the whole sheet.
fn named_nearby(pages: &[Page], part: &Part, rest: &[Page]) -> String {
    let near = part.pages.iter().filter_map(|p| pages.get(p - 1));
    let kinds = |p: &Page| -> Vec<&str> {
        let mut all: Vec<&str> =
            p.words.iter().flat_map(|w| families(&w.text)).map(|f| f.0).collect();
        all.sort_unstable();
        all.dedup();
        all
    };
    near.chain(rest).map(kinds).find(|k| !k.is_empty()).unwrap_or_default().join(" ")
}

/// Whether the pins can be those of this package.
fn fits(part: &Part, o: &Outline) -> bool {
    let count = part.pins.iter().filter(|(p, _)| p.number != "EP").count();
    let pins = o.pins as usize;
    let families = families(&part.package);
    // `G2` is a ball or a contact in a field of them.
    let is_field = |n: &str| {
        n != "EP"
            && n.starts_with(|c: char| c.is_ascii_uppercase())
            && n.ends_with(|c: char| c.is_ascii_digit())
    };
    let fields = part.pins.iter().filter(|(p, _)| is_field(&p.number)).count();
    (fields * 2 <= count || o.form == Form::Balls)
        && (pins == count || pins + usize::from(is_metal_last(part) && has_tab(o)) == count)
        && (families.is_empty() || families.iter().any(|f| is_family(f.0, &o.family)))
        && part.sides.is_none_or(|s| {
            let four = matches!(o.form, Form::FourSides | Form::NoLeadFour);
            let rows = o.answer("pins");
            let first = rows.split_once(" x ").and_then(|r| r.0.parse().ok());
            four == (s[1] > 0) && first.is_none_or(|n: usize| n == s[0])
        })
}

/// What stands beside a drawing of the pins about the package: the pitch in the maker's own code
/// `PRQP0100JD-B`, and the body and the pitch in `100-pin plastic LQFP (14 × 20 mm, 0.65 mm pitch)`.
#[derive(Default)]
struct Beside {
    pitch: Option<f64>,
    body: Option<[f64; 2]>,
}

impl Beside {
    fn read(page: &Page, count: usize) -> Beside {
        let words = page.words.iter().filter(|w| w.turns == 0);
        let own = words.map(|w| w.text.trim_matches(['(', ')', ',', ':']));
        let is_whole = |c: &&str| jeita::own_code(c).is_some_and(|k| k.pins as usize == count);
        let mut own: Vec<f64> = own.filter(is_whole).filter_map(jeita::own_pitch).collect();
        own.dedup();
        let bodies = outline::lines(page).into_iter().filter_map(|(_, text)| {
            let (before, rest) = text.split_once('(')?;
            let (size, pitch) = rest.split_once(" mm, ")?;
            let (a, b) = size.split_once('×')?;
            let pitch = pitch.split_once(" mm pitch")?.0.trim().parse().ok()?;
            let is_mine = before.contains(&format!("{count}-pin"));
            is_mine.then_some(([a.trim().parse().ok()?, b.trim().parse().ok()?], pitch))
        });
        let mut bodies: Vec<([f64; 2], f64)> = bodies.collect();
        bodies.dedup();
        match (&own[..], &bodies[..]) {
            ([], [(body, pitch)]) => Beside { pitch: Some(*pitch), body: Some(*body) },
            ([pitch], _) => Beside { pitch: Some(*pitch), body: None },
            _ => Beside::default(),
        }
    }

    fn fits(&self, o: &Outline) -> bool {
        let is_near = |a: f64, b: f64| (a - b).abs() < 0.03;
        let is_body = |b: [f64; 2]| {
            let [x, y] = o.sizes["body"][..] else { return true };
            let (x, y) = (x.nominal, y.nominal);
            (is_near(x, b[0]) && is_near(y, b[1])) || (is_near(x, b[1]) && is_near(y, b[0]))
        };
        self.pitch.is_none_or(|p| is_near(p, o.sizes["pitch"][0].nominal))
            && self.body.is_none_or(is_body)
    }
}

/// What stands below a drawing of the pins: `Pin Assignment (100-pin LFQFP) with USB pin`.
fn caption(page: &Page) -> String {
    let starts = page.words.iter().filter(|w| w.turns == 0 && w.text == "Figure");
    let lines = starts.map(|f| {
        let is_beside =
            |w: &&Word| w.turns == 0 && (w.base - f.base).abs() < 1.0 && w.from >= f.from;
        let mut line: Vec<&Word> = page.words.iter().filter(is_beside).collect();
        line.sort_by(|a, b| a.from.total_cmp(&b.from));
        line.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ")
    });
    let mut all = lines.filter(|t| {
        let t = t.to_lowercase();
        t.starts_with("figure") && ["assignment", "configuration"].iter().any(|w| t.contains(w))
    });
    // `Figures 1.3 and 1.4 show the pin assignments` is none.
    let one = all.find(|t| !t.starts_with("Figures") && !t.contains(" show"));
    let one = one.unwrap_or_default().replace('_', " ");
    one.split_whitespace().skip(2).collect::<Vec<_>>().join(" ")
}

/// What only this one of the captions says, up to its end: `with USB pin`.
fn own_words(own: &str, all: &[&str]) -> Option<String> {
    let own: Vec<&str> = own.split_whitespace().collect();
    let same =
        |t: &&str| own.iter().zip(t.split_whitespace()).take_while(|(a, b)| **a == *b).count();
    let start = all.iter().map(same).min()?;
    let rest = own.get(start..)?.join(" ").replace(['(', ')'], "").replace(" top view", "");
    let is_more = all.iter().filter(|t| t.replace(['(', ')'], "").contains(&rest)).count() == 1;
    (is_more && !rest.is_empty()).then_some(rest)
}

/// All parts in a data sheet, in each of their packages.
pub fn parts(pages: &[Page], density: Density) -> Vec<Ready> {
    parts_sold(pages, density, &[])
}

/// The same, checked against what the maker's list says about the products in this sheet.
pub fn parts_sold(pages: &[Page], density: Density, list: &[Sold]) -> Vec<Ready> {
    let names = names(pages);
    let mut sizes = outline::read(pages);
    for o in &mut sizes {
        book::check(o);
    }
    // A drawing can be a picture, but its code is known from other sheets.
    let mut codes: Vec<&str> =
        pages.iter().flat_map(|p| &p.words).map(|w| w.text.trim_matches(['(', ')', ','])).collect();
    codes.sort_unstable();
    codes.dedup();
    let is_new = |c: &&str| !sizes.iter().any(|o| o.code == *c && !o.lacks_metal());
    let mut more: Vec<Outline> = codes
        .into_iter()
        .filter(is_new)
        .filter_map(|c| book::find(c).or_else(|| power::find(c, pages)))
        .collect();
    // Old codes name the same packages once more.
    more.sort_by(|a, b| a.code.cmp(&b.code));
    more.dedup_by(|a, b| a.code == b.code);
    // The name and the code of one drawing.
    let mut own: Vec<Outline> = Vec::new();
    for m in more {
        if !own.iter().any(|o| o.family == m.family && o.sizes == m.sizes) {
            own.push(m);
        }
    }
    let mut more = own;
    more.retain(|m| !sizes.iter().any(|o| o.code == m.code && !o.lacks_metal()));
    sizes.retain(|o| !more.iter().any(|m| m.code == o.code));
    sizes.extend(more);
    let mut out: Vec<Ready> = Vec::new();
    // Some makers name the package at the end of the order number.
    let orders = ends::orders(pages);
    let mut known: Vec<Outline> = Vec::new();
    for code in orders.iter().filter_map(|o| o.code.as_deref()) {
        if !known.iter().any(|o| o.code == code) {
            known.extend(ends::find(code));
        }
    }
    let has_ends = orders.iter().any(|m| sizes.iter().chain(&known).any(|o| m.is_in(o)));
    sizes.extend(known);
    let figures = facts::lines(pages, &names);
    let read = part::read(pages);
    let titles: Vec<String> = read.iter().flat_map(|p| names_in(&p.title)).collect();
    // `TPA5581U-S5TR` is the TPA5581U and not the TPA5581.
    let is_of = |o: &Order, name: &str| {
        let is_start = |n: &&String| o.product.starts_with(n.as_str());
        let longest = names.iter().chain(&titles).filter(is_start).map(String::len).max();
        o.product.starts_with(name) && longest == Some(name.len())
    };
    // Drawings of one number of pins, each for another package, none with a name of a part above.
    let is_alike = read.iter().filter(|p| p.sides.is_some()).all(|p| {
        let count = |p: &Part| p.pins.iter().filter(|(p, _)| p.number != "EP").count();
        let others = || read.iter().filter(|q| q.sides.is_some() && !std::ptr::eq(*q, p));
        !p.package.is_empty()
            && !names_in(&p.title)
                .iter()
                .any(|m| names.iter().any(|n| m.starts_with(&n[..n.len().min(4)])))
            && others().all(|q| count(q) == count(p) && q.package != p.package)
    });
    let has_one = is_alike || read.len() == 1 && has_one_pinout(pages);
    // Packages that only one drawing fits. All products in this package have these pins.
    let drawings = |o: &Outline| read.iter().filter(|p| p.sides.is_some() && fits(p, o)).count();
    let lone: Vec<String> =
        sizes.iter().filter(|o| has_ends && drawings(o) == 1).map(|o| o.code.clone()).collect();
    // The pages of the drawings.
    let drawn: Vec<usize> = read
        .iter()
        .filter(|p| p.sides.is_some())
        .filter_map(|p| p.pages.first().copied())
        .collect();
    for mut part in read {
        let is_for_all = has_one && part.sides.is_some();
        let mut mine: Vec<String> = names_in(&part.title);
        // `ISL6622ACBZ` in a title is one of the parts in the heading, `VDD33` is none.
        mine.retain(|m| names.iter().any(|n| m.starts_with(&n[..n.len().min(4)])));
        // `TPP36208` stands above the pins of the TPP362080, the TPP362081 and so on.
        let of_family = |m: &String| -> Vec<String> {
            let stem = m.trim_end_matches('x');
            let all: Vec<String> = names.iter().filter(|n| n.starts_with(stem)).cloned().collect();
            if names.contains(m) || all.is_empty() { vec![m.clone()] } else { all }
        };
        if !orders.is_empty() {
            let words = part.title.split(|c: char| c.is_whitespace() || ",()".contains(c));
            let stems = words.filter_map(|w| w.strip_suffix('x')).filter(|w| is_name(w));
            mine.extend(stems.map(str::to_owned));
            mine = mine.iter().map(|m| product_of(&orders, m)).collect();
            mine = mine.iter().flat_map(of_family).collect();
            mine.dedup();
        }
        let is_named = !mine.is_empty();
        if mine.is_empty() {
            mine.clone_from(&names);
        }
        let count = part.pins.iter().filter(|(p, _)| p.number != "EP").count();
        let has_metal = is_metal_last(&part);
        let is_count =
            |o: &Outline| o.pins as usize + usize::from(has_metal && has_tab(o)) == count;
        let is_count = |o: &Outline| o.pins as usize == count || is_count(o);
        let mut beside = String::new();
        if part.inside.is_some() && part.package.is_empty() {
            if sizes.iter().any(is_count) {
                beside = named_nearby(pages, &part, &[]);
            } else {
                part.package = named_nearby(pages, &part, pages);
            }
        }
        let part = &part;
        // A page with more than one drawing doesn't tell whose package it names.
        let own = part.pages.first().copied().unwrap_or(0);
        let is_alone = part.sides.is_some() && drawn.iter().filter(|p| **p == own).count() == 1;
        let written = pages.get(own.wrapping_sub(1)).filter(|_| is_alone);
        let written = written.map_or_else(Beside::default, |p| Beside::read(p, count));
        let variant = sgmicro::variant(&part.title);
        let beside = families(&beside);
        let families = families(&part.package);
        let mut fitting: Vec<&Outline> = sizes.iter().filter(|o| fits(part, o)).collect();
        let usual: Vec<Outline> = families
            .iter()
            .chain(&beside)
            .filter(|f| !fitting.iter().any(|o| is_family(f.0, &o.family)))
            .filter_map(|f| {
                let known = standard::find(f.0, count as u32);
                known.or_else(|| {
                    (count.saturating_sub(1) as u32..=count as u32)
                        .find_map(|n| power::usual(f.0, n))
                })
            })
            .filter(is_count)
            .collect();
        fitting.extend(&usual);
        for name in &mine {
            let sold: Vec<&Sold> = list
                .iter()
                .filter(|s| s.is_of(name) && s.pins as usize == count)
                .filter(|s| {
                    let kind = outline::family(&s.kind);
                    families.is_empty()
                        || kind.is_none_or(|k| families.iter().any(|f| is_family(f.0, k.0)))
                })
                .collect();
            // Another product of this sheet has this number of pins, if the list is whole.
            let count_all = list.iter().filter(|s| s.is_of(name)).count();
            let is_whole = count_all < sold::SAMPLE;
            let is_other = is_whole && count_all > 0 && sold.is_empty();
            if is_other && !is_named {
                continue;
            }
            let listed: Vec<Outline> = sold
                .iter()
                .filter(|s| !fitting.iter().any(|o| is_same_body(o, s)))
                .filter_map(|s| standard::sized(s))
                .collect();
            let mut fitting = fitting.clone();
            // `ISL89163FR` is how the order numbers of one package begin, not a product.
            let begins: Vec<&Sold> = list
                .iter()
                .filter(|s| !s.is_of(name) && s.order.starts_with(name.as_str()))
                .collect();
            let is_mine = |o: &Outline| {
                begins
                    .iter()
                    .any(|s| outline::family(&s.kind).is_some_and(|k| is_family(k.0, &o.family)))
            };
            if sold.is_empty() && fitting.iter().any(|o| is_mine(o)) {
                fitting.retain(|o| is_mine(o));
            }
            let mine: Vec<&Order> = orders.iter().filter(|o| is_of(o, name)).collect();
            // `TP1281L1` is what one can order, `TP1281` only stands in the title.
            let is_other = |o: &Order| o.product.starts_with(name.as_str());
            if !is_named && mine.is_empty() && orders.iter().any(is_other) {
                continue;
            }
            if has_ends && mine.iter().all(|o| o.code.is_some()) && !mine.is_empty() {
                fitting.retain(|o| mine.iter().any(|m| m.is_in(o)));
                // Another product of this sheet has these pins.
                if fitting.is_empty() && !is_named {
                    continue;
                }
            }
            for o in &listed {
                if !fitting
                    .iter()
                    .any(|f| f.family == o.family && f.sizes["body"] == o.sizes["body"])
                {
                    fitting.push(o);
                }
            }
            fitting.retain(|o| written.fits(o));
            let mut add = |o: Option<&Outline>| {
                let is_taken = |s: &str| out.iter().any(|q: &Ready| q.symbol.name == s);
                let mut symbol = variant.map_or(name.clone(), |v| format!("{name}_{v}"));
                let start = symbol.clone();
                if let Some(o) = o.filter(|_| is_taken(&symbol)) {
                    symbol = format!("{start}_{}-{}", o.family, o.pins);
                    if is_taken(&symbol) {
                        // An SO of 14 pins comes in two widths.
                        let wide = o.sizes["body"][0].nominal;
                        symbol = format!("{symbol}_{}mm", (wide * 100.0).round() / 100.0);
                    }
                }
                let own = figures.get(name).map_or("", String::as_str);
                let Some(mut r) = ready(name, &symbol, part, o, density, own) else { return };
                // No other product of the sheet comes in this package.
                let comes = |n: &&String| {
                    orders.iter().any(|m| o.is_some_and(|o| m.is_in(o)) && is_of(m, n))
                };
                let is_only = has_ends && names.iter().filter(comes).eq([name])
                    || part.sides.is_some() && o.is_some_and(|o| lone.contains(&o.code));
                r.variant = variant.map(str::to_owned);
                if !is_named && names.len() > 1 && sold.is_empty() && !is_for_all && !is_only {
                    r.open.push(format!(
                        "the drawing does not say which of {} it is",
                        names.join(", ")
                    ));
                }
                if let Some(o) = o {
                    look_up(&mut r, o, &sold, is_whole);
                    let own = mine.iter().filter(|m| m.is_in(o) && m.variant.as_deref() == variant);
                    for m in own {
                        r.orders.push(m.order.clone());
                        r.is_sold |= m.is_sold;
                    }
                }
                let is_known = |q: &Ready| {
                    let foot = |r: &Ready| r.footprint.as_ref().map(|f| f.name.clone());
                    (&q.name, &q.package, &q.pins, foot(q))
                        == (&r.name, &r.package, &r.pins, foot(&r))
                };
                if !out.iter().any(is_known) {
                    out.push(r);
                }
            };
            if fitting.is_empty() {
                add(None);
            }
            fitting.iter().for_each(|o| add(Some(o)));
        }
    }
    // Which of two orders of pins one gets can't be told by the name of the package.
    let foot = |r: &Ready| r.footprint.as_ref().map(|f| f.name.clone());
    let order = |r: &Ready| -> Vec<(String, String)> {
        let mut all: Vec<_> =
            r.pins.iter().map(|p| (p.number.clone(), pinout::plain(&p.name))).collect();
        all.sort();
        all
    };
    let is_like = |r: &Ready, q: &Ready| {
        r.footprint.is_some()
            && (&q.name, foot(q), &q.variant) == (&r.name, foot(r), &r.variant)
            && r.open.is_empty()
            && q.open.is_empty()
    };
    let captions: Vec<String> = pages.iter().map(caption).collect();
    let mut told: Vec<(usize, String, String)> = Vec::new();
    for (i, r) in out.iter().enumerate() {
        let like: Vec<&Ready> = out.iter().filter(|q| is_like(r, q)).collect();
        let mine = order(r);
        let Some(other) = like.iter().find(|q| order(q) != mine) else { continue };
        let page = |r: &Ready| r.pages.first().copied().unwrap_or(0);
        let shown = |r: &Ready, n: &str| {
            r.pins.iter().find(|p| p.number == n).map_or(String::new(), |p| p.name.clone())
        };
        // One pin for each of the others.
        let mut apart: Vec<String> = Vec::new();
        for q in std::iter::once(other).chain(&like).filter(|q| order(q) != mine) {
            let theirs = order(q);
            let pin = mine.iter().find(|m| theirs.iter().any(|t| t.0 == m.0 && t.1 != m.1));
            let Some((n, _)) = pin else { continue };
            let text = format!("pin {n} is {} and not {}", shown(r, n), shown(q, n));
            if !apart.contains(&text) {
                apart.push(text);
            }
        }
        let is_apart = like.iter().filter(|q| page(q) == page(r)).count() == 1;
        let (note, name) = match apart.is_empty() {
            // A sheet about one product: its order number tells.
            false if names.len() == 1 && is_apart => {
                let at = like.iter().position(|q| std::ptr::eq(*q, r)).unwrap_or(0) + 1;
                let whole = format!("{}_{}_pinout{at}", r.name, r.package);
                let of = |r: &Ready| captions.get(page(r).wrapping_sub(1)).map_or("", |c| c);
                let all: Vec<&str> = like.iter().map(|q| of(q)).collect();
                let own = own_words(of(r), &all).map_or(String::new(), |w| format!(" {w},"));
                (format!("{ORDERS}{own} page {}, {}", page(r), apart.join(", ")), whole)
            }
            _ => ("two drawings of this package have different pins".to_owned(), String::new()),
        };
        told.push((i, note, name));
    }
    for (i, note, name) in told {
        if !name.is_empty() {
            let is_taken = out.iter().any(|r| r.symbol.name == name);
            let wide = foot(&out[i]).and_then(|f| Some(f.split('_').nth(1)?.to_owned()));
            let more = wide.filter(|_| is_taken).map_or(String::new(), |w| format!("_{w}"));
            out[i].rename(&format!("{name}{more}"));
        }
        out[i].open.push(note);
    }
    if has_ends {
        // A drawing without a title, or the one in the circuit, shows such a part once more.
        let foot = |r: &Ready| r.footprint.as_ref().map(|f| f.name.clone());
        let sure: Vec<_> = out
            .iter()
            .filter(|r| r.open.is_empty() && r.footprint.is_some())
            .map(|r| (r.name.clone(), foot(r)))
            .collect();
        out.retain(|r| r.open.is_empty() || !sure.contains(&(r.name.clone(), foot(r))));
    }
    out
}

/// Whether a part of a data sheet is meant by an order number: `TPS54331` by `TPS54331DR`.
pub fn is_for(part: &str, order: &str) -> bool {
    // Old sheets of IDT put the name of the maker before the part, and orders do not.
    let bare = |n: String| n.strip_prefix("IDT").map(str::to_owned).unwrap_or(n);
    let (part, order) = (bare(letters(part)), bare(letters(order)));
    if part.len() < 4 || order.len() < 4 {
        return false;
    }
    if order.starts_with(&part) || part.starts_with(&order) {
        return true;
    }
    // Names such as `STM32F103xB` leave places open.
    let digits = part.bytes().filter(u8::is_ascii_digit).count();
    let mut same = part.bytes().zip(order.bytes());
    digits > 2
        && part.contains('X')
        && order.len() >= part.len()
        && same.all(|(p, o)| p == o || p == b'X')
}

fn letters(name: &str) -> String {
    name.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_uppercase()).collect()
}

/// Whether a word is this order number. Reels have an ending of their own, which not every table
/// lists.
fn is_order(word: &str, order: &str) -> bool {
    let word = letters(word);
    word == order || word.len() > 6 && order.starts_with(&word) && order.len() < word.len() + 4
}

/// The parts that an order number means, in the package that the table of order numbers names.
/// Several if the sheet does not tell them apart, none if the sheet is about something else.
pub fn ordered(pages: &[Page], order: &str, mut parts: Vec<Ready>) -> Vec<Ready> {
    let whole = letters(order);
    // `R7FA2L1AB2DFM` is an RA2L1: then only the sheet tells.
    let is_named = parts.iter().any(|p| is_for(&p.name, order));
    let is_there = |w: &str| is_order(w, &whole) || letters(w).starts_with(&whole);
    if !is_named && !pages.iter().flat_map(|p| &p.words).any(|w| is_there(&w.text)) {
        return Vec::new();
    }
    parts.retain(|p| !is_named || is_for(&p.name, order));
    // `ISL28117` and not `ISL281`.
    let length =
        |p: &Ready| Some(letters(&p.name)).filter(|n| whole.starts_with(n)).map(|n| n.len());
    if let Some(longest) = parts.iter().filter_map(length).max() {
        parts.retain(|p| length(p) == Some(longest));
    }
    let Some((families, count)) = package_of(pages, &whole) else { return parts };
    let is_it = |p: &Ready| {
        let family = p.package.split('-').next().unwrap_or_default();
        let pins = p.pins.iter().filter(|p| p.number != "EP").count();
        (families.is_empty() || families.iter().any(|f| is_family(f, family)))
            // The metal area below can have a number of its own.
            && count.is_none_or(|c| c == pins || c + 1 == pins)
    };
    if parts.iter().any(is_it) {
        parts.retain(is_it);
    }
    parts
}

/// The kinds of package and the number of pins in the row of an order number.
fn package_of(pages: &[Page], order: &str) -> Option<(Vec<&'static str>, Option<usize>)> {
    for page in pages {
        for word in page.words.iter().filter(|w| is_order(&w.text, order)) {
            let mut row: Vec<_> = page
                .words
                .iter()
                .filter(|w| w.turns == word.turns && (w.base - word.base).abs() < 0.6 * word.size)
                .collect();
            row.sort_by(|a, b| a.from.total_cmp(&b.from));
            let row: Vec<String> = row.iter().map(|w| w.text.to_uppercase()).collect();
            let kinds: Vec<&str> = families(&row.join(" ")).iter().map(|f| f.0).collect();
            // `8 Ld SOIC`, `8-lead MSOP`, `SOIC-8`.
            let text = row.join(" ").replace('-', " ");
            let words: Vec<&str> = text.split(' ').collect();
            let is_lead = |w: &str| ["LD", "LEAD", "LEADS", "PIN", "PINS"].contains(&w);
            let count = words.windows(2).find_map(|w| {
                let beside = is_lead(w[1]) || outline::family(w[1]).is_some();
                let number = if beside { w[0].parse().ok() } else { None };
                number.or_else(|| outline::family(w[0]).and_then(|_| w[1].parse().ok()))
            });
            if !kinds.is_empty() {
                return Some((kinds, count.filter(|c| (3..2000).contains(c))));
            }
        }
    }
    None
}

/// Whether a line of the list means the package of this drawing.
fn is_same_body(o: &Outline, s: &Sold) -> bool {
    let [across, along] = o.sizes["body"][..] else { return false };
    outline::family(&s.kind).is_none_or(|k| is_family(k.0, &o.family))
        && s.differs([across.nominal, along.nominal], o.sizes["pitch"][0].nominal).is_none()
}

/// Notes the order numbers of a part, and compares its package with that of the list.
fn look_up(r: &mut Ready, o: &Outline, sold: &[&Sold], is_whole: bool) {
    let same: Vec<&&Sold> = sold.iter().filter(|s| is_same_body(o, s)).collect();
    r.orders = same.iter().map(|s| s.order.clone()).collect();
    r.is_sold = same.iter().any(|s| s.is_sold);
    if same.iter().any(|s| s.length > 0.0 && s.pitch > 0.0) {
        // Two sources agree now.
        r.open.retain(|d| {
            !d.contains("other data sheet")
                && !d.contains("the pitch was found only once")
                && !d.contains("so those of the standard")
        });
        r.is_listed = true;
    } else if let Some(s) = sold.first()
        && is_whole
        && same.is_empty()
    {
        let body = o.sizes["body"].iter().map(|b| b.nominal).collect::<Vec<_>>();
        let pitch = o.sizes["pitch"][0].nominal;
        r.open.extend(s.differs([body[0], body[1]], pitch));
    }
}

impl Ready {
    /// The files of the part, by their names.
    pub fn files(&self) -> Vec<(String, &str)> {
        let mut all = vec![(format!("{}.kicad_sym", self.symbol.name), self.symbol.text.as_str())];
        if let Some(f) = &self.footprint {
            all.push((format!("{}.kicad_mod", f.name), f.text.as_str()));
        }
        all
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Word;

    #[test]
    fn parts_go_with_their_order_numbers() {
        assert!(is_for("TPS54331", "tps54331dr"));
        assert!(is_for("STM32F103xB", "STM32F103CBT6"));
        assert!(!is_for("STM32F103xB", "STM32F103C6T6"));
        assert!(is_for("ISL6560", "ISL6560CBZ-T"));
        assert!(is_for("IDT74ALVC164245", "74ALVC164245PAG"));
        assert!(!is_for("TPS54332", "TPS54331DR"));
        assert!(!is_for("VDD", "VDD33A"));
    }

    #[test]
    fn the_row_of_an_order_number_names_the_package() {
        let word = |from: f64, base: f64, text: &str| {
            let to = from + 5.0 * text.len() as f64;
            Word { text: text.to_owned(), from, to, base, size: 10.0, turns: 0, has_bar: false }
        };
        let row = |base: f64, order: &str, kind: &str| {
            [(10.0, order), (200.0, "16"), (220.0, "Ld"), (240.0, kind)]
                .map(|(from, text)| word(from, base, text))
        };
        let words = [row(50.0, "ISL6560CBZ", "SOIC"), row(70.0, "ISL6560CVZ", "TSSOP")];
        let pages = [Page { words: words.concat(), ..Page::default() }];
        assert_eq!(package_of(&pages, "ISL6560CBZT"), Some((vec!["SOIC"], Some(16))));
        assert_eq!(package_of(&pages, "ISL6560CVZ"), Some((vec!["TSSOP"], Some(16))));
        assert_eq!(package_of(&pages, "ISL6561CVZ"), None);
    }
}
