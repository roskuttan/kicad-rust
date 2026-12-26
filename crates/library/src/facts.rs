//! What data sheets say of parts in numbers: how much a regulator loses, how fast an amplifier is.
//!
//! ```
//! let facts: ecad_library::Facts =
//!     "way=linear vin=2.2~-~6#1 drop=-~0.13~0.212@1;-~0.05~-@0.3#5".parse().unwrap();
//! assert_eq!(facts.way.as_deref(), Some("linear"));
//! assert_eq!(facts.most("vin"), Some(6.0));
//! assert_eq!(facts.usual("drop"), Some(0.13));
//! assert_eq!(facts.all("drop")[1].at("a"), Some(0.3));
//! assert_eq!(facts.all("drop")[1].page, Some(5));
//! ```

use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt;
use std::str::FromStr;
use std::sync::LazyLock;

/// The field of a symbol or footprint with such figures. Those there count before all others, so that
/// a person can put them right.
pub const FIELD: &str = "Figures";

/// One figure, at one point.
#[derive(Clone, PartialEq, Default, Debug)]
pub struct Fact {
    pub least: Option<f64>,
    pub usual: Option<f64>,
    pub most: Option<f64>,
    /// What it holds at, by letter: `a` is the current.
    pub at: Vec<(String, f64)>,
    pub page: Option<u32>,
}

impl Fact {
    pub fn at(&self, what: &str) -> Option<f64> {
        self.at.iter().find(|a| a.0 == what).map(|a| a.1)
    }

    /// The usual one, or else the middle of its limits, or the only limit there is.
    pub fn value(&self) -> Option<f64> {
        let middle = || Some((self.least? + self.most?) / 2.0);
        self.usual.or_else(middle).or(self.most).or(self.least)
    }
}

/// All that is told of a part.
#[derive(Clone, PartialEq, Default, Debug)]
pub struct Facts {
    /// The sheet that they are from.
    pub sheet: Option<String>,
    /// What kind of part it is: `linear`, `buck`, `opamp`.
    pub way: Option<String>,
    all: Vec<(String, Vec<Fact>)>,
}

impl Facts {
    /// Each point of a figure, or nothing.
    pub fn all(&self, key: &str) -> &[Fact] {
        self.all.iter().find(|f| f.0 == key).map_or(&[], |f| &f.1)
    }

    /// The first point, which is the main one.
    pub fn get(&self, key: &str) -> Option<&Fact> {
        self.all(key).first()
    }

    /// See [`Fact::value`].
    pub fn usual(&self, key: &str) -> Option<f64> {
        self.get(key)?.value()
    }

    pub fn least(&self, key: &str) -> Option<f64> {
        self.get(key)?.least
    }

    pub fn most(&self, key: &str) -> Option<f64> {
        self.get(key)?.most
    }

    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.all.iter().map(|f| &*f.0)
    }
}

/// Why figures can't be read.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct FactsError(String);

impl fmt::Display for FactsError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "`{}` isn't a figure such as `vin=2.2~-~6#1`", self.0)
    }
}

impl std::error::Error for FactsError {}

fn number(text: &str) -> Result<Option<f64>, FactsError> {
    if text == "-" {
        return Ok(None);
    }
    let number = text.parse().ok().filter(|n: &f64| n.is_finite());
    number.map(Some).ok_or_else(|| FactsError(text.to_owned()))
}

impl FromStr for Fact {
    type Err = FactsError;

    fn from_str(text: &str) -> Result<Fact, FactsError> {
        let error = || FactsError(text.to_owned());
        let (rest, page) = match text.split_once('#') {
            Some((rest, page)) => (rest, Some(page.parse().map_err(|_| error())?)),
            None => (text, None),
        };
        let mut words = rest.split('@');
        let values = words.next().unwrap_or("");
        let values: Vec<_> = values.split('~').map(number).collect::<Result<_, _>>()?;
        let (least, usual, most) = match values[..] {
            [usual @ Some(_)] => (None, usual, None),
            [least, usual, most] if least.or(usual).or(most).is_some() => (least, usual, most),
            _ => return Err(error()),
        };
        let at = words.map(|w| {
            let (what, value) = w.split_once('=').unwrap_or(("a", w));
            Ok((what.to_owned(), number(value)?.ok_or_else(error)?))
        });
        Ok(Fact { least, usual, most, at: at.collect::<Result<_, _>>()?, page })
    }
}

/// The figures of a line, without its names.
impl FromStr for Facts {
    type Err = FactsError;

    fn from_str(text: &str) -> Result<Facts, FactsError> {
        let mut out = Facts::default();
        for word in text.split_whitespace() {
            let (key, value) = word.split_once('=').ok_or_else(|| FactsError(word.to_owned()))?;
            match key {
                "sheet" => out.sheet = Some(value.replace('_', " ")),
                "way" => out.way = Some(value.to_owned()),
                _ => {
                    let mut points: Vec<Fact> =
                        value.split(';').map(str::parse).collect::<Result<_, _>>()?;
                    // The page behind the last one is that of all.
                    let page = points.last().and_then(|p| p.page);
                    points.iter_mut().for_each(|p| p.page = p.page.or(page));
                    out.all.push((key.to_owned(), points));
                }
            }
        }
        Ok(out)
    }
}

type Table = (Vec<Facts>, HashMap<&'static str, usize>);

static TABLE: LazyLock<Table> = LazyLock::new(|| read(include_str!("../data/facts.txt")));

fn read(text: &'static str) -> Table {
    let (mut all, mut places) = (Vec::new(), HashMap::new());
    for line in text.lines().filter(|l| !l.starts_with('#') && !l.trim().is_empty()) {
        let (names, rest) = line.split_once(' ').unwrap_or((line, ""));
        // A test looks for lines that can't be read.
        let Ok(facts) = rest.parse() else { continue };
        for name in names.split('|') {
            places.insert(name, all.len());
        }
        all.push(facts);
    }
    (all, places)
}

/// The figures of the part with one of these names, such as its value and its order number.
pub fn facts(names: &str) -> Option<&'static Facts> {
    look(&TABLE, names)
}

fn look<'t>((all, places): &'t Table, names: &str) -> Option<&'t Facts> {
    let names = names.to_uppercase();
    let is_edge = |c: char| c.is_whitespace() || matches!(c, '_' | '/' | '(' | ')' | ',');
    let longest = |word: &str| {
        let ends = (4..=word.len()).rev().filter(|&end| word.is_char_boundary(end));
        // `LM35` is not the LM358.
        let is_whole =
            |end: &usize| !(is_digit(word, *end) && is_digit(word, *end - 1)) || *end == word.len();
        ends.filter(is_whole).find_map(|end| places.get(&word[..end]))
    };
    names.split(is_edge).find_map(longest).map(|&k| &all[k])
}

fn is_digit(word: &str, at: usize) -> bool {
    word.as_bytes().get(at).is_some_and(u8::is_ascii_digit)
}

/// The figures of a part whose own field may tell them.
pub fn facts_of(field: Option<&str>, names: &str) -> Option<Cow<'static, Facts>> {
    let own = field.and_then(|text| text.parse::<Facts>().ok()).filter(|f| *f != Facts::default());
    own.map(Cow::Owned).or_else(|| facts(names).map(Cow::Borrowed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_lines_can_be_read() {
        let lines = include_str!("../data/facts.txt").lines();
        let mut names = std::collections::HashSet::new();
        for line in lines.filter(|l| !l.starts_with('#') && !l.trim().is_empty()) {
            let (own, rest) = line.split_once(' ').expect(line);
            let facts: Facts = rest.parse().unwrap_or_else(|e| panic!("{line}: {e}"));
            assert!(facts.sheet.is_some(), "whose sheet? {line}");
            for name in own.split('|') {
                assert!(name.len() >= 4 && *name == name.to_uppercase(), "{line}");
                assert!(names.insert(name), "{name} is there twice");
            }
        }
    }

    #[test]
    fn the_longest_name_wins() {
        let table = read("ACME80|ACME80A sheet=A way=linear\nACME8012 sheet=B vfb=0.5~0.6~0.7\n");
        let sheet = |names: &str| look(&table, names).and_then(|f| f.sheet.as_deref());
        assert_eq!(sheet("acme80airz-t7"), Some("A"));
        assert_eq!(sheet("ACME8012IRZ SOIC-8"), Some("B"));
        assert_eq!(sheet("ACME801"), None);
        assert_eq!(sheet("SOIC-8 ACME80"), Some("A"));
    }

    #[test]
    fn a_field_counts_first() {
        let own = facts_of(Some("way=buck fsw=5e5"), "ACME").unwrap();
        assert_eq!((own.way.as_deref(), own.usual("fsw")), (Some("buck"), Some(5e5)));
        assert_eq!(facts_of(Some("whatever"), "ACME"), None);
        assert!("vin=1~2".parse::<Facts>().is_err() && "vin=-".parse::<Facts>().is_err());
    }
}
