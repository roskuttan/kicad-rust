//! How the nets of a schematic are called in a netlist.

use ecad_schematic::unescape;
use ecad_text::markup::{Event, Kind, parse};

/// The name of a net for SPICE. It allows fewer characters, and knows ground as `0` and `gnd`.
pub(crate) fn node_name(net: &str) -> String {
    let last = |name: &str| name.rsplit('/').next().unwrap_or("").to_owned();
    // A slash can be part of a name, as in `I{slash}O`.
    let slash_in_name = unescape(&last(net)).contains('/');
    let mut out = String::new();
    for event in parse(&unescape(net)) {
        match event {
            Event::Text(text) => out.push_str(text),
            // Active low is another signal, but an index is only nicer to read.
            Event::Open(Kind::Overbar) => out.push('_'),
            Event::Open(_) | Event::Close => {}
        }
    }
    let out = out.replace(['%', '(', ')', ',', '[', ']', '<', '>', '~', ' '], "_");
    let local = last(&out);
    let is_ground = local == "0" || local.eq_ignore_ascii_case("gnd");
    if is_ground && !slash_in_name && !out.ends_with(&format!("//{local}")) {
        return local;
    }
    // Two slashes would start a comment.
    match out.strip_prefix("//") {
        Some(rest) => format!("/root/{rest}"),
        None => out,
    }
}

/// Puts nodes into a pattern such as `[? ?] ~?`, as code models need it: with groups, inverted
/// inputs and the kinds of ports. The result has one piece for each node.
pub(crate) fn fill(pattern: &str, nodes: &[String]) -> Result<Vec<String>, String> {
    let mut pieces: Vec<String> = Vec::new();
    let mut piece = String::new();
    let mut is_open = false;
    for c in pattern.chars() {
        match c {
            ' ' | '\t' | '\n' | '\r' | '(' | ')' => {}
            '?' => {
                let node = nodes.get(pieces.len()).map_or("", String::as_str);
                pieces.push(format!("{piece} {node} "));
                piece.clear();
            }
            '[' if !is_open => {
                is_open = true;
                piece.push(c);
            }
            ']' if is_open && piece.is_empty() => {
                is_open = false;
                pieces.last_mut().ok_or("a group without nodes")?.push(c);
            }
            '~' | '%' => piece.push(c),
            c if c.is_ascii_alphabetic() && piece.contains('%') => piece.push(c),
            _ => return Err(format!("`{c}` does not fit into the pattern `{pattern}`")),
        }
    }
    if is_open || !piece.is_empty() {
        return Err(format!("the pattern `{pattern}` ends too early"));
    }
    if pieces.len() != nodes.len() {
        let (some, all) = (pieces.len(), nodes.len());
        return Err(format!("the pattern `{pattern}` is for {some} nodes, but there are {all}"));
    }
    Ok(pieces)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_nodes() {
        for (net, node) in [
            ("GND", "GND"),
            ("/Power/GND", "GND"),
            ("/Power/0", "0"),
            ("/~{CLK}", "/_CLK"),
            ("V_{OUT}", "VOUT"),
            ("Net-(R1-Pad2)", "Net-_R1-Pad2_"),
            ("//foo", "/root/foo"),
            ("//gnd", "/root/gnd"),
            ("/a{slash}gnd", "/a/gnd"),
            ("/I{slash}O 1", "/I/O_1"),
        ] {
            assert_eq!(node_name(net), node, "{net}");
        }
    }

    #[test]
    fn fills_patterns() {
        let nodes = ["a", "b", "c"].map(String::from);
        assert_eq!(fill("[? ~?] %vd(?)", &nodes).unwrap(), ["[ a ", "~ b ]", "%vd c "]);
        for wrong in ["? ?", "[? ? ?", "? ? ? ~", "? ! ?", "]???"] {
            assert!(fill(wrong, &nodes).is_err(), "{wrong}");
        }
    }
}
