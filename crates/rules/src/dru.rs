//! Reads rule files (`.kicad_dru`).

use crate::expr::{Expr, Unit, Units};
use crate::kind::Kind;
use crate::local::ZoneConnection;
use crate::settings::Severity;
use crate::rule::{Constraint, Disallow, Rule, Source};
use crate::value::LayerNames;
use ecad_board::{Layer, LayerSet};
use ecad_geom::Nm;
use std::fmt;

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct RuleError {
    /// Counted from 1.
    pub line: usize,
    /// In characters from the start of the line.
    pub column: usize,
    pub message: String,
}

impl fmt::Display for RuleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}, column {}: {}", self.line, self.column, self.message)
    }
}

impl std::error::Error for RuleError {}

/// Reads all rules of a file. KiCad drops the whole file if any part of it is wrong, so this does
/// not give a partial result either.
pub(crate) fn parse(text: &str, layers: &LayerNames) -> Result<Vec<Rule>, RuleError> {
    let tokens = tokens(text)?;
    Parser { tokens: &tokens, at: 0, layers }.file()
}

#[derive(Clone, PartialEq, Debug)]
enum What {
    Open,
    Close,
    Word(String),
    Quoted(String),
    End,
}

#[derive(Clone, Debug)]
struct Token {
    what: What,
    /// The space in front of it.
    space: String,
    line: usize,
    column: usize,
}

fn tokens(text: &str) -> Result<Vec<Token>, RuleError> {
    let is_space = |c: char| matches!(c, ' ' | '\r' | '\n' | '\t' | '\0');
    let mut tokens = Vec::new();
    let mut space = String::new();
    let mut lines = 0;
    for line in text.split_inclusive('\n') {
        lines += 1;
        if line.trim_start_matches(is_space).starts_with('#') {
            continue;
        }
        let mut rest = line;
        loop {
            let word = rest.trim_start_matches(is_space);
            space.push_str(&rest[..rest.len() - word.len()]);
            let column = line[..line.len() - word.len()].chars().count() + 1;
            let end = word.find(|c| is_space(c) || matches!(c, '(' | ')')).unwrap_or(word.len());
            let (what, length) = match word.chars().next() {
                None => break,
                Some('(') => (What::Open, 1),
                Some(')') => (What::Close, 1),
                Some('"') => {
                    let error = || RuleError {
                        line: lines,
                        column,
                        message: "Unterminated delimited string".to_owned(),
                    };
                    let length = closing_quote(&word[1..]).ok_or_else(error)?;
                    (What::Quoted(unescape(&word[1..=length])), length + 2)
                }
                Some(_) => (What::Word(word[..end].to_owned()), end),
            };
            tokens.push(Token { what, space: std::mem::take(&mut space), line: lines, column });
            rest = &word[length..];
        }
    }
    tokens.push(Token { what: What::End, space, line: lines.max(1), column: 1 });
    Ok(tokens)
}

fn closing_quote(text: &str) -> Option<usize> {
    let mut escaped = false;
    text.bytes().position(|b| {
        let is_end = b == b'"' && !escaped;
        escaped = b == b'\\' && !escaped;
        is_end
    })
}

fn unescape(text: &str) -> String {
    let mut out = Vec::with_capacity(text.len());
    let mut bytes = text.bytes().peekable();
    while let Some(b) = bytes.next() {
        if b != b'\\' {
            out.push(b);
            continue;
        }
        let mut number = |radix: u32, most: usize| {
            let mut value = None;
            for _ in 0..most {
                let Some(d) = bytes.peek().and_then(|&b| (b as char).to_digit(radix)) else { break };
                value = Some(value.unwrap_or(0) * radix + d);
                bytes.next();
            }
            value.map(|v| v as u8)
        };
        if let Some(octal) = number(8, 3) {
            out.push(octal);
            continue;
        }
        let known = match bytes.peek() {
            Some(b'"') => b'"',
            Some(b'\\') => b'\\',
            Some(b'a') => 7,
            Some(b'b') => 8,
            Some(b'f') => 12,
            Some(b'n') => b'\n',
            Some(b'r') => b'\r',
            Some(b't') => b'\t',
            Some(b'v') => 11,
            Some(b'x') => {
                bytes.next();
                let digits = bytes.clone().take(2).map_while(|b| (b as char).to_digit(16));
                let digits: Vec<u32> = digits.collect();
                bytes.by_ref().take(digits.len()).for_each(|_| ());
                let hex = digits.iter().fold(0, |v, d| v * 16 + d) as u8;
                out.push(if digits.is_empty() { b'x' } else { hex });
                continue;
            }
            _ => {
                out.push(b'\\');
                continue;
            }
        };
        out.push(known);
        bytes.next();
    }
    String::from_utf8_lossy(&out).into_owned()
}

struct Parser<'t> {
    tokens: &'t [Token],
    at: usize,
    layers: &'t LayerNames,
}

type Result<T, E = RuleError> = std::result::Result<T, E>;

impl<'t> Parser<'t> {
    fn next(&mut self) -> Result<&'t Token> {
        let token = &self.tokens[self.at];
        self.at = (self.at + 1).min(self.tokens.len() - 1);
        match &token.what {
            What::Word(t) | What::Quoted(t) if has_variable(t) => Err(error(token, "Unresolved text variable")),
            _ => Ok(token),
        }
    }

    fn peek(&self) -> &'t What {
        &self.tokens[self.at].what
    }

    /// Goes past `(` if something starts here, or past `)` and returns false if this is the end.
    fn enter(&mut self) -> Result<bool> {
        let token = self.next()?;
        match token.what {
            What::Open => Ok(true),
            What::Close => Ok(false),
            What::End => Err(error(token, "Missing ')'.")),
            _ => Err(error(token, "Missing '('.")),
        }
    }

    fn close(&mut self) -> Result<()> {
        let token = self.next()?;
        if token.what == What::Close { Ok(()) } else { Err(error(token, "Missing ')'.")) }
    }

    fn word(&mut self, expected: &str) -> Result<(&'t str, &'t Token)> {
        let token = self.next()?;
        match &token.what {
            What::Word(w) => Ok((w, token)),
            _ => Err(unexpected(token, expected)),
        }
    }

    /// A word that is not a number, or anything in quotes.
    fn text(&mut self, missing: &str) -> Result<(&'t str, &'t Token)> {
        let token = self.next()?;
        match &token.what {
            What::Word(w) if is_number(w) => Err(error(token, missing)),
            What::Word(w) | What::Quoted(w) => Ok((w, token)),
            _ => Err(error(token, missing)),
        }
    }

    fn file(mut self) -> Result<Vec<Rule>> {
        let mut rules = Vec::new();
        let mut has_version = false;
        while self.peek() != &What::End {
            let start = self.next()?;
            if start.what != What::Open {
                return Err(error(start, "Missing '('."));
            }
            let (word, token) = self.word("rule or version")?;
            if !has_version && word != "version" {
                return Err(error(token, "Missing version statement."));
            }
            has_version = true;
            match word {
                "version" => {
                    let (number, token) = self.word("version number")?;
                    if !is_number(number) {
                        return Err(unexpected(token, "version number"));
                    }
                    self.close()?;
                }
                "rule" => rules.push(self.rule()?),
                _ => return Err(unexpected(token, "rule or version")),
            }
        }
        Ok(rules)
    }

    fn rule(&mut self) -> Result<Rule> {
        let (name, _) = self.text("Missing rule name.")?;
        let mut rule = Rule::implicit(name, Source::Custom);
        let mut condition_at = None;
        while self.enter()? {
            const EXPECTED: &str = "constraint, condition, or disallow";
            let (word, token) = self.word(EXPECTED)?;
            match word {
                "constraint" => {
                    let constraint = self.constraint(&rule)?;
                    rule.constraints.push(constraint);
                }
                "condition" => {
                    let (condition, text, token) = self.condition("Missing condition expression.")?;
                    rule.condition = Some(condition);
                    rule.condition_text = text.to_owned();
                    condition_at = Some(token);
                    self.close()?;
                }
                "layer" if rule.layers.is_some() => {
                    return Err(error(token, "'layer' keyword already present."));
                }
                "layer" => rule.layers = Some(self.layer()?),
                "severity" => {
                    let expected = "ignore, warning, error, or exclusion";
                    let (word, token) = self.word(expected)?;
                    rule.severity = match word {
                        "ignore" => Severity::Ignore,
                        "warning" => Severity::Warning,
                        "error" => Severity::Error,
                        "exclusion" => Severity::Exclusion,
                        _ => return Err(unexpected(token, expected)),
                    };
                    self.close()?;
                }
                _ => return Err(unexpected(token, EXPECTED)),
            }
        }
        if let (Some(condition), Some(token)) = (&rule.condition, condition_at)
            && condition.needs_pair()
        {
            // For these, `AB.isCoupledDiffPair()` can tell from the first net alone.
            let is_pair = |k: Kind| matches!(k, Kind::Length | Kind::NetChainLength | Kind::Skew);
            let one_item = |c: &Constraint| c.kind.is_unary() && (condition.names_b() || !is_pair(c.kind));
            if rule.constraints.iter().any(one_item) {
                let message = format!(
                    "Item 'B' is not available for a single-item constraint in rule '{}'.",
                    rule.name
                );
                return Err(error(token, message));
            }
        }
        Ok(rule)
    }

    fn condition(&mut self, missing: &str) -> Result<(Expr, &'t str, &'t Token)> {
        let (text, token) = self.text(missing)?;
        let expr = Expr::parse(text, Units::Wanted).map_err(|e| in_text(token, &e))?;
        Ok((expr, text, token))
    }

    fn layer(&mut self) -> Result<LayerSet> {
        let token = self.next()?;
        let layers = match &token.what {
            What::Word(w) if w == "outer" => LayerSet::of(&[Layer::F_CU, Layer::B_CU]),
            What::Word(w) if w == "inner" => LayerSet::INNER_COPPER,
            What::Word(w) | What::Quoted(w) => {
                let found = self.layers.find(w);
                if found.is_empty() {
                    return Err(error(token, format!("Unrecognized layer '{w}'.")));
                }
                found
            }
            _ => return Err(error(token, "Missing layer name or type.")),
        };
        self.close()?;
        Ok(layers)
    }

    fn constraint(&mut self, rule: &Rule) -> Result<Constraint> {
        let (name, token) = self.word("a constraint type")?;
        let Some(kind) = Kind::from_name(name) else {
            let names: Vec<&str> = Kind::ALL.iter().map(|k| k.name()).collect();
            return Err(unexpected(token, &names.join(", ")));
        };
        if rule.constraints.iter().any(|c| c.kind == kind) {
            return Err(error(token, format!("Rule already has a '{name}' constraint.")));
        }
        let mut c = Constraint::new(kind);
        match kind {
            Kind::Disallow => {
                while self.peek() != &What::Close {
                    let (word, token) = self.text("Missing ')'.")?;
                    let Some(what) = Disallow::from_name(word) else {
                        let expected = "track, via, through_via, blind_via, micro_via, buried_via, pad, \
                                        zone, text, graphic, hole, or footprint.";
                        return Err(unexpected(token, expected));
                    };
                    c.disallow |= what;
                }
            }
            Kind::ReturnPath => c.return_path = Some(self.return_path()?),
            Kind::ZoneConnection => {
                let (word, token) = self.text("Missing ')'.")?;
                c.zone_connection = Some(match word {
                    "solid" => ZoneConnection::Solid,
                    "thermal_reliefs" => ZoneConnection::Thermal,
                    "none" => ZoneConnection::None,
                    _ => return Err(unexpected(token, "solid, thermal_reliefs or none.")),
                });
            }
            Kind::MinResolvedSpokes => {
                let (word, token) = self.word("number")?;
                if !is_number(word) {
                    return Err(unexpected(token, "number"));
                }
                c.range.min = Some(leading_integer(word));
            }
            Kind::Assertion => {
                let (test, _, token) = self.condition("Missing assertion expression.")?;
                if test.needs_pair() {
                    return Err(error(token, "Item 'B' is not available in assertion expressions."));
                }
                c.test = Some(test);
            }
            _ => {
                self.range(&mut c)?;
                return Ok(c);
            }
        }
        self.close()?;
        Ok(c)
    }

    /// `(layer "B.Cu") (net "GND")`
    fn return_path(&mut self) -> Result<(String, String)> {
        let (mut layer, mut net) = Default::default();
        while self.peek() == &What::Open {
            self.next()?;
            let (word, _) = self.word("layer or net")?;
            let to = match word {
                "layer" => &mut layer,
                "net" => &mut net,
                _ => {
                    while !matches!(self.next()?.what, What::Close | What::End) {}
                    continue;
                }
            };
            *to = self.text("Missing name.")?.0.to_owned();
            self.close()?;
        }
        Ok((layer, net))
    }

    /// `(min 0.2mm) (opt 0.3mm) (max 1mm)`, up to the end of the constraint.
    fn range(&mut self, c: &mut Constraint) -> Result<()> {
        let in_time = matches!(c.kind, Kind::Length | Kind::NetChainLength | Kind::StubLength | Kind::Skew);
        let units = match c.kind {
            Kind::HoleAspectRatio
            | Kind::ViaCount
            | Kind::MicroviaStackDepth
            | Kind::ViaDangling
            | Kind::BridgedMask => Units::None,
            // Rules had to leave out the unit of angles once.
            Kind::TrackAngle => Units::Degrees,
            _ => Units::Wanted,
        };
        let mut measure = None;
        while self.enter()? {
            let expected = "min, max, opt, or within_diff_pairs";
            let (word, token) = self.word(expected)?;
            if word == "within_diff_pairs" {
                if c.kind != Kind::Skew {
                    let message = "within_diff_pairs option invalid for constraint type.";
                    return Err(error(token, message));
                }
                c.options.within_pairs = true;
                self.close()?;
                continue;
            }
            if !matches!(word, "min" | "max" | "opt") {
                return Err(unexpected(token, expected));
            }
            let text = self.rest()?;
            if text.is_empty() {
                return Err(error(token, format!("Missing {word} value.")));
            }
            let value = Expr::parse(&text, units).map_err(|e| in_text(token, &e))?;
            let (value, unit) = value.constant();
            let own_measure = Measure::of(unit);
            if own_measure == Measure::Time && !in_time {
                return Err(error(token, "Time based units not allowed for constraint type."));
            }
            if measure.replace(own_measure).is_some_and(|m| m != own_measure) {
                return Err(error(token, "Mixed units for constraint values."));
            }
            if in_time {
                c.options.is_time = own_measure == Measure::Time;
                c.options.is_length = !c.options.is_time;
            }
            let scale = if c.kind == Kind::HoleAspectRatio { 1000.0 } else { 1.0 };
            let value: Nm = ecad_geom::round(value * scale);
            *match word {
                "min" => &mut c.range.min,
                "max" => &mut c.range.max,
                _ => &mut c.range.opt,
            } = Some(value);
        }
        Ok(())
    }

    /// Everything up to the closing parenthesis, which it goes past.
    fn rest(&mut self) -> Result<String> {
        let mut text = String::new();
        let mut depth = 1;
        loop {
            let token = self.next()?;
            let part = match &token.what {
                What::End => return Err(error(token, "Missing ')'.")),
                What::Open => {
                    depth += 1;
                    "("
                }
                What::Close => {
                    depth -= 1;
                    if depth == 0 {
                        return Ok(text);
                    }
                    ")"
                }
                What::Word(w) | What::Quoted(w) => w,
            };
            if !text.is_empty() {
                text.push_str(&token.space);
            }
            text.push_str(part);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Measure {
    None,
    Length,
    Angle,
    Time,
}

impl Measure {
    fn of(unit: Option<Unit>) -> Measure {
        match unit {
            None => Measure::None,
            Some(Unit::Mil | Unit::Mm | Unit::Inch) => Measure::Length,
            Some(Unit::Degree) => Measure::Angle,
            Some(Unit::Femtosecond | Unit::Picosecond) => Measure::Time,
        }
    }
}

fn error(token: &Token, message: impl Into<String>) -> RuleError {
    RuleError { line: token.line, column: token.column, message: message.into() }
}

fn in_text(token: &Token, e: &crate::expr::ExprError) -> RuleError {
    RuleError { line: token.line, column: token.column + e.position, message: e.message.clone() }
}

fn unexpected(token: &Token, expected: &str) -> RuleError {
    let text = match &token.what {
        What::Open => "(",
        What::Close => ")",
        What::Word(w) | What::Quoted(w) => w,
        What::End => return error(token, "Incomplete statement."),
    };
    error(token, format!("Unrecognized item '{text}'. Expected {expected}."))
}

/// `${Class:NAME}` is no variable: conditions use it to select footprints.
fn has_variable(text: &str) -> bool {
    text.match_indices("${").any(|(i, _)| {
        let name = &text[i + 2..];
        !name.contains('}') || crate::pattern::starts_ignoring_case(name, "Class:").is_none()
    })
}

fn is_number(word: &str) -> bool {
    let digits = word.strip_prefix(['+', '-']).unwrap_or(word);
    let mantissa = digits.split(['e', 'E']).next().unwrap_or_default();
    mantissa.contains(|c: char| c.is_ascii_digit())
        && mantissa.chars().all(|c| c.is_ascii_digit() || c == '.')
        && digits.parse::<f64>().is_ok()
}

fn leading_integer(word: &str) -> i32 {
    let end = word.find(|c: char| !c.is_ascii_digit() && !matches!(c, '+' | '-')).unwrap_or(word.len());
    word[..end].parse().unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Result<Vec<Rule>> {
        let board = ecad_board::Board::parse("(kicad_pcb (version 20241229))").unwrap();
        parse(text, &LayerNames::new(&board))
    }

    #[test]
    fn reads_rules() {
        let rules = read(
            r#"(version 1)
            # (nonsense
            (rule "a \"b\""
                (constraint clearance (min 0.2mm) (opt "0.1mm" * 2 + 1mil))
                (constraint disallow track "via")
                (constraint track_angle (min 90deg) (max 135deg))
                (layer "?.Cu") (severity warning)
                (condition "A.NetClass == 'HV'"))
            (rule b (constraint skew (within_diff_pairs) (max 5ps)) (layer inner))"#,
        )
        .unwrap();
        let [a, b] = &rules[..] else { panic!("{rules:?}") };
        assert_eq!(a.name, "a \"b\"");
        assert_eq!((a.constraints[0].range.min, a.constraints[0].range.opt), (Some(200_000), Some(225_400)));
        assert_eq!(a.constraints[1].disallow, Disallow(Disallow::TRACKS.0 | Disallow::VIAS.0));
        assert_eq!(a.constraints[2].range.max, Some(135));
        assert_eq!(a.layers, Some(LayerSet::of(&[Layer::F_CU, Layer::B_CU])));
        assert_eq!(a.severity, Severity::Warning);
        assert!(b.constraints[0].options.within_pairs && b.constraints[0].options.is_time);
        assert_eq!(b.constraints[0].range.max, Some(5_000_000));
        assert_eq!(b.layers, Some(LayerSet::INNER_COPPER));
    }

    #[test]
    fn refuses_mistakes() {
        for bad in [
            "(rule x)",
            "(version 1) (rule)",
            "(version 1) (rule x",
            "(version 1) (rule x (constraint clearance (min 1)))",
            "(version 1) (rule x (constraint clearance (min 1ps)))",
            "(version 1) (rule x (constraint nonsense (min 1mm)))",
            "(version 1) (rule x (layer Nowhere))",
            "(version 1) (rule x (condition \"A.Nonsense == 1\"))",
            "(version 1) (rule x (condition \"A.Type == B.Type\") (constraint track_width (min 1mm)) (constraint hole_size (min 1mm)))",
            "(version 1) (rule x (constraint clearance (min 1mm)) (constraint clearance (min 1mm)))",
            "(version 1) (rule ${NAME})",
            "(version 1) (rule \"x)",
        ] {
            assert!(read(bad).is_err(), "{bad}");
        }
        assert!(read("(version 1) (rule x (condition \"A.memberOfFootprint('${Class:Q}')\"))").is_ok());
        assert_eq!(read("(version 1)\n(rule x (layer (") .unwrap_err().line, 2);
    }
}
