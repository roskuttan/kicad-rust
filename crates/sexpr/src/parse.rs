use crate::string::is_space;
use crate::{Doc, Kind, NONE, Node, NodeId};
use std::fmt;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ErrorKind {
    Empty,
    TooLarge,
    ExpectedList,
    UnterminatedString,
    UnclosedList,
    TrailingText,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Error {
    pub kind: ErrorKind,
    /// Both count from 1.
    pub line: usize,
    pub column: usize,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let what = match self.kind {
            ErrorKind::Empty => "the file is empty",
            ErrorKind::TooLarge => "the file is larger than 4 GiB",
            ErrorKind::ExpectedList => "expected '('",
            ErrorKind::UnterminatedString => "this quoted text never ends",
            ErrorKind::UnclosedList => "this '(' is never closed",
            ErrorKind::TrailingText => "there is text after the end of the file's list",
        };
        write!(f, "line {}, column {}: {what}", self.line, self.column)
    }
}

impl std::error::Error for Error {}

fn error(kind: ErrorKind, src: &[u8], at: usize) -> Error {
    let before = &src[..at.min(src.len())];
    let line_start = memchr::memrchr(b'\n', before).map_or(0, |p| p + 1);
    Error {
        kind,
        line: memchr::memchr_iter(b'\n', before).count() + 1,
        column: before.len() - line_start + 1,
    }
}

/// 1 where an unquoted token ends.
static ENDS_ATOM: [bool; 256] = {
    let mut t = [false; 256];
    t[b' ' as usize] = true;
    t[b'\n' as usize] = true;
    t[b'\r' as usize] = true;
    t[b'\t' as usize] = true;
    t[0] = true;
    t[b'(' as usize] = true;
    t[b')' as usize] = true;
    t
};

/// With `many`, reads every top-level list. Otherwise reads the first one and ignores what follows,
/// as KiCad does.
pub(crate) fn parse(text: String, many: bool) -> Result<(Doc, Vec<NodeId>), Error> {
    let src = text.as_bytes();
    if src.len() >= NONE as usize {
        return Err(Error { kind: ErrorKind::TooLarge, line: 1, column: 1 });
    }

    // KiCad files average about 7 bytes per node.
    let mut nodes: Vec<Node> = Vec::with_capacity(src.len() / 6 + 4);
    let mut comments = Vec::new();
    // Open lists: (list, its last child so far).
    let mut open: Vec<(u32, u32)> = Vec::with_capacity(32);
    let mut roots: Vec<NodeId> = Vec::new();
    let mut trailing = None;
    let mut line_start = true;
    let mut i = if src.starts_with(b"\xef\xbb\xbf") { 3 } else { 0 };

    while i < src.len() {
        let b = src[i];
        if is_space(b) {
            line_start |= b == b'\n';
            i += 1;
            continue;
        }
        // KiCad treats a line whose first character is '#' as a comment, at any depth.
        if b == b'#' && line_start {
            let end = memchr::memchr(b'\n', &src[i..]).map_or(src.len(), |n| i + n);
            if open.is_empty() && roots.is_empty() {
                comments.push(text[i..end].trim_end_matches('\r').to_owned());
            }
            i = end;
            continue;
        }
        line_start = false;

        if open.is_empty() {
            if !roots.is_empty() && !many {
                trailing = Some(i);
                break;
            }
            if b != b'(' {
                return Err(error(ErrorKind::ExpectedList, src, i));
            }
        }
        if b == b')' {
            // Checked above: a list is open here.
            let Some((list, _)) = open.pop() else { break };
            i += 1;
            nodes[list as usize].end = i as u32;
            continue;
        }

        let id = nodes.len() as u32;
        match open.last_mut() {
            Some((list, last)) => {
                if *last == NONE {
                    nodes[*list as usize].first = id;
                } else {
                    nodes[*last as usize].next = id;
                }
                *last = id;
            }
            None => roots.push(NodeId(id)),
        }

        // Some versions of KiCad forgot the bracket before this one, and read it all the same.
        let bare = b == b'f'
            && src[i..].starts_with(b"filter_ratio ")
            && open.last().is_some_and(|&(list, _)| nodes[list as usize].first != id);

        let (start, end, kind);
        match b {
            _ if bare => {
                (start, end, kind) = (i, i, Kind::List);
                open.push((id, NONE));
            }
            b'(' => {
                (start, end, kind) = (i, i, Kind::List);
                open.push((id, NONE));
                i += 1;
            }
            b'"' => {
                let mut j = i + 1;
                loop {
                    match memchr::memchr2(b'"', b'\\', &src[j.min(src.len())..]) {
                        None => return Err(error(ErrorKind::UnterminatedString, src, i)),
                        Some(n) if src[j + n] == b'\\' => j += n + 2,
                        Some(n) => {
                            j += n;
                            break;
                        }
                    }
                }
                (start, end, kind) = (i + 1, j, Kind::Str);
                i = j + 1;
            }
            _ => {
                let mut j = i + 1;
                while j < src.len() && !ENDS_ATOM[src[j] as usize] {
                    j += 1;
                }
                (start, end, kind) = (i, j, Kind::Atom);
                i = j;
            }
        }
        nodes.push(Node { start: start as u32, end: end as u32, first: NONE, next: NONE, kind });
    }

    if let Some(&(list, _)) = open.last() {
        return Err(error(ErrorKind::UnclosedList, src, nodes[list as usize].start as usize));
    }
    let Some(&root) = roots.first() else {
        return Err(error(ErrorKind::Empty, src, 0));
    };
    let trailing = trailing.map(|at| error(ErrorKind::TrailingText, src, at));
    Ok((Doc { text, nodes, root, comments, trailing, log: None }, roots))
}
