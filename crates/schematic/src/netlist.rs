//! Writes netlists the way `kicad-cli sch export netlist` does.

use crate::components::{Audience, Component, ComponentVariant};
use crate::design::Design;
use crate::nets::Nets;
use ecad_sexpr::{Doc, NodeId};
use std::cmp::Ordering;

impl Nets {
    /// A KiCad netlist with all components for the board and the nets.
    pub fn to_netlist(&self, design: &Design) -> String {
        let mut doc = match Doc::parse("(export (version \"E\"))") {
            Ok(d) => d,
            Err(_) => return String::new(),
        };
        let mut w = Writer { doc: &mut doc };
        let components: Vec<NodeId> =
            design.components(self, Audience::Board).iter().map(|c| w.component(c)).collect();
        let components = w.list("components", components);
        let variants = design.variants().into_iter().map(|v| {
            let mut items = vec![w.field("name", &v.name)];
            if !v.description.is_empty() {
                items.push(w.field("description", &v.description));
            }
            w.list("variant", items)
        });
        let variants = variants.collect();
        let variants = w.list("variants", variants);
        let mut nets = Vec::new();
        for (i, net) in self.all.iter().filter(|n| !n.nodes.is_empty()).enumerate() {
            let mut list =
                vec![w.field("code", &(i + 1).to_string()), w.field("name", &net.name)];
            for n in &net.nodes {
                let mut node = vec![w.field("ref", &n.reference), w.field("pin", &n.pin)];
                if !n.function.is_empty() {
                    node.push(w.field("pinfunction", &n.function));
                }
                let open = if n.no_connect { "+no_connect" } else { "" };
                node.push(w.field("pintype", &format!("{}{open}", n.kind.name())));
                list.push(w.list("node", node));
            }
            nets.push(w.list("net", list));
        }
        let nets = w.list("nets", nets);
        doc.append(doc.root(), components);
        doc.append(doc.root(), variants);
        doc.append(doc.root(), nets);
        doc.write(Default::default())
    }
}

struct Writer<'a> {
    doc: &'a mut Doc,
}

impl Writer<'_> {
    fn list(&mut self, head: &str, items: Vec<NodeId>) -> NodeId {
        let head = self.doc.new_atom(head);
        let all: Vec<NodeId> = std::iter::once(head).chain(items).collect();
        self.doc.new_list(&all)
    }

    fn field(&mut self, head: &str, value: &str) -> NodeId {
        let value = self.doc.new_str(value);
        self.list(head, vec![value])
    }

    /// `(property (name ...) (value ...))`, where a flag has no value.
    fn property(&mut self, name: &str, value: Option<&str>) -> NodeId {
        let mut items = vec![self.field("name", name)];
        items.extend(value.map(|v| self.field("value", v)));
        self.list("property", items)
    }

    fn fields(&mut self, fields: &[(String, String)]) -> NodeId {
        let fields = fields.iter().map(|(name, value)| {
            let mut items = vec![self.field("name", name)];
            if !value.is_empty() {
                items.push(self.doc.new_str(value));
            }
            self.list("field", items)
        });
        let fields = fields.collect();
        self.list("fields", fields)
    }

    fn variant(&mut self, v: &ComponentVariant) -> NodeId {
        let mut out = vec![self.field("name", &v.name)];
        for (name, on) in [
            ("dnp", v.dnp),
            ("exclude_from_bom", v.in_bom.map(|on| !on)),
            ("exclude_from_sim", v.in_simulation.map(|on| !on)),
            ("exclude_from_pos_files", v.in_position_files.map(|on| !on)),
        ] {
            if let Some(on) = on {
                out.push(self.property(name, Some(if on { "1" } else { "0" })));
            }
        }
        if let Some(id) = &v.lib_id {
            out.push(self.property("symbol_override", Some(id)));
        }
        if !v.fields.is_empty() {
            out.push(self.fields(&v.fields));
        }
        self.list("variant", out)
    }

    fn component(&mut self, c: &Component) -> NodeId {
        let mut out = vec![self.field("ref", &c.reference), self.field("value", &c.value)];
        let field = |name: &str| c.fields.iter().find(|(n, _)| n == name).map_or("", |(_, v)| v);
        for (head, value) in [
            ("footprint", &*c.footprint),
            ("datasheet", field("Datasheet")),
            ("description", field("Description")),
        ] {
            if !value.is_empty() {
                out.push(self.field(head, value));
            }
        }
        let fields = self.fields(&c.fields);
        out.push(fields);
        let (library, name) = c.lib_id.split_once(':').unwrap_or(("", &c.lib_id));
        let source = vec![
            self.field("lib", library),
            self.field("part", name),
            self.field("description", &c.description),
        ];
        out.push(self.list("libsource", source));
        let own = c.fields.iter().take(c.fields.len().saturating_sub(3));
        for (name, value) in own.chain(&c.sheet_fields) {
            out.push(self.property(name, Some(value)));
        }
        for (name, given) in [
            ("exclude_from_bom", !c.in_bom),
            ("exclude_from_sim", !c.in_simulation),
            ("exclude_from_pos_files", !c.in_position_files),
            ("dnp", c.dnp),
        ] {
            if given {
                out.push(self.property(name, None));
            }
        }
        if !c.variants.is_empty() {
            let variants = c.variants.iter().map(|v| self.variant(v)).collect();
            out.push(self.list("variants", variants));
        }
        if !c.keywords.is_empty() {
            out.push(self.property("ki_keywords", Some(&c.keywords)));
        }
        if !c.filters.is_empty() {
            out.push(self.property("ki_fp_filters", Some(&c.filters.join(" "))));
        }
        if c.same_number_joined {
            out.push(self.field("duplicate_pin_numbers_are_jumpers", "1"));
        }
        if !c.jumpers.is_empty() {
            let mut groups = Vec::new();
            for group in &c.jumpers {
                let pins = group.iter().map(|p| self.field("pin", p)).collect();
                groups.push(self.list("group", pins));
            }
            out.push(self.list("jumper_pin_groups", groups));
        }
        let path = vec![self.field("names", &c.sheet_name), self.field("tstamps", &c.sheet_path)];
        out.push(self.list("sheetpath", path));
        if !c.classes.is_empty() {
            let classes = c.classes.iter().map(|name| self.field("class", name)).collect();
            out.push(self.list("component_classes", classes));
        }
        let ids = c.ids.iter().map(|id| self.doc.new_str(id)).collect();
        out.push(self.list("tstamps", ids));
        let mut units = Vec::new();
        for (name, pins) in &c.units {
            let mut all = Vec::new();
            for pin in pins {
                let number = vec![self.field("num", pin)];
                all.push(self.list("pin", number));
            }
            let unit = vec![self.field("name", name), self.list("pins", all)];
            units.push(self.list("unit", unit));
        }
        out.push(self.list("units", units));
        self.list("comp", out)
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
