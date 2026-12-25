//! Writes the nets the way `kicad-cli sch export netlist` does.

use crate::nets::Nets;
use ecad_sexpr::Doc;
use std::cmp::Ordering;

impl Nets {
    /// The `(nets …)` part of a KiCad netlist, as a file of its own.
    pub fn to_netlist(&self) -> String {
        let mut doc = match Doc::parse("(export (version \"E\"))") {
            Ok(d) => d,
            Err(_) => return String::new(),
        };
        let mut nets = vec![doc.new_atom("nets")];
        for (i, net) in self.all.iter().filter(|n| !n.nodes.is_empty()).enumerate() {
            let field = |doc: &mut Doc, head: &str, value: &str| {
                let parts = [doc.new_atom(head), doc.new_str(value)];
                doc.new_list(&parts)
            };
            let mut list = vec![doc.new_atom("net")];
            list.push(field(&mut doc, "code", &(i + 1).to_string()));
            list.push(field(&mut doc, "name", &net.name));
            for n in &net.nodes {
                let mut node = vec![doc.new_atom("node")];
                node.push(field(&mut doc, "ref", &n.reference));
                node.push(field(&mut doc, "pin", &n.pin));
                if !n.name.is_empty() {
                    node.push(field(&mut doc, "pinfunction", &n.name));
                }
                node.push(field(&mut doc, "pintype", n.kind.name()));
                list.push(doc.new_list(&node));
            }
            nets.push(doc.new_list(&list));
        }
        let nets = doc.new_list(&nets);
        doc.append(doc.root(), nets);
        doc.write(Default::default())
    }
}

/// Compares names so that `R9` comes before `R10`.
pub fn natural_order(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.as_bytes(), b.as_bytes());
    loop {
        let (Some(&x), Some(&y)) = (a.first(), b.first()) else {
            return a.len().cmp(&b.len());
        };
        if x.is_ascii_digit() && y.is_ascii_digit() {
            let number = |s: &[u8]| s.iter().take_while(|c| c.is_ascii_digit()).count();
            let (n, m) = (number(a), number(b));
            let trim = |s: &[u8]| s.iter().take_while(|&&c| c == b'0').count();
            let (x, y) = (&a[trim(&a[..n])..n], &b[trim(&b[..m])..m]);
            match x.len().cmp(&y.len()).then_with(|| x.cmp(y)) {
                Ordering::Equal => (a, b) = (&a[n..], &b[m..]),
                other => return other,
            }
        } else if x != y {
            return x.cmp(&y);
        } else {
            (a, b) = (&a[1..], &b[1..]);
        }
    }
}
