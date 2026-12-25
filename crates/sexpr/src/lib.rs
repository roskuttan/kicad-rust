//! Lossless reader and writer for the s-expression files KiCad uses.
//!
//! A [`Doc`] keeps every token exactly as it was written, including the ones this program does
//! not know yet, so a file from a newer KiCad survives an edit. Nodes live in one flat array and
//! point into one text buffer, which keeps parsing close to the speed of reading the bytes.

pub mod markup;
mod parse;
mod string;
mod write;

pub use parse::{Error, ErrorKind};
pub use string::{escape, unescape};
pub use write::Style;

use std::borrow::Cow;

/// Index of a node inside its [`Doc`].
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct NodeId(u32);

impl NodeId {
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

const NONE: u32 = u32::MAX;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// `( ... )`
    List,
    /// An unquoted token.
    Atom,
    /// A quoted token. Its raw text excludes the quotes and keeps the escapes.
    Str,
}

#[derive(Clone, Copy, Debug)]
struct Node {
    start: u32,
    end: u32,
    first: u32,
    next: u32,
    kind: Kind,
}

/// A parsed file.
#[derive(Clone, Debug)]
pub struct Doc {
    /// The source, followed by the text of every token added since.
    text: String,
    nodes: Vec<Node>,
    root: NodeId,
    /// `#` lines before the first list, without their line ends.
    comments: Vec<String>,
    trailing: Option<Error>,
}

impl Doc {
    pub fn parse(text: impl Into<String>) -> Result<Doc, Error> {
        parse::parse(text.into(), false).map(|(doc, _)| doc)
    }

    /// Reads a file that holds several lists one after another, such as a design rule file.
    pub fn parse_many(text: impl Into<String>) -> Result<(Doc, Vec<NodeId>), Error> {
        parse::parse(text.into(), true)
    }

    /// Where ignored text starts, if the file goes on after its list ended.
    pub fn trailing_text(&self) -> Option<Error> {
        self.trailing
    }

    pub fn root(&self) -> NodeId {
        self.root
    }

    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    pub fn comments(&self) -> &[String] {
        &self.comments
    }

    /// Text in KiCad's own layout, byte for byte what KiCad writes for the same tokens.
    pub fn write(&self, style: Style) -> String {
        write::write(self, style)
    }

    pub fn kind(&self, id: NodeId) -> Kind {
        self.nodes[id.index()].kind
    }

    /// The token as written: escapes are kept and quotes are not included. Empty for a list.
    pub fn raw(&self, id: NodeId) -> &str {
        let n = &self.nodes[id.index()];
        match n.kind {
            Kind::List => "",
            _ => &self.text[n.start as usize..n.end as usize],
        }
    }

    /// The token's value with escapes resolved.
    pub fn text(&self, id: NodeId) -> Cow<'_, str> {
        match self.kind(id) {
            Kind::Str => unescape(self.raw(id)),
            _ => Cow::Borrowed(self.raw(id)),
        }
    }

    /// Byte offset in the source where the node starts, for error messages.
    pub fn offset(&self, id: NodeId) -> usize {
        self.nodes[id.index()].start as usize
    }

    pub fn children(&self, id: NodeId) -> Children<'_> {
        Children { doc: self, next: self.nodes[id.index()].first }
    }

    /// The first token of a list, if it is a plain word: `pad` for `(pad "1" ...)`.
    pub fn head(&self, id: NodeId) -> Option<&str> {
        let first = self.nodes[id.index()].first;
        (first != NONE && self.nodes[first as usize].kind == Kind::Atom)
            .then(|| self.raw(NodeId(first)))
    }

    /// Everything in a list after its head.
    pub fn args(&self, id: NodeId) -> Children<'_> {
        let mut c = self.children(id);
        c.next();
        c
    }

    pub fn arg(&self, id: NodeId, index: usize) -> Option<NodeId> {
        self.args(id).nth(index)
    }

    /// The first direct child list with this head.
    pub fn find(&self, id: NodeId, head: &str) -> Option<NodeId> {
        self.children(id).find(|&c| self.head(c) == Some(head))
    }

    pub fn find_all<'a>(&'a self, id: NodeId, head: &'a str) -> impl Iterator<Item = NodeId> + 'a {
        self.children(id).filter(move |&c| self.head(c) == Some(head))
    }

    // ---- editing -------------------------------------------------------------------------

    fn push_text(&mut self, s: &str) -> (u32, u32) {
        let start = self.text.len();
        self.text.push_str(s);
        assert!(self.text.len() < NONE as usize, "document text exceeds 4 GiB");
        (start as u32, self.text.len() as u32)
    }

    fn push_node(&mut self, start: u32, end: u32, kind: Kind) -> NodeId {
        let id = NodeId(self.nodes.len() as u32);
        self.nodes.push(Node { start, end, first: NONE, next: NONE, kind });
        id
    }

    /// Makes a detached unquoted token. Panics if `s` could not be read back as one token.
    pub fn new_atom(&mut self, s: &str) -> NodeId {
        assert!(string::is_atom(s), "{s:?} is not a valid unquoted token");
        let (a, b) = self.push_text(s);
        self.push_node(a, b, Kind::Atom)
    }

    /// Makes a detached quoted token from its value.
    pub fn new_str(&mut self, value: &str) -> NodeId {
        let (a, b) = self.push_text(&escape(value));
        self.push_node(a, b, Kind::Str)
    }

    /// Makes a detached list from detached nodes.
    pub fn new_list(&mut self, children: &[NodeId]) -> NodeId {
        let at = self.text.len() as u32;
        let id = self.push_node(at, at, Kind::List);
        let mut prev = None;
        for &c in children {
            self.nodes[c.index()].next = NONE;
            match prev {
                None => self.nodes[id.index()].first = c.0,
                Some(p) => self.link(p, c),
            }
            prev = Some(c);
        }
        id
    }

    /// Parses `src` as one list and adds it to this document as a detached node.
    pub fn new_from_text(&mut self, src: &str) -> Result<NodeId, Error> {
        let other = Doc::parse(src)?;
        Ok(self.import(&other, other.root))
    }

    /// Copies a node of another document into this one as a detached node.
    pub fn import(&mut self, other: &Doc, id: NodeId) -> NodeId {
        // Children are copied depth first with an explicit stack: files can nest arbitrarily deep.
        let copy = |doc: &mut Doc, src: NodeId| {
            let kind = other.kind(src);
            let (a, b) = doc.push_text(other.raw(src));
            doc.push_node(a, b, kind)
        };
        let root = copy(self, id);
        let mut stack = vec![(id, root)];
        while let Some((from, to)) = stack.pop() {
            let mut prev = None;
            for c in other.children(from) {
                let new = copy(self, c);
                match prev {
                    None => self.nodes[to.index()].first = new.0,
                    Some(p) => self.link(p, new),
                }
                prev = Some(new);
                if other.kind(c) == Kind::List {
                    stack.push((c, new));
                }
            }
        }
        root
    }

    fn link(&mut self, prev: NodeId, next: NodeId) {
        self.nodes[prev.index()].next = next.0;
    }

    /// Replaces a token's value in place. The node keeps its place in the tree.
    pub fn set_atom(&mut self, id: NodeId, s: &str) {
        assert!(string::is_atom(s), "{s:?} is not a valid unquoted token");
        assert!(self.kind(id) != Kind::List, "cannot turn a list into a token");
        let (a, b) = self.push_text(s);
        let n = &mut self.nodes[id.index()];
        (n.start, n.end, n.kind) = (a, b, Kind::Atom);
    }

    pub fn set_str(&mut self, id: NodeId, value: &str) {
        assert!(self.kind(id) != Kind::List, "cannot turn a list into a token");
        let (a, b) = self.push_text(&escape(value));
        let n = &mut self.nodes[id.index()];
        (n.start, n.end, n.kind) = (a, b, Kind::Str);
    }

    pub fn append(&mut self, list: NodeId, child: NodeId) {
        match self.children(list).last() {
            Some(last) => self.insert_after(last, child),
            None => {
                self.nodes[child.index()].next = NONE;
                self.nodes[list.index()].first = child.0;
            }
        }
    }

    /// Puts a detached node right after `sibling`.
    pub fn insert_after(&mut self, sibling: NodeId, child: NodeId) {
        self.nodes[child.index()].next = self.nodes[sibling.index()].next;
        self.link(sibling, child);
    }

    /// Takes `child` out of `list`. Returns false if it is not a direct child.
    pub fn remove(&mut self, list: NodeId, child: NodeId) -> bool {
        let next = self.nodes[child.index()].next;
        if self.nodes[list.index()].first == child.0 {
            self.nodes[list.index()].first = next;
        } else {
            let Some(prev) =
                self.children(list).find(|p| self.nodes[p.index()].next == child.0)
            else {
                return false;
            };
            self.nodes[prev.index()].next = next;
        }
        self.nodes[child.index()].next = NONE;
        true
    }

    /// True if both files hold the same tokens, whatever their layout.
    pub fn same_tokens(&self, other: &Doc) -> bool {
        self.first_difference(other).is_none()
    }

    /// The first pair of nodes that differ. A side is `None` where its list ended early.
    pub fn first_difference(&self, other: &Doc) -> Option<(Option<NodeId>, Option<NodeId>)> {
        let mut stack = vec![(self.root, other.root)];
        while let Some((a, b)) = stack.pop() {
            if self.kind(a) != other.kind(b) || self.raw(a) != other.raw(b) {
                return Some((Some(a), Some(b)));
            }
            let (mut ca, mut cb) = (self.children(a), other.children(b));
            loop {
                match (ca.next(), cb.next()) {
                    (None, None) => break,
                    (Some(x), Some(y)) => stack.push((x, y)),
                    (x, y) => return Some((x, y)),
                }
            }
        }
        None
    }
}

#[derive(Clone)]
pub struct Children<'a> {
    doc: &'a Doc,
    next: u32,
}

impl Iterator for Children<'_> {
    type Item = NodeId;

    #[inline]
    fn next(&mut self) -> Option<NodeId> {
        if self.next == NONE {
            return None;
        }
        let id = NodeId(self.next);
        self.next = self.doc.nodes[id.index()].next;
        Some(id)
    }
}
