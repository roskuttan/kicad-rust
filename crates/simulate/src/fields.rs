//! Reads the fields `Sim.Pins` and `Sim.Params`, and values of parts.

use crate::kind::Family;
use crate::model::Model;
use crate::value::number;

/// The fields that say how a part is simulated.
pub(crate) const DEVICE: &str = "Sim.Device";
pub(crate) const SUBTYPE: &str = "Sim.Type";
pub(crate) const PINS: &str = "Sim.Pins";
pub(crate) const UNITS: &str = "Sim.Decomposition";
pub(crate) const PARAMS: &str = "Sim.Params";
pub(crate) const LIBRARY: &str = "Sim.Library";
pub(crate) const NAME: &str = "Sim.Name";
pub(crate) const NODES: &str = "Sim.NodesFormat";

/// The fields of a part, with their text variables replaced.
#[derive(Clone, Debug, Default)]
pub(crate) struct Fields(pub Vec<(String, String)>);

impl Fields {
    pub fn get(&self, name: &str) -> &str {
        self.0.iter().find(|(n, _)| n == name).map_or("", |(_, value)| value)
    }

    pub fn set(&mut self, name: &str, value: String) {
        match self.0.iter_mut().find(|(n, _)| n == name) {
            Some((_, old)) => *old = value,
            None => self.0.push((name.to_owned(), value)),
        }
    }
}

/// Flags that are written without a value.
const FLAGS: [&str; 3] = ["off", "thermal", "xpart"];

fn take_name(text: &str) -> usize {
    let letter = |b: u8| b.is_ascii_alphabetic() || b == b'_';
    match text.bytes().next() {
        Some(first) if letter(first) => {
            text.bytes().take_while(|&b| letter(b) || b.is_ascii_digit()).count()
        }
        _ => 0,
    }
}

/// Splits `a=1 b="two words" off` into names and values.
pub(crate) fn pairs(text: &str) -> Result<Vec<(&str, String)>, String> {
    let mut out = Vec::new();
    let mut rest = text.trim_start();
    while !rest.is_empty() {
        let wrong = || format!("expected `name=value` at `{rest}`");
        let end = take_name(rest);
        if end == 0 {
            return Err(wrong());
        }
        let name = &rest[..end];
        let after = rest[end..].trim_start();
        let Some(value) = after.strip_prefix('=') else {
            if !FLAGS.iter().any(|f| f.eq_ignore_ascii_case(name)) {
                return Err(wrong());
            }
            out.push((name, "1".to_owned()));
            rest = after;
            continue;
        };
        let value = value.trim_start();
        let quoted = value.strip_prefix('"').and_then(quoted);
        let (value, after) = quoted.unwrap_or_else(|| {
            let end = value.find(char::is_whitespace).unwrap_or(value.len());
            (value[..end].to_owned(), &value[end..])
        });
        if !after.is_empty() && !after.starts_with(char::is_whitespace) {
            return Err(wrong());
        }
        out.push((name, value));
        rest = after.trim_start();
    }
    Ok(out)
}

/// Reads up to the closing quotes. `\"` and `\\` stand for the marks themselves.
fn quoted(text: &str) -> Option<(String, &str)> {
    let mut out = String::new();
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        match c {
            '"' => return Some((out, &text[at + 1..])),
            '\\' => match chars.next_if(|(_, next)| matches!(next, '"' | '\\')) {
                Some((_, next)) => out.push(next),
                None => out.push(c),
            },
            _ => out.push(c),
        }
    }
    None
}

/// Writes a value so that [`pairs`] reads it again.
pub(crate) fn quote(value: &str) -> String {
    if !value.is_empty() && !value.contains([' ', '"', '\\']) {
        return value.to_owned();
    }
    format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Splits `1=A 2=K` into the numbers of the symbol's pins and the names of the model's.
pub(crate) fn pins(text: &str) -> Result<Vec<(&str, &str)>, String> {
    let pair = |word| {
        let (number, name) = str::split_once(word, '=').unwrap_or_default();
        match number.is_empty() || name.is_empty() {
            true => Err(format!("expected `pin=name` at `{word}`")),
            false => Ok((number, name)),
        }
    };
    text.split_whitespace().map(pair).collect()
}

impl Model {
    /// Connects the pins as `Sim.Pins` says.
    pub fn read_pins(&mut self, text: &str) -> Result<(), String> {
        pins(text)?.into_iter().try_for_each(|(number, name)| self.connect(name, number))
    }

    /// Sets the parameters as `Sim.Params` says, and the main one from the value of the part if
    /// it is not among them.
    pub fn read_params(&mut self, params: &str, value: &str) -> Result<(), String> {
        let mut has_main = !self.kind.has_main_value() || self.opaque;
        for (name, value) in pairs(params)? {
            self.set_named(name, &value)?;
            has_main |= self.find(name) == Some(0);
        }
        let value = value.trim();
        if has_main || matches!(value, "R" | "C" | "L" | "V" | "I") {
            return Ok(());
        }
        if !value.is_empty() && number(value).is_none() {
            return Err(format!("`{value}` is no value"));
        }
        if !value.is_empty() {
            self.set(0, value);
        }
        Ok(())
    }

    /// Puts text for the netlist into a model of the kind that takes it.
    pub(crate) fn of_text(text: &str) -> Model {
        let mut model = Model::new(crate::kind::Kind::text());
        debug_assert_eq!(model.kind.family, Family::Text);
        // The only parameters are the letter, the text and a library.
        let _ = model.set_named("model", text);
        model
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_params() {
        let all = pairs(r#"is=1p  rs = 2 thermal  text="a \"b\" \\ c" off"#).unwrap();
        let text = |s: &str| s.to_owned();
        let wanted = [
            ("is", text("1p")),
            ("rs", text("2")),
            ("thermal", text("1")),
            ("text", text(r#"a "b" \ c"#)),
            ("off", text("1")),
        ];
        assert_eq!(all, wanted);
        assert!(pairs("1k").is_err());
        assert!(pairs("a b=1").is_err());
        assert_eq!(quote(r#"a "b""#), r#""a \"b\"""#);
    }

    #[test]
    fn reads_pins() {
        assert_eq!(pins("1=A 2=K").unwrap(), [("1", "A"), ("2", "K")]);
        assert!(pins("1 2").is_err());
    }
}
