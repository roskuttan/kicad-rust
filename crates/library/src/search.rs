//! How well a part fits what a person typed.
//!
//! People type names in their own way: `soic8`, `usb c`, `opamp`, or the whole order number from a
//! bag, `STM32H743ZIT6` or `LM358DR`. All of these find the right part.

use crate::SymbolInfo;

/// What people call things, and what libraries call them.
const ALSO: [(&str, &[&str]); 36] = [
    ("opamp", &["operational", "opamps"]),
    ("op-amp", &["operational", "opamp"]),
    ("amp", &["amplifier"]),
    ("mcu", &["microcontroller"]),
    ("resistor", &["r_"]),
    ("res", &["resistor"]),
    ("capacitor", &["c_", "cp_"]),
    ("cap", &["capacitor"]),
    ("electrolytic", &["polarized", "cp_"]),
    ("inductor", &["l_"]),
    ("diode", &["d_"]),
    ("crystal", &["quartz", "resonator"]),
    ("xtal", &["crystal"]),
    ("quartz", &["crystal"]),
    ("pot", &["potentiometer"]),
    ("trimmer", &["potentiometer"]),
    ("fet", &["mosfet"]),
    ("nmos", &["n-channel", "n-mosfet"]),
    ("pmos", &["p-channel", "p-mosfet"]),
    ("button", &["push", "tactile"]),
    ("header", &["pinheader", "conn"]),
    ("connector", &["conn"]),
    ("socket", &["pinsocket", "receptacle"]),
    ("usbc", &["type-c", "usb_c"]),
    ("usb-c", &["type-c", "usb_c"]),
    ("typec", &["type-c", "usb_c"]),
    ("regulator", &["voltage-regulator", "ldo"]),
    ("ldo", &["low-dropout", "dropout"]),
    ("buck", &["step-down"]),
    ("boost", &["step-up"]),
    ("temp", &["temperature"]),
    ("accel", &["accelerometer"]),
    ("imu", &["accelerometer", "gyroscope", "inertial"]),
    ("eeprom", &["e2prom"]),
    ("optocoupler", &["opto-coupler", "optoisolator"]),
    ("fuse", &["polyfuse"]),
];

/// What a search looks at, all in lower case.
#[derive(Clone, Debug, Default)]
pub struct Searchable {
    pub name: String,
    /// The name without anything between letters and digits.
    squeezed: String,
    library: String,
    keywords: String,
    description: String,
    /// What people mean most of the time comes first.
    usual: i32,
    /// Names such as `STM32H743ZITx` leave places open.
    is_open: bool,
}

/// What was typed.
#[derive(Clone, Debug, Default)]
pub struct Query {
    words: Vec<Word>,
    is_loose: bool,
}

#[derive(Clone, Debug)]
struct Word {
    text: String,
    squeezed: String,
    also: &'static [&'static str],
    /// Letters and digits, as part numbers have.
    is_number: bool,
}

fn squeeze(text: &str) -> String {
    text.chars().filter(|c| c.is_alphanumeric()).collect()
}

fn is_number(text: &str) -> bool {
    text.len() >= 5
        && text.bytes().any(|b| b.is_ascii_digit())
        && text.bytes().any(|b| b.is_ascii_alphabetic())
}

impl Searchable {
    /// `id` is `Library:Name`.
    pub fn new(id: &str, info: &SymbolInfo) -> Searchable {
        let library = id.split_once(':').map_or("", |(l, _)| l).to_lowercase();
        let has = |sizes: &str| info.name.contains(sizes);
        let usual = match library.as_str() {
            "device" => 260,
            "power" | "connector_generic" | "switch" => 60,
            // Nothing that can be bought.
            "simulation_spice" => -500,
            l if l.ends_with("_ieee") => -80,
            // The sizes that are soldered most.
            _ if has("_0603_") => 60,
            _ if has("_0805_") => 55,
            _ if has("_0402_") => 50,
            _ if has("_1206_") => 45,
            _ => 0,
        };
        let shouts = !info.name.bytes().any(|b| b.is_ascii_lowercase() && b != b'x');
        let name = info.name.to_lowercase();
        Searchable {
            squeezed: squeeze(&name),
            is_open: shouts && info.name.contains('x') && is_number(&name),
            name,
            usual,
            library,
            keywords: format!("{} {}", info.keywords, info.footprint).to_lowercase(),
            description: info.description.to_lowercase(),
        }
    }
}

impl Query {
    pub fn new(text: &str) -> Query {
        let word = |w: &str| {
            let text = w.to_lowercase();
            let squeezed = squeeze(&text);
            let also = ALSO.iter().find(|(name, _)| *name == text).map_or(&[][..], |(_, a)| *a);
            Word { is_number: is_number(&squeezed), text, squeezed, also }
        };
        Query { words: text.split_whitespace().map(word).collect(), is_loose: false }
    }

    /// Also accepts slips of the finger. For when nothing else was found.
    pub fn loose(self) -> Query {
        Query { is_loose: true, ..self }
    }

    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }

    /// How well something fits all words, or `None` if one of them does not.
    pub fn score(&self, s: &Searchable) -> Option<i32> {
        let mut sum = s.usual - (s.name.len() as i32).min(60);
        for w in &self.words {
            let also = |a: &&str| {
                // `r_` also stands for the plain `R`.
                let is_all = a.strip_suffix('_').is_some_and(|a| s.name == a);
                let points = if is_all { Some(1000) } else { plain(a, s) };
                points.map(|points| points - 60)
            };
            let exact = plain(&w.text, s).max(w.also.iter().filter_map(also).max());
            sum += exact.max(w.number(s)).or_else(|| self.is_loose.then(|| w.nearly(s))?)?;
        }
        Some(sum)
    }
}

/// How well a word fits as it is.
fn plain(w: &str, s: &Searchable) -> Option<i32> {
    let in_name = s.name.match_indices(w).map(|(at, _)| {
        let before = s.name[..at].chars().next_back();
        match (at, s.name.len() - w.len()) {
            (0, 0) => 1000,
            (0, _) => 700,
            _ if before.is_none_or(|c| !c.is_alphanumeric()) => 480,
            _ => 330,
        }
    });
    let in_name = in_name.max();
    if in_name.is_some_and(|s| s > 480) {
        return in_name;
    }
    let word = |text: &str, whole: i32, start: i32| {
        let words = text.split(|c: char| !c.is_alphanumeric() && c != '.' && c != '+');
        words.filter(|t| t.starts_with(w)).map(|t| if t == w { whole } else { start }).max()
    };
    in_name
        .max(word(&s.keywords, 460, 240))
        .max(word(&s.library, 200, 160))
        .max(word(&s.description, 220, 140))
        .max(s.description.contains(w).then_some(40))
}

impl Word {
    /// How well it fits a name that is written in another way, or as an order number.
    fn number(&self, s: &Searchable) -> Option<i32> {
        let w = self.squeezed.as_str();
        if w.len() < 3 {
            return None;
        }
        let name = s.squeezed.as_str();
        let mut best = match name.find(w) {
            Some(0) if name.len() == w.len() => Some(980),
            Some(0) => Some(650),
            Some(_) => Some(300),
            None => None,
        };
        // Parts of our own have their order numbers among the keywords. Such a number says the
        // package too, so it comes before a name that only begins alike.
        if self.is_number && s.keywords.split_whitespace().any(|k| k == self.text) {
            best = Some(990);
        }
        if self.is_number {
            let same = |n: &str| n.bytes().zip(w.bytes()).all(|(a, b)| a == b || a == b'x');
            if s.is_open && same(name) {
                // What the name leaves open does not count as much as what it says.
                let open = name.bytes().filter(|b| *b == b'x').count() as i32;
                let fits = if name.len() == w.len() { 950 } else { 680 };
                best = best.max(Some(fits - 10 * open));
            }
            // The rest is the package, the reel and so on. The longest name is the closest.
            // Makers put up to three letters of their own before a common name, as `SN74HC595`.
            if name.len() < w.len() && is_number(name) {
                let at = w.find(name).filter(|at| *at <= 3);
                let at = at.filter(|at| w.bytes().take(*at).all(|b| b.is_ascii_alphabetic()));
                let points = |at| 600 + 8 * name.len().min(30) as i32 - 50 * at as i32;
                best = best.max(at.map(points));
            }
        }
        best
    }

    /// Whether only a slip of the finger is between it and a word of the part.
    fn nearly(&self, s: &Searchable) -> Option<i32> {
        let allowed = match self.squeezed.len() {
            0..4 => return None,
            4..8 => 1,
            _ => 2,
        };
        // Another digit is another part, not a slip.
        let digits = |t: &str| {
            let mut digits: Vec<u8> = t.bytes().filter(u8::is_ascii_digit).collect();
            digits.sort_unstable();
            digits
        };
        let own = digits(&self.squeezed);
        let near = |t: &str| slips(&self.squeezed, t, allowed).filter(|_| digits(t) == own);
        let words = |text: &str| text.split(|c: char| !c.is_alphanumeric()).filter_map(near).min();
        // The end of a long name is often left out.
        let start = s.squeezed.get(..self.squeezed.len()).and_then(near);
        let name = near(&s.squeezed).into_iter().chain(start).chain(words(&s.name)).min();
        let name = name.map(|n| 400 - 100 * n as i32);
        let rest = words(&s.keywords).into_iter().chain(words(&s.description)).min();
        name.max(rest.map(|n| 250 - 100 * n as i32))
    }
}

/// How many letters are wrong, missing, too many or in the wrong order, if not more than allowed.
fn slips(a: &str, b: &str, allowed: usize) -> Option<usize> {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len().abs_diff(b.len()) > allowed {
        return None;
    }
    let mut rows =
        [vec![0; b.len() + 1], (0..=b.len()).collect::<Vec<usize>>(), vec![0; b.len() + 1]];
    for i in 1..=a.len() {
        let [before, last, now] = &mut rows;
        now[0] = i;
        for j in 1..=b.len() {
            let swap = last[j - 1] + (a[i - 1] != b[j - 1]) as usize;
            now[j] = swap.min(last[j] + 1).min(now[j - 1] + 1);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                now[j] = now[j].min(before[j - 2] + 1);
            }
        }
        if now.iter().all(|n| *n > allowed) {
            return None;
        }
        rows.rotate_left(1);
    }
    Some(rows[1][b.len()]).filter(|n| *n <= allowed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slips_are_counted() {
        for (a, b, n) in [
            ("sensor", "sensor", Some(0)),
            ("sensro", "sensor", Some(1)),
            ("senor", "sensor", Some(1)),
            ("temprature", "temperature", Some(1)),
            ("cat", "dog", None),
            ("", "ab", Some(2)),
        ] {
            assert_eq!(slips(a, b, 2), n, "{a} {b}");
        }
    }
}
