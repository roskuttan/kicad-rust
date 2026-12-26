//! Taking a part of a board to another one, or to another place, as text. The text is a board file
//! of its own, as KiCad has it on the clipboard.

use crate::convert::{self, id_name};
use crate::items::is_setting;
use crate::place::rename_members;
use crate::{Board, Edit, Layer};
use ecad_edit::values::quoted;
use ecad_edit::{EditError, new_id, renew_ids, with_members};
use ecad_geom::{Angle, Pt};
use ecad_sexpr::{Doc, Kind, NodeId, Style};
use std::collections::{HashMap, HashSet};

/// What came of pasting.
#[derive(Debug, Default)]
pub struct Pasted {
    pub nodes: Vec<NodeId>,
    /// Things on layers that this board does not have.
    pub left_out: usize,
}

impl Board {
    /// A board file with only these items, and the layers and nets they need.
    pub fn excerpt(&self, nodes: &[NodeId]) -> String {
        let wanted = with_members(&self.doc, nodes);
        let mut doc = self.doc.clone();
        let root = doc.root();
        let head = doc.children(root).next();
        doc.remove_where(root, |doc, n| {
            Some(n) != head && !wanted.contains(&n) && !doc.head(n).is_some_and(is_setting)
        });
        doc.write(Style::Normal)
    }
}

impl Edit<'_> {
    /// Adds everything on another board, with ids of its own. Nets of the same name become one,
    /// and others are new here.
    pub fn paste(&mut self, from: &Board) -> Result<Pasted, EditError> {
        let mut out = Pasted::default();
        let (their, our) = (from.version, self.board.version);
        let mut new_ids = HashMap::new();
        // Footprints of another version are brought into the form of a library, and back.
        let flat = match their == our || from.footprints.is_empty() {
            true => None,
            false => Some(flattened(from)?),
        };
        for item in from.doc.args(from.doc.root()) {
            let Some(head) = from.doc.head(item).filter(|h| !is_setting(h)) else { continue };
            let is_part = matches!(head, "footprint" | "module");
            if !is_part && !self.has_layers_of(from, item) {
                out.left_out += 1;
                continue;
            }
            let doc = &mut self.board.doc;
            let found = flat.as_ref().and_then(|(flat, places)| Some((flat, places.get(&item)?)));
            let place = found.map(|f| f.1);
            let node = doc.import(found.map_or(&from.doc, |(flat, _)| &flat.doc), item);
            if place.is_some() {
                convert::convert(doc, node, their, our);
                convert::add_ids(doc, node, our);
                for name in ["path", "sheetname", "sheetfile"] {
                    if let Some(old) = from.doc.find(item, name) {
                        let old = doc.import(&from.doc, old);
                        doc.append(node, old);
                    }
                }
                let origin = doc.new_from_text(convert::origin(our))?;
                doc.append(node, origin);
            }
            if ecad_edit::id(doc, node).is_none() {
                let id = doc.new_from_text(&format!("({} \"{}\")", id_name(our), new_id()))?;
                doc.append(node, id);
            }
            renew_ids(doc, node, &mut new_ids);
            rename_ids(doc, node, id_name(our));
            self.rename_layers(from, node);
            let doc = &mut self.board.doc;
            doc.append(doc.root(), node);
            self.changed.insert(node);
            self.know(node);
            self.rename_nets(from, node)?;
            if let Some(place) = place {
                self.translate(&[node], place.at)?;
                self.rotate(&[node], place.at, place.angle)?;
                if place.flipped {
                    self.flip(&[node], place.at)?;
                }
                if from.doc.args(item).any(|a| is_locked(&from.doc, a)) {
                    self.set_locked(node, true)?;
                }
            }
            out.nodes.push(node);
        }
        for &node in &out.nodes {
            rename_members(&mut self.board.doc, node, &new_ids);
        }
        self.forget_groups();
        Ok(out)
    }

    /// Gives copies of parts the next free number, where another part has their name already. They
    /// also let go of the symbol that they share with that part.
    pub fn number_copies(&mut self, copies: &[NodeId]) -> Result<(), EditError> {
        let board = self.refresh();
        let (mut names, mut links) = (HashSet::new(), HashSet::new());
        let link = |doc: &Doc, n| {
            let path = doc.find(n, "path").and_then(|p| doc.arg(p, 0));
            path.map(|a| doc.text(a).into_owned()).filter(|p| !p.is_empty())
        };
        let mut new = Vec::new();
        for f in &board.footprints {
            let (name, link) = (f.reference().to_owned(), link(&board.doc, f.node));
            if copies.contains(&f.node) {
                new.push((f.node, name, link));
            } else {
                names.insert(name);
                links.extend(link);
            }
        }
        for (node, name, link) in new {
            if link.is_some_and(|l| !links.insert(l)) {
                let is_link =
                    |doc: &Doc, c| matches!(doc.head(c), Some("path" | "sheetname" | "sheetfile"));
                self.board.doc.remove_where(node, is_link);
            }
            let letters = name.trim_end_matches(|c: char| c.is_ascii_digit());
            let number = name[letters.len()..].parse::<u64>().ok();
            let is_new = names.insert(name.clone());
            let Some(number) = number.filter(|_| !is_new && !letters.is_empty()) else { continue };
            let free = (number.saturating_add(1)..).map(|n| format!("{letters}{n}"));
            let mut free = free.filter(|n| !names.contains(n));
            if let Some(name) = free.next() {
                self.set_field(node, "Reference", &name)?;
                names.insert(name);
            }
        }
        Ok(())
    }

    /// Whether something can be on this board. It needs one of its copper layers here.
    fn has_layers_of(&self, from: &Board, item: NodeId) -> bool {
        let doc = &from.doc;
        let lists = ["layer", "layers"].into_iter().filter_map(|l| doc.find(item, l));
        let names = lists.flat_map(|l| doc.args(l)).map(|a| doc.text(a));
        let mut copper = names.filter_map(|n| from.names.layers.get(&*n).copied()).peekable();
        let here = |l| self.board.layers.iter().any(|d| d.layer == l);
        copper.peek().is_none() || copper.any(|l| !l.is_copper() || here(l))
    }

    /// Boards can have names of their own for layers.
    fn rename_layers(&mut self, from: &Board, node: NodeId) {
        let mut stack = vec![node];
        while let Some(n) = stack.pop() {
            let doc = &self.board.doc;
            let is_layers = matches!(doc.head(n), Some("layer" | "layers"));
            let args: Vec<NodeId> = doc.args(n).collect();
            for a in args {
                let doc = &self.board.doc;
                if doc.kind(a) == Kind::List {
                    stack.push(a);
                } else if is_layers && let Some(&layer) = from.names.layers.get(&*doc.text(a)) {
                    let name = self.layer_name(layer);
                    let doc = &mut self.board.doc;
                    if *doc.text(a) != name {
                        match doc.kind(a) {
                            Kind::Str => doc.set_str(a, &name),
                            _ => doc.set_atom(a, &quoted(&name)),
                        }
                    }
                }
            }
        }
    }

    fn rename_nets(&mut self, from: &Board, node: NodeId) -> Result<(), EditError> {
        let doc = &self.board.doc;
        let pads = doc.find_all(node, "pad");
        let mut on_nets: Vec<(NodeId, String)> = Vec::new();
        for n in std::iter::once(node).chain(pads) {
            let Some(net) = doc.find(n, "net") else { continue };
            let [first, second] = [0, 1].map(|i| doc.arg(net, i).map(|a| doc.text(a)));
            let code = first.as_ref().and_then(|c| c.parse::<i64>().ok());
            let code = code.and_then(|c| from.names.codes.get(&c));
            let name = match (second, code) {
                (Some(name), _) => name.into_owned(),
                (None, Some(id)) => from.nets.get(id.0 as usize).cloned().unwrap_or_default(),
                (None, None) if from.names.codes.is_empty() => {
                    first.unwrap_or_default().into_owned()
                }
                _ => String::new(),
            };
            on_nets.push((n, name));
        }
        for (n, name) in on_nets {
            let doc = &mut self.board.doc;
            doc.remove_where(n, |doc, c| matches!(doc.head(c), Some("net" | "net_name")));
            self.set_net(n, &name)?;
        }
        Ok(())
    }
}

/// Where a footprint was before it was laid to the origin on the front.
struct Place {
    at: Pt,
    /// Before it was flipped.
    angle: Angle,
    flipped: bool,
}

fn flattened(from: &Board) -> Result<(Board, HashMap<NodeId, Place>), EditError> {
    let mut flat = from.clone();
    let nodes: Vec<NodeId> = from.footprints.iter().map(|f| f.node).collect();
    let places = flat.edit("Paste", |e| {
        let mut places = HashMap::new();
        for f in &from.footprints {
            let flipped = f.side == Layer::B_CU;
            if flipped {
                e.flip(&[f.node], f.transform.translate)?;
            }
            places.insert(f.node, Place { at: f.transform.translate, angle: Angle::ZERO, flipped });
        }
        for f in &e.refresh().footprints {
            if let Some(p) = places.get_mut(&f.node) {
                p.angle = f.transform.rotate;
            }
        }
        for node in nodes {
            let Some(p) = places.get(&node) else { continue };
            e.rotate(&[node], p.at, Angle(-p.angle.0))?;
            e.translate(&[node], Pt::default() - p.at)?;
        }
        Ok(places)
    })?;
    Ok((flat, places))
}

fn is_locked(doc: &Doc, n: NodeId) -> bool {
    match doc.head(n) {
        Some("locked") => doc.arg(n, 0).is_none_or(|a| doc.raw(a) != "no"),
        _ => doc.kind(n) == Kind::Atom && doc.raw(n) == "locked",
    }
}

/// Files call ids `tstamp` or `uuid`, by their age.
fn rename_ids(doc: &mut Doc, node: NodeId, name: &str) {
    let mut stack = vec![node];
    while let Some(n) = stack.pop() {
        if matches!(doc.head(n), Some("uuid" | "tstamp"))
            && let Some(head) = doc.children(n).next()
        {
            if doc.raw(head) != name {
                doc.set_atom(head, name);
            }
            continue;
        }
        stack.extend(doc.args(n).filter(|&c| doc.kind(c) == Kind::List));
    }
}
