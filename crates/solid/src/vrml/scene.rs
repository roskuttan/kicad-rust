//! The text of a VRML file as a tree of nodes. Versions 1 and 2 are close enough to share this.

use std::collections::HashMap;
use std::rc::Rc;

#[derive(Debug, Default)]
pub struct Node<'a> {
    pub kind: &'a str,
    pub fields: Vec<(&'a str, Value<'a>)>,
    /// Nodes that stand in this one without a name, as version 1 has them.
    pub children: Vec<Rc<Node<'a>>>,
}

#[derive(Debug)]
pub enum Value<'a> {
    Numbers(Vec<f32>),
    Nodes(Vec<Rc<Node<'a>>>),
    Word(&'a str),
}

impl<'a> Node<'a> {
    fn get(&self, name: &str) -> Option<&Value<'a>> {
        self.fields.iter().find(|f| f.0 == name).map(|f| &f.1)
    }

    pub fn numbers(&self, name: &str) -> &[f32] {
        if let Some(Value::Numbers(n)) = self.get(name) { n } else { &[] }
    }

    pub fn number(&self, name: &str) -> Option<f32> {
        self.numbers(name).first().copied()
    }

    pub fn vector(&self, name: &str) -> Option<[f32; 3]> {
        self.numbers(name).first_chunk().copied()
    }

    pub fn nodes(&self, name: &str) -> &[Rc<Node<'a>>] {
        if let Some(Value::Nodes(n)) = self.get(name) { n } else { &[] }
    }

    pub fn node(&self, name: &str) -> Option<&Rc<Node<'a>>> {
        self.nodes(name).first()
    }

    pub fn word(&self, name: &str) -> Option<&'a str> {
        if let Some(Value::Word(w)) = self.get(name) { Some(w) } else { None }
    }

    /// The value of a field that can be true or false.
    pub fn flag(&self, name: &str, usual: bool) -> bool {
        match self.word(name) {
            Some("TRUE") => true,
            Some("FALSE") => false,
            _ => usual,
        }
    }
}

/// Nodes in nodes, deeper than any sensible file has them.
const DEEPEST: u32 = 200;

pub fn parse(text: &str) -> Vec<Rc<Node<'_>>> {
    let mut p = Parser { rest: text, known: HashMap::new(), depth: 0 };
    let mut out = Vec::new();
    while let Some(word) = p.next() {
        out.extend(p.node(word));
    }
    out
}

struct Parser<'a> {
    rest: &'a str,
    /// Nodes with a name, to be used again.
    known: HashMap<&'a str, Rc<Node<'a>>>,
    depth: u32,
}

fn is_blank(c: u8) -> bool {
    c.is_ascii_whitespace() || c == b','
}

fn is_end(c: u8) -> bool {
    is_blank(c) || matches!(c, b'{' | b'}' | b'[' | b']' | b'"' | b'#')
}

impl<'a> Parser<'a> {
    fn skip(&mut self) {
        loop {
            let b = self.rest.as_bytes();
            let blanks = b.iter().position(|c| !is_blank(*c)).unwrap_or(b.len());
            self.rest = &self.rest[blanks..];
            if !self.rest.starts_with('#') {
                return;
            }
            self.rest = self.rest.find('\n').map_or("", |n| &self.rest[n..]);
        }
    }

    fn peek(&mut self) -> Option<&'a str> {
        self.skip();
        let b = self.rest.as_bytes();
        let end = match b.first()? {
            b'"' => {
                let mut at = 1;
                while at < b.len() && b[at] != b'"' {
                    at += if b[at] == b'\\' { 2 } else { 1 };
                }
                (at + 1).min(b.len())
            }
            c if is_end(*c) => 1,
            _ => b.iter().position(|c| is_end(*c)).unwrap_or(b.len()),
        };
        self.rest.get(..end)
    }

    fn next(&mut self) -> Option<&'a str> {
        let word = self.peek()?;
        self.rest = &self.rest[word.len()..];
        Some(word)
    }

    fn number(&mut self) -> Option<f32> {
        let word = self.peek()?;
        let first = word.as_bytes()[0];
        if !(first.is_ascii_digit() || matches!(first, b'-' | b'+' | b'.')) {
            return None;
        }
        let hex = word.strip_prefix("0x").or(word.strip_prefix("0X"));
        let value = match hex {
            Some(h) => u32::from_str_radix(h, 16).ok()? as f32,
            None => word.parse().ok()?,
        };
        self.rest = &self.rest[word.len()..];
        Some(value)
    }

    /// A node that begins with `word`, or one that has been named before.
    fn node(&mut self, word: &'a str) -> Option<Rc<Node<'a>>> {
        match word {
            "DEF" => {
                let name = self.next()?;
                let kind = self.next()?;
                let node = self.node(kind)?;
                self.known.insert(name, node.clone());
                Some(node)
            }
            "USE" => {
                let name = self.next()?;
                self.known.get(name).cloned()
            }
            // New kinds of nodes are not understood. Their descriptions are left out.
            "PROTO" | "EXTERNPROTO" => {
                self.next();
                self.leave_out();
                if self.peek() == Some("{") {
                    self.leave_out();
                }
                None
            }
            "ROUTE" => {
                for _ in 0..3 {
                    self.next();
                }
                None
            }
            _ if self.peek() == Some("{") => {
                self.next();
                Some(Rc::new(self.body(word)))
            }
            _ => None,
        }
    }

    /// Goes past a bracket and everything up to its end.
    fn leave_out(&mut self) {
        let mut open = 0;
        while let Some(word) = self.next() {
            match word {
                "{" | "[" => open += 1,
                "}" | "]" => open -= 1,
                _ => {}
            }
            if open <= 0 {
                return;
            }
        }
    }

    /// Up to and with the closing bracket.
    fn body(&mut self, kind: &'a str) -> Node<'a> {
        let mut out = Node { kind, ..Node::default() };
        self.depth += 1;
        while let Some(word) = self.next() {
            if word == "}" {
                break;
            }
            if self.depth > DEEPEST {
                // Leaves what is inside unread.
                if word == "{" {
                    self.rest = "";
                }
                continue;
            }
            let is_node = matches!(word, "DEF" | "USE" | "ROUTE" | "PROTO" | "EXTERNPROTO");
            if is_node || self.peek() == Some("{") {
                out.children.extend(self.node(word));
            } else if let Some(value) = self.value() {
                out.fields.push((word, value));
            }
        }
        self.depth -= 1;
        out
    }

    fn value(&mut self) -> Option<Value<'a>> {
        if self.peek()? == "[" {
            self.next();
            let mut numbers = Vec::new();
            let mut nodes = Vec::new();
            loop {
                while let Some(n) = self.number() {
                    numbers.push(n);
                }
                match self.next() {
                    None | Some("]") => break,
                    Some(word) => nodes.extend(self.node(word)),
                }
            }
            return Some(if nodes.is_empty() {
                Value::Numbers(numbers)
            } else {
                Value::Nodes(nodes)
            });
        }
        let mut numbers = Vec::new();
        while let Some(n) = self.number() {
            numbers.push(n);
        }
        if !numbers.is_empty() {
            return Some(Value::Numbers(numbers));
        }
        if self.peek()? == "}" {
            return None;
        }
        let word = self.next()?;
        if matches!(word, "DEF" | "USE") || self.peek() == Some("{") {
            return Some(Value::Nodes(self.node(word).into_iter().collect()));
        }
        Some(Value::Word(word))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_nodes() {
        let text = "#VRML V2.0 utf8\nPROTO X [ field SFColor c 1 0 0 ] { Group { } }\n\
            DEF A Transform { translation 1 2,3 # to the side\n children [ DEF B Shape { \
            appearance Appearance { material Material { diffuseColor 1 .5 0 } } solid FALSE }, \
            USE B ] }\nUSE A";
        let all = parse(text);
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].vector("translation"), Some([1.0, 2.0, 3.0]));
        let shapes = all[1].nodes("children");
        assert_eq!(shapes.len(), 2);
        assert!(!shapes[1].flag("solid", true));
        let look = shapes[0].node("appearance").unwrap().node("material").unwrap();
        assert_eq!(look.vector("diffuseColor"), Some([1.0, 0.5, 0.0]));
    }

    #[test]
    fn survives_nonsense() {
        for text in ["A {", "A { b [", "DEF", "USE x", "A { b \"", "PROTO", "]}{", "é { é é }"] {
            parse(text);
        }
        parse(&"A { b ".repeat(100_000));
        parse(&"A { ".repeat(100_000));
    }
}
