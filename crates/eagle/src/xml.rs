//! Just enough of XML for the files of Eagle. Small mistakes in a file are passed over, because
//! Eagle itself reads files that others wrote by hand or with scripts.

/// An element with what is in it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Node {
    pub name: String,
    pub attributes: Vec<(String, String)>,
    pub children: Vec<Node>,
    /// All letters directly in it.
    pub text: String,
}

impl Node {
    pub fn new(name: &str) -> Node {
        Node { name: name.to_owned(), ..Node::default() }
    }

    /// The same with one more attribute.
    pub fn with(mut self, name: &str, value: impl ToString) -> Node {
        self.attributes.push((name.to_owned(), value.to_string()));
        self
    }

    /// The outermost element. `None` if there is none.
    pub fn parse(data: &[u8]) -> Option<Node> {
        let text = decode(data);
        let mut rest = text.as_str();
        // The first one is a place for the outermost element.
        let mut open = vec![Node::default()];
        while let Some(start) = rest.find('<') {
            let top = open.last_mut()?;
            if start > 0 {
                unescape(&rest[..start], &mut top.text);
            }
            rest = &rest[start..];
            if let Some(after) = rest.strip_prefix("<!--") {
                rest = after.split_once("-->").map_or("", |(_, r)| r);
            } else if let Some(after) = rest.strip_prefix("<![CDATA[") {
                let (inside, after) = after.split_once("]]>").unwrap_or((after, ""));
                top.text += inside;
                rest = after;
            } else if rest.starts_with("<!") || rest.starts_with("<?") {
                rest = rest.split_once('>').map_or("", |(_, r)| r);
            } else if let Some(after) = rest.strip_prefix("</") {
                let (name, after) = after.split_once('>').unwrap_or((after, ""));
                rest = after;
                // One that was never opened means nothing, and one that was closes all in it.
                if let Some(at) = open.iter().rposition(|n| n.name == name.trim())
                    && at > 0
                {
                    close(&mut open, at);
                }
            } else {
                // The file may end in the middle.
                let Some(end) = tag_end(rest) else { break };
                let (tag, after) = (&rest[1..end], &rest[end + 1..]);
                rest = after;
                let (tag, empty) = match tag.strip_suffix('/') {
                    Some(tag) => (tag, true),
                    None => (tag, false),
                };
                open.push(read_tag(tag));
                if empty {
                    let at = open.len() - 1;
                    close(&mut open, at);
                }
            }
        }
        close(&mut open, 1);
        open.pop()?.children.into_iter().next()
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.attributes.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }

    /// The same, where one that is missing is empty.
    pub fn str(&self, name: &str) -> &str {
        self.get(name).unwrap_or_default()
    }

    pub fn child(&self, name: &str) -> Option<&Node> {
        self.children.iter().find(|n| n.name == name)
    }

    pub fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Node> {
        self.children.iter().filter(move |n| n.name == name)
    }

    /// The elements of a list, such as each `sheet` in `sheets`.
    pub fn list<'a>(&'a self, list: &'a str, name: &'a str) -> impl Iterator<Item = &'a Node> {
        self.all(list).flat_map(move |l| l.all(name))
    }
}

/// Puts the elements from `at` on into those they are in.
fn close(open: &mut Vec<Node>, at: usize) {
    while open.len() > at.max(1) {
        let (Some(done), Some(top)) = (open.pop(), open.last_mut()) else { return };
        top.children.push(done);
    }
}

/// Where the tag at the start of `s` ends. Values may have a `>` in them.
fn tag_end(s: &str) -> Option<usize> {
    let mut quote = None;
    for (i, b) in s.bytes().enumerate() {
        match (quote, b) {
            (None, b'>') => return Some(i),
            (None, b'"' | b'\'') => quote = Some(b),
            (Some(q), b) if q == b => quote = None,
            _ => {}
        }
    }
    None
}

fn read_tag(tag: &str) -> Node {
    let space = tag.find(|c: char| c.is_whitespace()).unwrap_or(tag.len());
    let mut node = Node { name: tag[..space].to_owned(), ..Node::default() };
    let mut rest = &tag[space..];
    while let Some((name, after)) = rest.split_once('=') {
        let after = after.trim_start();
        let Some(quote) = after.chars().next().filter(|c| matches!(c, '"' | '\'')) else { break };
        let (value, after) = after[1..].split_once(quote).unwrap_or((&after[1..], ""));
        let mut text = String::new();
        unescape(value, &mut text);
        node.attributes.push((name.trim().to_owned(), text));
        rest = after;
    }
    node
}

fn unescape(mut s: &str, out: &mut String) {
    while let Some(start) = s.find('&') {
        out.push_str(&s[..start]);
        s = &s[start..];
        let end = s.bytes().take(12).position(|b| b == b';');
        let known = end.and_then(|end| character(&s[1..end]));
        match (known, end) {
            (Some(c), Some(end)) => {
                out.push(c);
                s = &s[end + 1..];
            }
            _ => {
                out.push('&');
                s = &s[1..];
            }
        }
    }
    out.push_str(s);
}

fn character(name: &str) -> Option<char> {
    Some(match name {
        "lt" => '<',
        "gt" => '>',
        "amp" => '&',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{a0}',
        _ => {
            let number = name.strip_prefix('#')?;
            let code = match number.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => number.parse().ok()?,
            };
            char::from_u32(code)?
        }
    })
}

/// Files are in UTF-8. Those that are not are taken for the usual letters of western Windows.
fn decode(data: &[u8]) -> String {
    let data = data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(data);
    let wide = |pair: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = data[2..].as_chunks().0.iter().map(|b| pair(*b)).collect();
        String::from_utf16_lossy(&units)
    };
    match data {
        [0xff, 0xfe, ..] => wide(u16::from_le_bytes),
        [0xfe, 0xff, ..] => wide(u16::from_be_bytes),
        _ => match std::str::from_utf8(data) {
            Ok(s) => s.to_owned(),
            Err(_) => data.iter().map(|b| *b as char).collect(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file() {
        let n = Node::parse(
            b"<?xml version=\"1.0\"?>\n<!DOCTYPE eagle SYSTEM \"eagle.dtd\">\n<eagle version=\"9.6.2\">\
              <!-- <a> --><drawing a='1 > 0' b=\"&lt;&#956;&amp;c;&quot;\"><text x=\"1\">A &gt; B</text>\
              <empty/><![CDATA[<raw>]]></drawing></eagle>\n",
        )
        .unwrap();
        assert_eq!((n.name.as_str(), n.get("version")), ("eagle", Some("9.6.2")));
        let d = n.child("drawing").unwrap();
        assert_eq!((d.get("a"), d.get("b")), (Some("1 > 0"), Some("<\u{3bc}&c;\"")));
        assert_eq!((d.child("text").unwrap().text.as_str(), d.text.as_str()), ("A > B", "<raw>"));
        assert_eq!((d.children.len(), n.list("drawing", "empty").count()), (2, 1));
    }

    #[test]
    fn damaged_files() {
        let n = Node::parse(b"<a><b x=\"1\"><c></b><d y='\xe4'></x></a>").unwrap();
        assert_eq!(n.children.len(), 2);
        assert_eq!(n.children[1].get("y"), Some("\u{e4}"));
        assert!(Node::parse(b"").is_none());
        assert!(Node::parse(b"<a").is_none());
        assert_eq!(Node::parse(b"<a><b>").unwrap().children.len(), 1);
    }
}
