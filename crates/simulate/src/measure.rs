//! Single numbers from the results: `MAX V(/out)`, `RMS P(R1) from=1m`, `WHEN V(/out)=2.5 rise=1`.

use crate::run::{Curve, Record};
use crate::unit::Unit;
use crate::{Notation, convert, number};
use std::borrow::Cow;

/// A measurement as in KiCad's simulator, or after `.meas` in a netlist.
#[derive(Clone, Debug, PartialEq)]
pub struct Measure {
    /// What it is called, or the text itself.
    pub name: String,
    /// The analysis it is for, such as `tran`, if it says so.
    analysis: Option<String>,
    kind: Kind,
}

#[derive(Clone, Debug, PartialEq)]
enum Kind {
    /// One number for all values in a range.
    Range { what: What, signal: String, from: Option<f64>, to: Option<f64> },
    /// The value at a place, or how fast it changes there.
    Value { signal: String, at: Place, is_rate: bool },
    /// The place itself.
    Where(Event),
    /// From one place to another.
    Between(Place, Place),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum What {
    Least,
    Most,
    LeastAt,
    MostAt,
    Swing,
    Average,
    Rms,
    Integral,
}

#[derive(Clone, Debug, PartialEq)]
enum Place {
    At(f64),
    When(Event),
}

/// One signal crosses another, or a fixed value.
#[derive(Clone, Debug, PartialEq)]
struct Event {
    signal: String,
    other: Other,
    direction: Direction,
    /// Which one, from 1. `None` is the last.
    count: Option<usize>,
    /// Crossings before this do not count.
    after: Option<f64>,
}

#[derive(Clone, Debug, PartialEq)]
enum Other {
    Value(f64),
    Signal(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Direction {
    Rise,
    Fall,
    Any,
}

const WHATS: [(&str, What); 11] = [
    ("min", What::Least),
    ("max", What::Most),
    ("min_at", What::LeastAt),
    ("max_at", What::MostAt),
    ("pp", What::Swing),
    ("avg", What::Average),
    ("mean", What::Average),
    ("rms", What::Rms),
    ("integ", What::Integral),
    ("integral", What::Integral),
    ("integrate", What::Integral),
];

/// Words of a measurement: `key=value` pairs, and the text between them.
struct Words {
    words: Vec<(String, Option<String>)>,
}

const KEYS: [&str; 8] = ["from", "to", "at", "val", "rise", "fall", "cross", "td"];

impl Words {
    /// Splits at spaces outside of brackets.
    fn new(text: &str) -> Words {
        let mut parts: Vec<String> = Vec::new();
        let (mut depth, mut in_word) = (0, false);
        for c in text.chars() {
            depth += i32::from(c == '(') - i32::from(c == ')');
            let is_space = c.is_whitespace() && depth <= 0;
            match parts.last_mut() {
                Some(last) if in_word && !is_space => last.push(c),
                _ if !is_space => parts.push(c.to_string()),
                _ => {}
            }
            in_word = !is_space;
        }
        let mut words: Vec<(String, Option<String>)> = Vec::new();
        let mut parts = parts.into_iter().peekable();
        while let Some(part) = parts.next() {
            let lower = part.to_lowercase();
            let key = KEYS.iter().find(|key| lower.split('=').next() == Some(key));
            let Some(key) = key else {
                words.push((part, None));
                continue;
            };
            // `from=1`, `from= 1` or `from = 1`.
            let mut value = part[key.len()..].trim_start_matches('=').to_owned();
            let is_open = part.ends_with('=') || part.len() == key.len();
            if value.is_empty() && is_open {
                value = parts.next_if(|next| next.starts_with('=')).unwrap_or(value);
                value = value.trim_start_matches('=').to_owned();
                if value.is_empty() {
                    value = parts.next().unwrap_or_default();
                }
            }
            words.push(((*key).to_owned(), Some(value)));
        }
        Words { words }
    }

    fn take(&mut self, key: &str) -> Option<String> {
        let at = self.words.iter().position(|(k, value)| k == key && value.is_some())?;
        self.words.remove(at).1
    }

    fn number(&mut self, key: &str) -> Result<Option<f64>, String> {
        let Some(text) = self.take(key) else { return Ok(None) };
        let value = number(&convert(&text, Notation::Spice, Notation::Si));
        value.map(Some).ok_or_else(|| format!("`{key}` needs a number, found `{text}`"))
    }

    /// The text that is left, up to a word.
    fn text(&mut self, end: &[&str]) -> String {
        let is_end = |word: &str| end.iter().any(|end| word.eq_ignore_ascii_case(end));
        let count = self.words.iter().take_while(|(word, _)| !is_end(word)).count();
        let words: Vec<String> = self.words.drain(..count).map(|(word, _)| word).collect();
        words.join(" ")
    }

    /// What comes from a word on.
    fn split_off(&mut self, word: &str) -> Option<Words> {
        let at = self.words.iter().position(|(w, _)| w.eq_ignore_ascii_case(word))?;
        let mut words = self.words.split_off(at);
        words.remove(0);
        Some(Words { words })
    }

    fn event(mut self) -> Result<Event, String> {
        let mut direction = Direction::Any;
        let mut count = Some(1);
        for (key, kind) in
            [("rise", Direction::Rise), ("fall", Direction::Fall), ("cross", Direction::Any)]
        {
            if let Some(text) = self.take(key) {
                direction = kind;
                count = match text.to_lowercase().as_str() {
                    "last" => None,
                    text => Some(text.parse().map_err(|_| format!("`{key}` needs a count"))?),
                };
            }
        }
        let after = self.number("td")?.or(self.number("from")?);
        let value = self.number("val")?;
        let text = self.text(&[]);
        let (signal, other) = match (value, text.rsplit_once('=')) {
            (Some(value), _) => (text, Other::Value(value)),
            (None, Some((signal, other))) => {
                let other = other.trim();
                let value = number(&convert(other, Notation::Spice, Notation::Si));
                let other = value.map_or(Other::Signal(other.to_owned()), Other::Value);
                (signal.trim().to_owned(), other)
            }
            _ => return Err(format!("`{text}` needs a value to reach, as in `V(out)=1`")),
        };
        if signal.is_empty() {
            return Err("a signal is missing".to_owned());
        }
        Ok(Event { signal, other, direction, count, after })
    }

    fn place(mut self) -> Result<Place, String> {
        Ok(match self.number("at")? {
            Some(at) => Place::At(at),
            None => Place::When(self.event()?),
        })
    }
}

impl Measure {
    /// Reads `MAX V(out)`, or a line such as `.meas tran top MAX V(out)`.
    pub fn parse(text: &str) -> Result<Measure, String> {
        let mut words = Words::new(text);
        let mut name = text.trim().to_owned();
        let mut analysis = None;
        let first = words.words.first().map_or("", |(word, _)| word).to_lowercase();
        if first.starts_with(".meas") {
            words.words.remove(0);
            let kinds = ["tran", "ac", "dc", "op", "noise", "sp"];
            let is_kind = |word: &str| kinds.iter().any(|k| word.eq_ignore_ascii_case(k));
            if words.words.first().is_some_and(|(word, _)| is_kind(word)) {
                analysis = Some(words.words.remove(0).0.to_lowercase());
            }
            if words.words.is_empty() {
                return Err("this measures nothing".to_owned());
            }
            name = words.words.remove(0).0;
        }
        if words.words.is_empty() {
            return Err("this measures nothing".to_owned());
        }
        let what = words.words.remove(0).0.to_lowercase();
        let kind = match what.as_str() {
            "find" | "deriv" | "derivative" => {
                let is_rate = what != "find";
                let at = words.number("at")?;
                let when = words.split_off("when");
                let signal = words.text(&[]);
                if signal.is_empty() {
                    return Err("a signal is missing".to_owned());
                }
                let at = match (at, when) {
                    (Some(at), _) => Place::At(at),
                    (None, Some(when)) => Place::When(when.event()?),
                    _ => return Err(format!("`{what}` needs `at=` or `when`")),
                };
                Kind::Value { signal, at, is_rate }
            }
            "when" => Kind::Where(words.event()?),
            "trig" => {
                let end = words.split_off("targ").ok_or("`trig` needs `targ`")?;
                Kind::Between(words.place()?, end.place()?)
            }
            _ => {
                let what = WHATS.iter().find(|(name, _)| *name == what);
                let (_, what) = *what.ok_or("this kind of measurement is not known")?;
                let (from, to) = (words.number("from")?, words.number("to")?);
                let signal = words.text(&[]);
                if signal.is_empty() {
                    return Err("a signal is missing".to_owned());
                }
                Kind::Range { what, signal, from, to }
            }
        };
        Ok(Measure { name, analysis, kind })
    }

    /// Whether it is meant for an analysis such as `.tran 1u 10m`.
    pub fn is_for(&self, command: &str) -> bool {
        let command = command.trim_start_matches('.').to_lowercase();
        self.analysis.as_deref().is_none_or(|kind| command.split_whitespace().next() == Some(kind))
    }

    /// The signals that it needs.
    pub fn signals(&self) -> Vec<&str> {
        fn of<'a>(event: &'a Event, out: &mut Vec<&'a str>) {
            out.push(&event.signal);
            if let Other::Signal(other) = &event.other {
                out.push(other);
            }
        }
        let mut out = Vec::new();
        match &self.kind {
            Kind::Range { signal, .. } => out.push(signal.as_str()),
            Kind::Value { signal, at, .. } => {
                out.push(signal);
                if let Place::When(event) = at {
                    of(event, &mut out);
                }
            }
            Kind::Where(event) => of(event, &mut out),
            Kind::Between(a, b) => {
                for place in [a, b] {
                    if let Place::When(event) = place {
                        of(event, &mut out);
                    }
                }
            }
        }
        out
    }

    /// Takes the measurement from results that have its signals.
    pub fn take(&self, record: &Record) -> Result<(f64, Unit), String> {
        let curve = |signal: &str| {
            let curve = record.curve(signal).ok_or_else(|| format!("`{signal}` is not known"))?;
            Ok::<_, String>((curve, values(curve)))
        };
        let axis = &record.axis;
        let find = |event: &Event| -> Result<f64, String> {
            let (_, a) = curve(&event.signal)?;
            let b = match &event.other {
                Other::Value(value) => Cow::Owned(vec![*value; a.len()]),
                Other::Signal(signal) => curve(signal)?.1,
            };
            event.find(axis, &a, &b).ok_or_else(|| format!("`{}` never gets there", event.signal))
        };
        let place = |place: &Place| match place {
            Place::At(at) => Ok(*at),
            Place::When(event) => find(event),
        };
        match &self.kind {
            Kind::Range { what, signal, from, to } => {
                let (curve, values) = curve(signal)?;
                what.of(axis, &values, *from, *to, curve.unit, record.unit)
                    .ok_or_else(|| "there are no results in this range".to_owned())
            }
            Kind::Value { signal, at, is_rate } => {
                let (curve, values) = curve(signal)?;
                let at = place(at)?;
                let missing = || "there are no results at this place".to_owned();
                let i = segment(axis, at).ok_or_else(missing)?;
                let rate = (values[i + 1] - values[i]) / (axis[i + 1] - axis[i]);
                Ok(match is_rate {
                    true => (rate, curve.unit.times(record.unit, -1)),
                    false => (values[i] + rate * (at - axis[i]), curve.unit),
                })
            }
            Kind::Where(event) => Ok((find(event)?, record.unit)),
            Kind::Between(a, b) => Ok((place(b)? - place(a)?, record.unit)),
        }
    }
}

fn values(curve: &Curve) -> Cow<'_, [f64]> {
    match &curve.samples {
        ecad_sim::Samples::Real(values) => Cow::Borrowed(values),
        ecad_sim::Samples::Complex(values) => values.iter().map(|c| c.magnitude()).collect(),
    }
}

/// The point before a place on the axis, if the results go so far.
fn segment(axis: &[f64], at: f64) -> Option<usize> {
    let slack = 1e-9 * (axis.last()? - axis.first()?).abs();
    (0..axis.len().checked_sub(1)?).find(|&i| {
        let (a, b) = (axis[i].min(axis[i + 1]), axis[i].max(axis[i + 1]));
        a != b && a - slack <= at && at <= b + slack
    })
}

impl What {
    fn of(
        self,
        axis: &[f64],
        values: &[f64],
        from: Option<f64>,
        to: Option<f64>,
        unit: Unit,
        of_axis: Unit,
    ) -> Option<(f64, Unit)> {
        let from = from.unwrap_or(f64::NEG_INFINITY);
        // ngspice takes 0 for no end.
        let to = to.filter(|to| *to != 0.0 || from < 0.0).unwrap_or(f64::INFINITY);
        // The points in the range, with one at each end where the range cuts between points.
        let mut points: Vec<(f64, f64)> = Vec::new();
        for i in 0..axis.len().min(values.len()) {
            let (x, y) = (axis[i], values[i]);
            if i > 0 {
                let (a, b) = (axis[i - 1], values[i - 1]);
                for cut in [from, to] {
                    if a < cut && cut < x {
                        points.push((cut, b + (y - b) * (cut - a) / (x - a)));
                    }
                }
            }
            if from <= x && x <= to {
                points.push((x, y));
            }
        }
        let best = |better: fn(&f64, &f64) -> bool| {
            points.iter().copied().reduce(|a, b| if better(&b.1, &a.1) { b } else { a })
        };
        let (least, most) = (best(|b, a| b < a)?, best(|b, a| b > a)?);
        let steps = || points.windows(2).map(|w| (w[1].0 - w[0].0, w[0].1, w[1].1));
        let width = points.last()?.0 - points.first()?.0;
        // A single point is its own average.
        let mean = |sum: f64, one: f64| if width == 0.0 { one } else { sum / width };
        let area = || steps().map(|(step, a, b)| 0.5 * step * (a + b)).sum::<f64>();
        // Exact where values change evenly from point to point.
        let square =
            || steps().map(|(step, a, b)| step * (a * a + a * b + b * b) / 3.0).sum::<f64>();
        Some(match self {
            What::Least => (least.1, unit),
            What::Most => (most.1, unit),
            What::LeastAt => (least.0, of_axis),
            What::MostAt => (most.0, of_axis),
            What::Swing => (most.1 - least.1, unit),
            What::Average => (mean(area(), points[0].1), unit),
            What::Rms => (mean(square(), points[0].1 * points[0].1).sqrt(), unit),
            What::Integral => (area(), unit.times(of_axis, 1)),
        })
    }
}

impl Event {
    fn find(&self, axis: &[f64], a: &[f64], b: &[f64]) -> Option<f64> {
        let mut last = None;
        let mut count = 0;
        for i in 1..axis.len() {
            let (before, now) = (a[i - 1] - b[i - 1], a[i] - b[i]);
            let rises = before < 0.0 && now >= 0.0;
            let falls = before > 0.0 && now <= 0.0;
            let counts = match self.direction {
                Direction::Rise => rises,
                Direction::Fall => falls,
                Direction::Any => rises || falls,
            };
            let at = axis[i - 1] + (axis[i] - axis[i - 1]) * before / (before - now);
            if !counts || self.after.is_some_and(|after| at < after) {
                continue;
            }
            count += 1;
            last = Some(at);
            if self.count == Some(count) {
                return last;
            }
        }
        last.filter(|_| self.count.is_none())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ecad_sim::Samples;

    /// A triangle: up to 1 V in a second, and down again in another.
    fn record() -> Record {
        let axis = vec![0.0, 0.5, 1.0, 1.5, 2.0];
        let curve = |name: &str, values: &[f64]| Curve {
            name: name.to_owned(),
            unit: Unit::VOLT,
            samples: Samples::Real(values.to_vec()),
        };
        let curves = vec![
            curve("V(a)", &[0.0, 0.5, 1.0, 0.5, 0.0]),
            curve("V(a) - V(b)", &[-0.25, 0.25, 0.75, 0.25, -0.25]),
        ];
        Record { axis, unit: Unit::SECOND, curves, ..Record::default() }
    }

    #[test]
    fn measures() {
        for (text, value, unit) in [
            ("MAX V(a)", 1.0, Unit::VOLT),
            ("max_at V(a)", 1.0, Unit::SECOND),
            ("PP V(a) - V(b)", 1.0, Unit::VOLT),
            ("avg V(a)", 0.5, Unit::VOLT),
            ("AVG V(a) from=250m to=750m", 0.5, Unit::VOLT),
            ("AVG V(a) from = 1 to= 1.25", 0.875, Unit::VOLT),
            ("RMS V(a)", (1.0f64 / 3.0).sqrt(), Unit::VOLT),
            ("INTEG V(a) to=1", 0.5, Unit::Of(1, 0, 1)),
            ("FIND V(a) at=1.25", 0.75, Unit::VOLT),
            ("DERIV V(a) AT=1.25", -1.0, Unit::Of(1, 0, -1)),
            ("FIND V(a) WHEN V(a) - V(b)=0 fall=1", 0.25, Unit::VOLT),
            ("WHEN V(a)=0.75 cross=2", 1.25, Unit::SECOND),
            ("WHEN V(a)=0.75 cross=LAST", 1.25, Unit::SECOND),
            ("when V(a)=750m td=1", 1.25, Unit::SECOND),
            ("TRIG V(a) VAL=0.25 RISE=1 TARG V(a) VAL=0.25 FALL=1", 1.5, Unit::SECOND),
            ("trig at=0.5 targ V(a)=0.5 fall=1", 1.0, Unit::SECOND),
            (".meas TRAN top MAX V(a)", 1.0, Unit::VOLT),
            (".measure width trig V(a)=0.5 rise=1 targ V(a)=0.5 fall=1", 1.0, Unit::SECOND),
        ] {
            let measure = Measure::parse(text).unwrap();
            let (found, of) = measure.take(&record()).unwrap_or_else(|e| panic!("{text}: {e}"));
            assert!((found - value).abs() < 1e-9 && of == unit, "{text}: {found} {of:?}");
        }
    }

    #[test]
    fn says_what_is_wrong() {
        for text in
            ["", "MAX", "HIGHEST V(a)", "MAX V(a) from=x", ".meas tran", "trig V(a)=1", "find V(a)"]
        {
            assert!(Measure::parse(text).is_err(), "{text}");
        }
        for text in ["MAX V(c)", "WHEN V(a)=2", "MAX V(a) from=5", "FIND V(a) at=9"] {
            assert!(Measure::parse(text).unwrap().take(&record()).is_err(), "{text}");
        }
    }
}
