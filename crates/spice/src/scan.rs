//! Splits a statement into words and `name=value` pairs.

use crate::expr::Expr;
use crate::number;

/// A word or an expression from a statement.
#[derive(Clone, Debug)]
pub(crate) struct Value {
    /// As written, without quotes.
    pub text: String,
    /// The same read as an expression, or why it is none.
    pub expr: Result<Expr, String>,
    /// Further values of a list, such as `ic=1,2`.
    pub more: Vec<Value>,
}

/// A word of a statement, with a name when written as `name=value`.
#[derive(Clone, Debug)]
pub(crate) struct Item {
    pub name: Option<String>,
    pub value: Value,
}

impl Value {
    fn word(text: &str) -> Value {
        let expr =
            Expr::parse(text).or_else(|error| number::word(text).map(Expr::Number).ok_or(error));
        Value { text: text.to_string(), expr, more: Vec::new() }
    }

    fn quoted(text: &str) -> Value {
        let expr = Ok(Expr::Text(text.to_string()));
        Value { text: text.to_string(), expr, more: Vec::new() }
    }

    /// All values of a list, the first one included.
    pub fn all(&self) -> impl Iterator<Item = &Value> {
        std::iter::once(self).chain(&self.more)
    }
}

/// Reads the words of a statement. Parentheses and commas separate words, as spaces do.
pub(crate) fn scan(text: &str) -> Vec<Item> {
    let mut scanner = Scanner { text, at: 0 };
    let mut items = Vec::new();
    while let Some(item) = scanner.item() {
        items.push(item);
    }
    items
}

struct Scanner<'a> {
    text: &'a str,
    at: usize,
}

fn separates(c: char) -> bool {
    c.is_whitespace() || matches!(c, ',' | '(' | ')' | '=')
}

impl<'a> Scanner<'a> {
    /// The text ahead, from the next character that is not to be skipped.
    fn skip(&mut self, skip: impl Fn(char) -> bool) -> &'a str {
        let rest = self.text[self.at..].trim_start_matches(skip);
        self.at = self.text.len() - rest.len();
        rest
    }

    fn item(&mut self) -> Option<Item> {
        let rest = self.skip(separates);
        let first = rest.chars().next()?;
        if matches!(first, '{' | '\'' | '"') {
            return Some(Item { name: None, value: self.value() });
        }
        let word = self.word();
        let next = self.text[self.at..].trim_start();
        if !next.starts_with('=') || next.starts_with("==") {
            return Some(Item { name: None, value: Value::word(word) });
        }
        self.at = self.text.len() - next.len() + 1;
        self.skip(char::is_whitespace);
        // Tolerances of PSpice, such as `dev=5%`, are no expressions.
        let value =
            if matches!(word, "dev" | "lot") { Value::word(self.word()) } else { self.list() };
        let name = word.strip_prefix("params:").unwrap_or(word);
        Some(Item { name: Some(name.to_string()), value })
    }

    fn word(&mut self) -> &'a str {
        let rest = &self.text[self.at..];
        let ends = |c: char| separates(c) || matches!(c, '{' | '\'' | '"');
        let end = rest.find(ends).unwrap_or(rest.len());
        self.at += end;
        &rest[..end]
    }

    /// The values after an equals sign.
    fn list(&mut self) -> Value {
        if self.text[self.at..].starts_with('[') {
            self.at += 1;
            let rest = &self.text[self.at..];
            let end = rest.find(']').unwrap_or(rest.len());
            self.at = (self.at + end + 1).min(self.text.len());
            let mut values = scan(&rest[..end]).into_iter().map(|item| item.value);
            let mut first = values.next().unwrap_or_else(|| Value::word(""));
            first.more = values.collect();
            return first;
        }
        let mut first = self.value();
        loop {
            let ahead = self.text[self.at..].trim_start();
            let Some(ahead) = ahead.strip_prefix(',') else { break };
            let ahead = ahead.trim_start();
            if !ahead.starts_with(|c: char| c.is_ascii_digit() || "+-.{".contains(c)) {
                break;
            }
            self.at = self.text.len() - ahead.len();
            first.more.push(self.value());
        }
        first
    }

    fn value(&mut self) -> Value {
        let rest = &self.text[self.at..];
        if let Some(inner) = rest.strip_prefix('"') {
            let end = inner.find('"').unwrap_or(inner.len());
            self.at = (self.at + end + 2).min(self.text.len());
            return Value::quoted(&inner[..end]);
        }
        let from = self.at;
        let word = self.word();
        // The input of a table is followed by `=`, which compares nothing.
        let end = braces(rest);
        let after = rest[end..].trim_start();
        if end > 0 && after.starts_with('=') && !after.starts_with("==") {
            self.at = from + end;
            return Value::word(&rest[..end]);
        }
        match Expr::prefix(rest) {
            Ok((expr, end)) if end >= word.len() => {
                self.at = from + end;
                Value { text: rest[..end].to_string(), expr: Ok(expr), more: Vec::new() }
            }
            Ok(_) => Value::word(word),
            Err(error) if word.is_empty() => {
                // Leaves out a broken expression up to its closing brace.
                self.at = from + end;
                Value { text: rest[..end].to_string(), expr: Err(error), more: Vec::new() }
            }
            Err(_) => Value::word(word),
        }
    }
}

/// Where the expression ends that stands in braces or quotes at the start of a text. 0 if there
/// is none.
fn braces(text: &str) -> usize {
    if let Some(inner) = text.strip_prefix('\'') {
        return inner.find('\'').map_or(text.len(), |end| end + 2);
    }
    if !text.starts_with('{') {
        return 0;
    }
    let mut depth = 0;
    let mut chars = text.char_indices();
    let end = chars.find(|(_, c)| {
        depth += i32::from(*c == '{') - i32::from(*c == '}');
        depth == 0
    });
    end.map_or(text.len(), |(at, _)| at + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn show(text: &str) -> String {
        let value =
            |value: &Value| value.all().map(|v| v.text.as_str()).collect::<Vec<_>>().join("+");
        let item = |item: &Item| match &item.name {
            Some(name) => format!("{name}={}", value(&item.value)),
            None => value(&item.value),
        };
        scan(text).iter().map(item).collect::<Vec<_>>().join("|")
    }

    #[test]
    fn inputs_of_tables() {
        let items = scan("a b table {(v(c+,d-))*{k}} = (0, 1) (2, 3)");
        assert!(items[3].value.expr.is_ok() && items.len() == 8);
    }

    #[test]
    fn words() {
        for (text, words) in [
            ("a b 10k tc = 1, 2 m=3", "a|b|10k|tc=1+2|m=3"),
            ("a 0 pulse( 0 {v*2} 0,1n )", "a|0|pulse|0|{v*2}|0|1n"),
            ("a 0 v=v(x, y) * 2 + 1 tc1=5", "a|0|v=v(x, y) * 2 + 1|tc1=5"),
            ("a b value {v(c)}", "a|b|value|{v(c)}"),
            ("a b table {v(c)} = (0,1) (2,3)", "a|b|table|{v(c)}|0|1|2|3"),
            ("m1 npn(is=1n dev=5% bf = 100 mfg=a_b)", "m1|npn|is=1n|dev=5%|bf=100|mfg=a_b"),
            ("x_array=[0 1 2] file=\"A b.txt\" on", "x_array=0+1+2|file=A b.txt|on"),
            ("net-1 params: a='b + 1' c=1n4148", "net-1|params:|a='b + 1'|c=1n4148"),
            ("r={1+} l=5", "r={1+}|l=5"),
        ] {
            assert_eq!(show(text), words, "{text}");
        }
    }
}
