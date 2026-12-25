//! Checks the tree writer against a character-by-character transcription of KiCad's
//! `KICAD_FORMAT::Prettify` (common/io/kicad/kicad_io_utils.cpp).
//!
//! Set `KICAD_SOURCE` to a KiCad checkout to run it over all of KiCad's sample files.

use ecad_sexpr::{Doc, Style};

fn prettify(src: &str, style: Style) -> String {
    let s = src.as_bytes();
    let space = |c: u8| matches!(c, b' ' | b'\t' | b'\n' | b'\r');
    let word = |i: usize| -> &str {
        let n = s[i + 1..]
            .iter()
            .take_while(|c| c.is_ascii_alphabetic())
            .count();
        &src[i + 1..i + 1 + n]
    };
    let mut out: Vec<u8> = Vec::with_capacity(s.len());
    let (mut depth, mut lib_depth, mut short_depth) = (0usize, 0usize, 0usize);
    let (mut column, mut backslashes) = (0usize, 0usize);
    let mut last = 0u8;
    let (mut quote, mut spaced, mut multi) = (false, false, false);
    let (mut xy, mut short, mut row) = (false, false, false);
    let mut i = 0;
    // The original looks ahead from every character. Remembering the answer keeps this linear.
    let mut ahead = 0;
    while i < s.len() {
        if depth == 0 && s[i] == b'#' && (out.is_empty() || out.ends_with(b"\n")) {
            let end = src[i..].find('\n').map_or(s.len(), |n| i + n);
            out.extend_from_slice(&s[i..end]);
            out.push(b'\n');
            i = end + 1;
            continue;
        }
        if ahead < i || !space(s[i]) {
            ahead = i;
        }
        while ahead < s.len() && space(s[ahead]) {
            ahead += 1;
        }
        let next = s.get(ahead).copied().unwrap_or(0);
        let c = s[i];
        if space(c) && !quote {
            if !spaced && depth > 0 && last != b'(' && next != b')' && next != b'(' {
                if xy || column < 72 {
                    out.push(b' ');
                    column += 1;
                } else if short || row {
                    out.push(b' ');
                } else {
                    out.push(b'\n');
                    out.resize(out.len() + depth, b'\t');
                    column = depth;
                    multi = true;
                }
                spaced = true;
            }
        } else {
            spaced = false;
            if c == b'(' && !quote {
                let is_xy = s[i + 1..].starts_with(b"xy ");
                let is_short = style == Style::CompactText
                    && [
                        "font", "stroke", "fill", "teardrop", "offset", "rotate", "scale",
                    ]
                    .contains(&word(i));
                let is_lib = style == Style::LibraryTable && word(i) == "lib";
                if out.is_empty() || out.ends_with(b"\n") {
                    out.push(b'(');
                    column += 1;
                } else if (xy && is_xy && column < 99) || short || row {
                    out.extend_from_slice(b" (");
                    column += 2;
                } else {
                    out.push(b'\n');
                    out.resize(out.len() + depth, b'\t');
                    out.push(b'(');
                    column = depth + 1;
                }
                xy = is_xy;
                if is_short {
                    short = true;
                    short_depth = depth;
                } else if is_lib {
                    row = true;
                    lib_depth = depth;
                }
                depth += 1;
            } else if c == b')' && !quote {
                depth = depth.saturating_sub(1);
                if short {
                    out.push(b')');
                    column += 1;
                } else if row && depth == lib_depth {
                    out.push(b')');
                    row = false;
                } else if last == b')' || multi {
                    out.push(b'\n');
                    out.resize(out.len() + depth, b'\t');
                    out.push(b')');
                    column = depth + 1;
                    multi = false;
                } else {
                    out.push(b')');
                    column += 1;
                }
                if short_depth == depth {
                    short = false;
                    short_depth = 0;
                }
            } else {
                if c == b'\\' {
                    backslashes += 1;
                } else if c == b'"' && backslashes & 1 == 0 {
                    quote = !quote;
                }
                if c != b'\\' {
                    backslashes = 0;
                }
                out.push(c);
                column += 1;
            }
            last = c;
        }
        i += 1;
    }
    out.push(b'\n');
    String::from_utf8(out).unwrap()
}

/// The tokens on one line with single spaces, which is how KiCad's own writer hands them over.
fn flat(doc: &Doc) -> String {
    fn put(doc: &Doc, id: ecad_sexpr::NodeId, out: &mut String) {
        match doc.kind(id) {
            ecad_sexpr::Kind::List => {
                out.push('(');
                for (i, c) in doc.children(id).enumerate() {
                    if i > 0 {
                        out.push(' ');
                    }
                    put(doc, c, out);
                }
                out.push(')');
            }
            ecad_sexpr::Kind::Atom => out.push_str(doc.raw(id)),
            ecad_sexpr::Kind::Str => {
                out.push('"');
                out.push_str(doc.raw(id));
                out.push('"');
            }
        }
    }
    let mut out = String::new();
    put(doc, doc.root(), &mut out);
    out
}

fn check(src: &str, name: &str) {
    let doc = Doc::parse(src).unwrap();
    let flat = flat(&doc);
    for style in [Style::Normal, Style::CompactText, Style::LibraryTable] {
        let ours = doc.write(style);
        let ours = &ours[doc.comments().iter().map(|c| c.len() + 1).sum::<usize>()..];
        assert!(
            ours == prettify(&flat, style),
            "{name}: {style:?} layout differs from KiCad's"
        );
    }
}

#[test]
fn layout_quirks() {
    let long = "word ".repeat(30);
    check(&format!("(a {long}(b {long}) c {long})"), "wrapping");
    check(
        &format!("(a (font {long}(size 1 1) {long}) d)"),
        "wrapping in a short form",
    );
    check(
        &format!("(pts {})", "(xy 100.123456 200.123456) ".repeat(40)),
        "points",
    );
    check("(xy 1 2)", "point at the root");
    check("(font (size 1))", "short form at the root");
    check(
        "(a (xy) (xy 1) (xy\"q\") (fonts 1) (font_x 2) ((b)) ())",
        "near misses",
    );
    check(
        "(sym_lib_table (version 7) (lib (name \"a\") (type \"b\")) (lib (name \"c\")))",
        "table",
    );
}

#[test]
fn every_kicad_sample_file() {
    let Ok(root) = std::env::var("KICAD_SOURCE") else {
        eprintln!("skipped: KICAD_SOURCE is not set");
        return;
    };
    let mut dirs = vec![std::path::PathBuf::from(root)];
    let mut count = 0;
    while let Some(dir) = dirs.pop() {
        for e in std::fs::read_dir(dir).unwrap().map(Result::unwrap) {
            let path = e.path();
            if e.file_type().unwrap().is_dir() {
                dirs.push(path);
                continue;
            }
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
            if ![
                "kicad_pcb",
                "kicad_sch",
                "kicad_mod",
                "kicad_sym",
                "kicad_wks",
            ]
            .contains(&ext)
            {
                continue;
            }
            let Ok(src) = std::fs::read_to_string(&path) else {
                continue;
            };
            if Doc::parse(src.as_str()).is_ok() {
                check(&src, &path.display().to_string());
                count += 1;
            }
        }
    }
    assert!(count > 0, "no sample files found");
    eprintln!("{count} files have KiCad's layout");
}
