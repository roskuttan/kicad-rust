//! Formulas in texts, `@{(3 - 2) * 8}`. Port of KiCad's `text_eval`, without its functions for
//! dates, random numbers and version control.

/// What a formula works with.
#[derive(Debug, Clone, PartialEq)]
enum Value {
    Number(f64),
    Text(String),
}

/// Formulas and brackets may be nested this deep.
const DEEPEST: u32 = 100;

/// The result as it reads in a text, or `None` if the formula makes no sense.
pub fn evaluate(formula: &str) -> Option<String> {
    let mut p = Parser {
        rest: formula,
        depth: 0,
    };
    let value = p.comparison()?;
    p.skip_space();
    p.rest.is_empty().then(|| value.text())
}

impl Value {
    fn number(&self) -> Option<f64> {
        match self {
            Value::Number(n) => Some(*n),
            Value::Text(t) => t.parse().ok(),
        }
    }

    fn text(&self) -> String {
        match self {
            Value::Text(t) => t.clone(),
            Value::Number(n) => number_text(*n),
        }
    }
}

fn number_text(n: f64) -> String {
    let whole = n.round();
    if (n - whole).abs() < 1e-10 && whole.abs() < 1e15 {
        return format!("{whole:.0}");
    }
    let size = n.abs();
    if n.is_finite() && !(1e-4..1e16).contains(&size) {
        let short = format!("{n:e}");
        let (digits, power) = short.split_once('e').unwrap_or((&short, "0"));
        let power: i32 = power.parse().unwrap_or(0);
        let sign = if power < 0 { '-' } else { '+' };
        return format!("{digits}e{sign}{:02}", power.abs());
    }
    format!("{n}")
}

struct Parser<'a> {
    rest: &'a str,
    depth: u32,
}

impl<'a> Parser<'a> {
    fn skip_space(&mut self) {
        self.rest = self.rest.trim_start();
    }

    fn take(&mut self, symbol: &str) -> bool {
        self.skip_space();
        match self.rest.strip_prefix(symbol) {
            Some(rest) => {
                self.rest = rest;
                true
            }
            None => false,
        }
    }

    /// The first of these that comes next.
    fn take_any(&mut self, symbols: &[&'static str]) -> Option<&'static str> {
        symbols.iter().copied().find(|s| self.take(s))
    }

    fn take_while(&mut self, wanted: impl Fn(char) -> bool) -> &'a str {
        let end = self.rest.find(|c| !wanted(c)).unwrap_or(self.rest.len());
        let (taken, rest) = self.rest.split_at(end);
        self.rest = rest;
        taken
    }

    fn comparison(&mut self) -> Option<Value> {
        self.depth += 1;
        if self.depth > DEEPEST {
            return None;
        }
        let mut left = self.sum()?;
        while let Some(op) = self.take_any(&["<=", ">=", "==", "!=", "<", ">"]) {
            let right = self.sum()?;
            if let (Value::Text(a), Value::Text(b), "==" | "!=") = (&left, &right, op) {
                left = Value::Number(((a == b) == (op == "==")) as u8 as f64);
                continue;
            }
            let (a, b) = (left.number()?, right.number()?);
            let holds = match op {
                "<=" => a <= b,
                ">=" => a >= b,
                "==" => a == b,
                "!=" => a != b,
                "<" => a < b,
                _ => a > b,
            };
            left = Value::Number(holds as u8 as f64);
        }
        self.depth -= 1;
        Some(left)
    }

    fn sum(&mut self) -> Option<Value> {
        let mut left = self.product()?;
        while let Some(op) = self.take_any(&["+", "-"]) {
            let right = self.product()?;
            let has_text = matches!(left, Value::Text(_)) || matches!(right, Value::Text(_));
            left = match op {
                "+" if has_text => Value::Text(left.text() + &right.text()),
                "+" => Value::Number(left.number()? + right.number()?),
                _ => Value::Number(left.number()? - right.number()?),
            };
        }
        Some(left)
    }

    fn product(&mut self) -> Option<Value> {
        let mut left = self.signed()?;
        while let Some(op) = self.take_any(&["*", "/", "%"]) {
            let (a, b) = (left.number()?, self.signed()?.number()?);
            left = Value::Number(match op {
                "*" => a * b,
                _ if b == 0.0 => return None,
                "/" => a / b,
                _ => a % b,
            });
        }
        Some(left)
    }

    fn signed(&mut self) -> Option<Value> {
        let mut signs = 0;
        let mut minus = false;
        while let Some(sign) = self.take_any(&["-", "+"]) {
            minus ^= sign == "-";
            signs += 1;
        }
        let base = self.single()?;
        // A power goes before the sign in front, and its exponent can have one of its own.
        let value = if self.take("^") {
            self.depth += 1;
            if self.depth > DEEPEST {
                return None;
            }
            let power = self.signed()?.number()?;
            self.depth -= 1;
            Value::Number(base.number()?.powf(power))
        } else {
            base
        };
        Some(match (signs, minus) {
            (0, _) | (_, false) => value,
            _ => Value::Number(0.0 - value.number()?),
        })
    }

    fn single(&mut self) -> Option<Value> {
        self.skip_space();
        if self.take("(") {
            let value = self.comparison()?;
            return self.take(")").then_some(value);
        }
        let first = self.rest.chars().next()?;
        match first {
            '"' | '\'' => self.quoted(first).map(Value::Text),
            '0'..='9' | '.' => self.number().map(Value::Number),
            _ => {
                let name = self.take_while(|c| c.is_alphanumeric() || c == '_');
                if name.is_empty() || !self.take("(") {
                    return None;
                }
                let mut args = Vec::new();
                while !self.take(")") {
                    if !args.is_empty() && !self.take(",") {
                        return None;
                    }
                    args.push(self.comparison()?);
                }
                call(name, &args)
            }
        }
    }

    fn quoted(&mut self, quote: char) -> Option<String> {
        let mut out = String::new();
        let mut chars = self.rest.char_indices().skip(1);
        while let Some((i, c)) = chars.next() {
            if c == quote {
                self.rest = &self.rest[i + 1..];
                return Some(out);
            }
            if c != '\\' {
                out.push(c);
                continue;
            }
            match chars.next()?.1 {
                'n' => out.push('\n'),
                't' => out.push('\t'),
                'r' => out.push('\r'),
                c @ ('\\' | '"' | '\'') => out.push(c),
                c => out.extend(['\\', c]),
            }
        }
        None
    }

    /// `12`, `1.5`, `2e-3`, `4k7`, `10u`, `3 mm` or `0.1in`. Lengths come out in millimetres.
    fn number(&mut self) -> Option<f64> {
        let digit = |c: char| c.is_ascii_digit();
        let mut digits = self.take_while(digit).to_owned();
        let mut scale = None;
        if let Some(rest) = self.rest.strip_prefix('.') {
            self.rest = rest;
            digits.push('.');
            digits.push_str(self.take_while(digit));
        } else if let Some(s) = self.prefix() {
            scale = Some(s);
            digits.push('.');
            digits.push_str(self.take_while(digit));
        }
        if self.at_exponent() {
            digits.push('e');
            self.rest = &self.rest[1..];
            if let Some(sign @ ('+' | '-')) = self.rest.chars().next() {
                digits.push(sign);
                self.rest = &self.rest[1..];
            }
            digits.push_str(self.take_while(digit));
        }
        if scale.is_none() {
            scale = self.prefix();
        }
        let value = digits.parse::<f64>().ok()? * scale.unwrap_or(1.0);
        if !value.is_finite() {
            return None;
        }
        let before = self.rest;
        self.skip_space();
        match unit(self.take_while(is_unit_letter)) {
            Some(size) => Some(value * size),
            None => {
                self.rest = before;
                Some(value)
            }
        }
    }

    fn at_exponent(&self) -> bool {
        let Some(rest) = self.rest.strip_prefix(['e', 'E']) else {
            return false;
        };
        rest.strip_prefix(['+', '-'])
            .unwrap_or(rest)
            .starts_with(|c: char| c.is_ascii_digit())
    }

    /// `k` in `4k7`, unless the letters are a unit.
    fn prefix(&mut self) -> Option<f64> {
        let word = &self.rest[..self
            .rest
            .find(|c| !is_unit_letter(c))
            .unwrap_or(self.rest.len())];
        if self.at_exponent() || unit(word).is_some() {
            return None;
        }
        let mut chars = self.rest.chars();
        let letter = chars.next()?;
        let scale = match letter {
            'a' => 1e-18,
            'f' => 1e-15,
            'p' => 1e-12,
            'n' => 1e-9,
            'u' | 'µ' | 'μ' => 1e-6,
            'm' => 1e-3,
            'k' | 'K' => 1e3,
            'M' => 1e6,
            'G' => 1e9,
            'T' => 1e12,
            'P' => 1e15,
            'E' => 1e18,
            // These only mark where the point goes, as in `4R7`.
            'R' | 'F'
                if !chars
                    .clone()
                    .next()
                    .is_some_and(|c| c.is_alphabetic() || c == '_') =>
            {
                1.0
            }
            _ => return None,
        };
        self.rest = chars.as_str();
        Some(scale)
    }
}

fn is_unit_letter(c: char) -> bool {
    c.is_alphabetic() || matches!(c, '"' | '\'' | '°')
}

/// How many millimetres it is, or 1 for angles and times.
fn unit(name: &str) -> Option<f64> {
    Some(match name {
        "mm" | "°" | "ps" | "fs" => 1.0,
        "cm" => 10.0,
        "in" | "\"" => 25.4,
        "mil" | "mils" => 0.0254,
        "um" => 0.001,
        _ => return None,
    })
}

fn call(name: &str, args: &[Value]) -> Option<Value> {
    let n = |i: usize| args.get(i).and_then(Value::number);
    let text = |i: usize| args.get(i).map(Value::text);
    let mark = |i: usize| text(i).map(|t| t.chars().next().unwrap_or(' '));
    let all = || args.iter().map(Value::number).collect::<Option<Vec<f64>>>();
    let positive = |v: f64| (v > 0.0).then_some(v);
    let fixed = |v: f64, places: Option<f64>| {
        format!("{v:.*}", places.unwrap_or(2.0).clamp(0.0, 100.0) as usize)
    };
    let number = match (name, args.len()) {
        ("format" | "fixed", 1..) => return Some(Value::Text(fixed(n(0)?, n(1)))),
        ("currency", 1..) => {
            let symbol = text(1).unwrap_or_else(|| "$".to_owned());
            return Some(Value::Text(symbol + &fixed(n(0)?, None)));
        }
        ("upper", 1) => return Some(Value::Text(text(0)?.to_uppercase())),
        ("lower", 1) => return Some(Value::Text(text(0)?.to_lowercase())),
        ("concat", 2..) => return Some(Value::Text(args.iter().map(Value::text).collect())),
        ("beforefirst" | "beforelast" | "afterfirst" | "afterlast", 2) => {
            let (whole, mark) = (text(0)?, mark(1)?);
            let split = if name.ends_with("first") {
                whole.split_once(mark)
            } else {
                whole.rsplit_once(mark)
            };
            return Some(Value::Text(match (split, name) {
                (Some((a, _)), "beforefirst" | "beforelast") => a.to_owned(),
                (Some((_, b)), _) => b.to_owned(),
                (None, "beforefirst" | "afterlast") => whole,
                (None, _) => String::new(),
            }));
        }
        ("replace", 3) => {
            let (whole, from) = (text(0)?, text(1)?);
            let done = if from.is_empty() {
                whole
            } else {
                whole.replace(&from, &text(2)?)
            };
            return Some(Value::Text(done));
        }
        ("if", 3) => return args.get(if n(0)? != 0.0 { 1 } else { 2 }).cloned(),
        ("enearest" | "eup" | "edown", 1..=2) => {
            series_value(name, n(0)?, &text(1).unwrap_or_else(|| "E24".to_owned()))?
        }
        ("abs", 1) => n(0)?.abs(),
        ("sum", 1..) => all()?.iter().sum(),
        ("avg", 1..) => all()?.iter().sum::<f64>() / args.len() as f64,
        ("min", 1..) => all()?.into_iter().fold(f64::INFINITY, f64::min),
        ("max", 1..) => all()?.into_iter().fold(f64::NEG_INFINITY, f64::max),
        ("round", 1..) => {
            let scale = 10f64.powf(if args.len() > 1 { n(1)?.trunc() } else { 0.0 });
            (n(0)? * scale).round() / scale
        }
        ("sqrt", 1) => Some(n(0)?).filter(|&v| v >= 0.0)?.sqrt(),
        ("pow", 2) => n(0)?.powf(n(1)?),
        ("floor", 1) => n(0)?.floor(),
        ("ceil", 1) => n(0)?.ceil(),
        ("shunt", 2) => {
            let (a, b) = (n(0)?, n(1)?);
            if a + b > 0.0 { a * b / (a + b) } else { 0.0 }
        }
        ("db", 1) => 10.0 * positive(n(0)?)?.log10(),
        ("dbv", 1) => 20.0 * positive(n(0)?)?.log10(),
        ("fromdb", 1) => 10f64.powf(n(0)? / 10.0),
        ("fromdbv", 1) => 10f64.powf(n(0)? / 20.0),
        _ => return None,
    };
    Some(Value::Number(number))
}

/// The standard value of resistors and capacitors next to `value`.
fn series_value(how: &str, value: f64, series: &str) -> Option<f64> {
    const E24: [f64; 24] = [
        100., 110., 120., 130., 150., 160., 180., 200., 220., 240., 270., 300., 330., 360., 390.,
        430., 470., 510., 560., 620., 680., 750., 820., 910.,
    ];
    let steps: usize = series.strip_prefix(['E', 'e'])?.parse().ok()?;
    let values: Vec<f64> = match steps {
        1 | 3 | 6 | 12 | 24 => E24.iter().step_by(24 / steps).copied().collect(),
        // The finer series follow the formula, with one well-known exception.
        48 | 96 | 192 => (0..steps)
            .map(|i| (100.0 * 10f64.powf(i as f64 / steps as f64)).round())
            .map(|v| if v == 919.0 { 920.0 } else { v })
            .collect(),
        _ => return None,
    };
    if value <= 0.0 {
        return None;
    }
    let decade = value.log10().floor();
    let wanted = value / 10f64.powf(decade) * 100.0;
    let (found, decade) = match how {
        "eup" => match values.iter().find(|&&v| v > wanted) {
            Some(&v) => (v, decade),
            None => (values[0], decade + 1.0),
        },
        "edown" => match values.iter().rev().find(|&&v| v < wanted) {
            Some(&v) => (v, decade),
            None => (values[values.len() - 1], decade - 1.0),
        },
        _ => {
            let off = |v: &&f64| (**v - wanted).abs();
            (
                *values.iter().min_by(|a, b| off(a).total_cmp(&off(b)))?,
                decade,
            )
        }
    };
    Some(found / 100.0 * 10f64.powf(decade))
}

#[cfg(test)]
mod tests {
    use super::evaluate;

    fn check(formula: &str, expected: &str) {
        assert_eq!(evaluate(formula).as_deref(), Some(expected), "{formula}");
    }

    #[test]
    fn arithmetic() {
        check("(3-2)*8+0", "8");
        check("1 + 2 * 3", "7");
        check("-2^2", "-4");
        check("2^3^2", "512");
        check("2^-1", "0.5");
        check("10 % 4", "2");
        check("7 >= 7", "1");
        check("0.1 + 0.2", "0.30000000000000004");
        check("1 / 100000", "1e-05");
    }

    #[test]
    fn numbers_with_units() {
        check("4k7", "4700");
        check("1in", "25.4");
        check("2 mm + 1", "3");
        check("3E3", "3000");
        check("0.5M", "500000");
    }

    #[test]
    fn text_and_functions() {
        check("\"Ch\" + 3", "Ch3");
        check("upper(\"ab\")", "AB");
        check("format(3.14159, 3)", "3.142");
        check("if(2 > 1, 'yes', 'no')", "yes");
        check("afterlast('a.b.c', '.')", "c");
        check("enearest(4600)", "4700");
        check("max(1, 5, 3)", "5");
    }

    #[test]
    fn nonsense() {
        for formula in ["", "1 +", "1 / 0", "foo", "nothing(1)", "(1", "'a", "1 2"] {
            assert_eq!(evaluate(formula), None, "{formula}");
        }
    }
}
