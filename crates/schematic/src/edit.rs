//! Changes to a page. Every change is made to the file's own tree, so what the model does not
//! know survives, and undo gives back exactly the bytes from before.

use crate::model::*;
use crate::motion::Motion;
use ecad_edit::values::*;
use ecad_edit::{EditError, History, Step, id, is_group, new_id, renew_ids, with_members};
use ecad_geom::{Pt, format_mm};
use ecad_sexpr::{Doc, NodeId};
use std::collections::{HashMap, HashSet};

impl Page {
    /// Makes one change that can be undone, named `label`. If `f` fails, nothing changes.
    ///
    /// Nodes of items that did not change stay the same, so a selection of nodes stays good.
    /// The lists of items are brought up to date once `f` is done. For a page of a
    /// [`Design`](crate::Design), use [`Design::edit`](crate::Design::edit).
    pub fn edit<R>(
        &mut self,
        label: impl Into<String>,
        f: impl FnOnce(&mut Edit) -> Result<R, EditError>,
    ) -> Result<R, EditError> {
        self.doc.record_changes();
        let result = f(&mut Edit { page: self, uses: &[] });
        if self.end_edit(result.is_ok().then(|| label.into())) {
            self.read();
        }
        result
    }

    /// Keeps what changed since the page's file began to record, as one step under this name, or
    /// takes it back if there is none. Tells whether anything had changed.
    pub(crate) fn end_edit(&mut self, label: Option<String>) -> bool {
        let mut nodes = self.doc.take_changes();
        if nodes.is_empty() {
            return false;
        }
        match label {
            Some(label) => self.history.push(label, nodes, HashSet::new()),
            None => self.doc.exchange(&mut nodes),
        }
        true
    }

    /// Takes the last change back and gives its name.
    pub fn undo(&mut self) -> Option<String> {
        self.step(History::undo)
    }

    /// Makes the last undone change again and gives its name.
    pub fn redo(&mut self) -> Option<String> {
        self.step(History::redo)
    }

    fn step(
        &mut self,
        step: for<'a> fn(&'a mut History, &mut Doc) -> Option<Step<'a>>,
    ) -> Option<String> {
        let (label, _) = step(&mut self.history, &mut self.doc)?;
        self.read();
        Some(label)
    }

    /// The name of the change that [`Page::undo`] would take back.
    pub fn next_undo(&self) -> Option<&str> {
        self.history.next_undo()
    }

    pub fn next_redo(&self) -> Option<&str> {
        self.history.next_redo()
    }
}

/// Lists at the top of the file that are settings, not items.
pub(crate) fn is_setting(head: &str) -> bool {
    matches!(
        head,
        "version"
            | "generator"
            | "generator_version"
            | "host"
            | "uuid"
            | "paper"
            | "page"
            | "title_block"
            | "lib_symbols"
            | "bus_alias"
            | "net_chain"
            | "symbol_instances"
            | "sheet_instances"
            | "embedded_fonts"
            | "embedded_files"
    )
}

/// An item named in a call, with the symbol, label or sheet it is part of.
pub(crate) struct Found {
    pub node: NodeId,
    pub owner: Option<NodeId>,
}

/// The ways to change a page, inside [`Page::edit`].
///
/// Items are named by their nodes, also the fields of symbols, labels and sheets, and the pins
/// of sheets. A group stands for everything in it. The lists of the page still show the state
/// from before the edit.
pub struct Edit<'a> {
    pub(crate) page: &'a mut Page,
    /// Project and sheet path of each use of the page.
    pub(crate) uses: &'a [(String, String)],
}

impl Edit<'_> {
    pub fn page(&self) -> &Page {
        self.page
    }

    /// Moves items and leaves the wires at their ends where they are. See [`Edit::drag`].
    pub fn translate(&mut self, nodes: &[NodeId], by: Pt) -> Result<(), EditError> {
        self.place(nodes, Motion::slide(by))
    }

    /// Turns items by a quarter around a point, to the left as seen on the screen or right.
    pub fn rotate(&mut self, nodes: &[NodeId], about: Pt, left: bool) -> Result<(), EditError> {
        let turn = Turn::new(if left { 90 } else { 270 }, None);
        self.place(nodes, Motion::turn(about, turn))
    }

    /// Turns items over around a line through `about`.
    pub fn mirror(&mut self, nodes: &[NodeId], about: Pt, way: Mirror) -> Result<(), EditError> {
        self.place(nodes, Motion::turn(about, Turn::new(0, Some(way))))
    }

    fn place(&mut self, nodes: &[NodeId], motion: Motion) -> Result<(), EditError> {
        for Found { node, owner } in self.find(nodes)? {
            match owner {
                Some(owner) => self.move_part(node, owner, &motion)?,
                None => self.move_item(node, &motion)?,
            }
        }
        Ok(())
    }

    /// Deletes items. Of the parts of others, only fields of one's own and sheet pins can go.
    pub fn delete(&mut self, nodes: &[NodeId]) -> Result<(), EditError> {
        let found = self.find(nodes)?;
        let doc = &mut self.page.doc;
        for f in found.iter().filter(|f| f.owner.is_some()) {
            if doc.head(f.node) == Some("property") && is_required(doc, f.node) {
                return Err(EditError::Unsupported(f.node, "this field cannot be deleted"));
            }
        }
        let gone: HashSet<NodeId> = found.iter().map(|f| f.node).collect();
        let ids: HashSet<String> = gone.iter().filter_map(|&n| id(doc, n)).collect();
        let owners: HashSet<NodeId> = found.iter().filter_map(|f| f.owner).collect();
        for owner in owners.into_iter().chain([doc.root()]) {
            doc.remove_where(owner, |_, n| gone.contains(&n));
        }
        let groups: Vec<NodeId> = doc.args(doc.root()).filter(|&n| is_group(doc, n)).collect();
        for members in groups.into_iter().filter_map(|g| doc.find(g, "members")).collect::<Vec<_>>()
        {
            let head = doc.children(members).next();
            doc.remove_where(members, |doc, m| Some(m) != head && ids.contains(&*doc.text(m)));
        }
        Ok(())
    }

    /// Makes copies in the same place, with ids of their own. Gives the copies.
    ///
    /// Copied symbols keep their references. [`Edit::clear_reference`] takes the numbers away.
    pub fn duplicate(&mut self, nodes: &[NodeId]) -> Result<Vec<NodeId>, EditError> {
        let found = self.find(nodes)?;
        if let Some(part) = found.iter().find(|f| f.owner.is_some()) {
            return Err(EditError::PartOfAnother(part.node));
        }
        let doc = &mut self.page.doc;
        let mut new_ids = HashMap::new();
        let mut copies = Vec::with_capacity(found.len());
        for Found { node, .. } in found {
            let copy = doc.copy(node);
            renew_ids(doc, copy, &mut new_ids);
            doc.insert_after(node, copy);
            copies.push(copy);
        }
        for &copy in &copies {
            let members: Vec<NodeId> =
                doc.find(copy, "members").into_iter().flat_map(|m| doc.args(m)).collect();
            for m in members {
                if let Some(new) = new_ids.get(&*doc.text(m)) {
                    doc.set_str(m, new);
                }
            }
        }
        Ok(copies)
    }

    /// Adds an item written as in a schematic file, such as `(junction (at 1 2) ...)`.
    pub fn add(&mut self, text: &str) -> Result<NodeId, EditError> {
        let doc = &mut self.page.doc;
        let node = doc.new_from_text(text)?;
        if doc.head(node).is_none_or(is_setting) {
            return Err(EditError::NotAnItem(node));
        }
        if id(doc, node).is_none() {
            let id = doc.new_from_text(&format!("(uuid \"{}\")", new_id()))?;
            doc.append(node, id);
        }
        self.insert(node);
        Ok(node)
    }

    /// Puts a new item behind the last one, in front of the settings at the end.
    pub(crate) fn insert(&mut self, node: NodeId) {
        let doc = &mut self.page.doc;
        let item = |&n: &NodeId| doc.head(n).is_some_and(|h| !is_setting(h));
        let before_items = |&n: &NodeId| {
            matches!(
                doc.head(n),
                Some("lib_symbols" | "title_block" | "paper" | "uuid" | "version")
            )
        };
        let last = doc.args(doc.root()).filter(item).last();
        match last.or_else(|| doc.args(doc.root()).filter(before_items).last()) {
            Some(last) => doc.insert_after(last, node),
            None => doc.append(doc.root(), node),
        }
    }

    /// Adds a wire or bus along these points.
    pub fn add_wire(&mut self, points: &[Pt], is_bus: bool) -> Result<Vec<NodeId>, EditError> {
        let head = if is_bus { "bus" } else { "wire" };
        let xy = |p: Pt| format!("(xy {} {})", format_mm(p.x), format_mm(p.y));
        let pairs = points.windows(2).filter(|w| w[0] != w[1]);
        pairs
            .map(|w| {
                let pts = format!("(pts {} {})", xy(w[0]), xy(w[1]));
                self.add(&format!("({head} {pts} (stroke (width 0) (type default)))"))
            })
            .collect()
    }

    // ---- values ----------------------------------------------------------------------------

    /// The words of a text, label, text box, field or sheet pin.
    pub fn set_text(&mut self, node: NodeId, text: &str) -> Result<(), EditError> {
        let owner = self.locate(HashSet::from([node]))?.pop().and_then(|f| f.owner);
        let doc = &mut self.page.doc;
        let index = match doc.head(node) {
            Some("property") => {
                if owner.is_some_and(|o| doc.head(o) == Some("symbol"))
                    && field_name(doc, node).is_some_and(|a| doc.text(a) == "Reference")
                {
                    return Err(EditError::Unsupported(node, "use set_reference for this"));
                }
                1
            }
            Some(
                "text" | "text_box" | "label" | "global_label" | "hierarchical_label" | "pin"
                | "directive_label" | "netclass_flag",
            ) => 0,
            _ => return Err(EditError::Unsupported(node, "this item has no text")),
        };
        let first = field_name(doc, node);
        let word = if index == 0 {
            first
        } else {
            first.and_then(|f| doc.args(node).skip_while(|&a| a != f).nth(1))
        };
        match word {
            Some(word) => doc.set_str(word, text),
            None => return Err(EditError::Unsupported(node, "this item has no text")),
        }
        Ok(())
    }

    /// Gives a symbol, label or sheet a field with this value. New fields are hidden.
    pub fn set_field(&mut self, item: NodeId, name: &str, value: &str) -> Result<(), EditError> {
        self.whole(item)?;
        let doc = &mut self.page.doc;
        let named = |&p: &NodeId| field_name(doc, p).is_some_and(|a| doc.text(a) == name);
        let known = doc.find_all(item, "property").find(named);
        if let Some(field) = known {
            return self.set_text(field, value);
        }
        let Some(at) = doc.find(item, "at") else {
            return Err(EditError::Unsupported(item, "this item has no fields"));
        };
        let at = point(doc, at);
        let field = doc.new_from_text(&format!(
            "(property {} {} (at {} {} 0) (hide yes) (effects (font (size 1.27 1.27))))",
            quoted(name),
            quoted(value),
            format_mm(at.x),
            format_mm(at.y)
        ))?;
        match doc.find_all(item, "property").last() {
            Some(last) => doc.insert_after(last, field),
            None => doc.append(item, field),
        }
        Ok(())
    }

    /// Names a symbol, such as `R12`, on the sheet with this path. See
    /// [`Sheet::path`](crate::Sheet::path).
    pub fn set_reference(
        &mut self,
        symbol: NodeId,
        path: &str,
        reference: &str,
    ) -> Result<(), EditError> {
        self.set_instance(symbol, path, "reference", &quoted(reference))?;
        self.show_first_reference(symbol);
        Ok(())
    }

    /// Takes the number of a symbol away on all sheets: `R12` becomes `R?`.
    pub fn clear_reference(&mut self, symbol: NodeId) -> Result<(), EditError> {
        self.is_symbol(symbol)?;
        let doc = &mut self.page.doc;
        for path in instances(doc, symbol) {
            if let Some(a) = doc.find(path, "reference").and_then(|r| doc.arg(r, 0)) {
                let new = without_number(&doc.text(a));
                doc.set_str(a, &new);
            }
        }
        if let Some(a) = reference_value(doc, symbol) {
            let new = without_number(&doc.text(a));
            doc.set_str(a, &new);
        }
        Ok(())
    }

    /// Which unit of its part a symbol is, on the sheet with this path.
    pub fn set_unit(&mut self, symbol: NodeId, path: &str, unit: u32) -> Result<(), EditError> {
        self.set_instance(symbol, path, "unit", &unit.to_string())?;
        let doc = &mut self.page.doc;
        let first = instances(doc, symbol).first().and_then(|&p| doc.find(p, "unit"));
        let first = first.and_then(|u| doc.arg(u, 0)).map(|a| doc.raw(a).to_owned());
        set_value(doc, symbol, "unit", first.as_deref().unwrap_or("1"))
    }

    fn set_instance(
        &mut self,
        symbol: NodeId,
        path: &str,
        name: &str,
        value: &str,
    ) -> Result<(), EditError> {
        self.is_symbol(symbol)?;
        let doc = &mut self.page.doc;
        let known = instances(doc, symbol);
        let here = known.into_iter().find(|&p| doc.arg(p, 0).is_some_and(|a| doc.text(a) == path));
        match here {
            Some(here) => set_value(doc, here, name, value),
            None => Err(EditError::Unsupported(symbol, "this symbol is not on that sheet")),
        }
    }

    pub(crate) fn knows_sheet(&self, symbol: NodeId, path: &str) -> bool {
        let doc = &self.page.doc;
        let is_here = |&p: &NodeId| doc.arg(p, 0).is_some_and(|a| doc.text(a) == path);
        instances(doc, symbol).iter().any(is_here)
    }

    /// [`Edit::set_reference`] that adds the sheet to the symbol if it does not know it yet.
    pub(crate) fn name_on_sheet(
        &mut self,
        symbol: NodeId,
        path: &str,
        reference: &str,
        unit: u32,
    ) -> Result<(), EditError> {
        self.is_symbol(symbol)?;
        if !self.knows_sheet(symbol, path) {
            let doc = &mut self.page.doc;
            let project = self.uses.iter().find(|(_, p)| p == path).map_or("", |(p, _)| p);
            let all = match doc.find(symbol, "instances") {
                Some(all) => all,
                None => {
                    let all = doc.new_from_text("(instances)")?;
                    doc.append(symbol, all);
                    all
                }
            };
            let is_ours = |&p: &NodeId| doc.arg(p, 0).is_some_and(|a| doc.text(a) == project);
            let ours = doc.find_all(all, "project").find(is_ours);
            let ours = match ours {
                Some(ours) => ours,
                None => {
                    let ours = doc.new_from_text(&format!("(project {})", quoted(project)))?;
                    doc.append(all, ours);
                    ours
                }
            };
            let new = format!("(path {} (reference \"\") (unit {unit}))", quoted(path));
            let new = doc.new_from_text(&new)?;
            doc.append(ours, new);
        }
        self.set_reference(symbol, path, reference)
    }

    /// Names a symbol in the list for all pages that files before KiCad 7 have.
    pub(crate) fn name_in_list(
        &mut self,
        path: &str,
        reference: &str,
        unit: u32,
    ) -> Result<(), EditError> {
        let doc = &mut self.page.doc;
        let root = doc.root();
        let list = match doc.find(root, "symbol_instances") {
            Some(list) => list,
            None => {
                let list = doc.new_from_text("(symbol_instances)")?;
                doc.append(root, list);
                list
            }
        };
        let is_it = |&p: &NodeId| doc.arg(p, 0).is_some_and(|a| doc.text(a) == path);
        let known = doc.find_all(list, "path").find(is_it);
        if let Some(known) = known {
            return set_value(doc, known, "reference", &quoted(reference));
        }
        let new = format!("(path {} (reference {}) (unit {unit}))", quoted(path), quoted(reference));
        let new = doc.new_from_text(&new)?;
        doc.append(list, new);
        Ok(())
    }

    pub(crate) fn show_reference(&mut self, symbol: NodeId, reference: &str) {
        let doc = &mut self.page.doc;
        if let Some(a) = reference_value(doc, symbol) {
            doc.set_str(a, reference);
        }
    }

    /// The field shows the reference on the first sheet, as KiCad writes it.
    fn show_first_reference(&mut self, symbol: NodeId) {
        let doc = &mut self.page.doc;
        let first = instances(doc, symbol).first().and_then(|&p| doc.find(p, "reference"));
        let first = first.and_then(|r| doc.arg(r, 0)).map(|a| doc.text(a).into_owned());
        if let (Some(first), Some(a)) = (first, reference_value(doc, symbol)) {
            doc.set_str(a, &first);
        }
    }

    /// Changes anything else about an item, directly in the file's tree.
    pub fn change<R>(
        &mut self,
        node: NodeId,
        f: impl FnOnce(&mut Doc) -> R,
    ) -> Result<R, EditError> {
        self.locate(HashSet::from([node]))?;
        Ok(f(&mut self.page.doc))
    }

    // ---- help ------------------------------------------------------------------------------

    pub(crate) fn whole(&self, node: NodeId) -> Result<(), EditError> {
        match self.locate(HashSet::from([node]))?.first() {
            Some(Found { owner: Some(_), .. }) => Err(EditError::PartOfAnother(node)),
            _ => Ok(()),
        }
    }

    fn is_symbol(&self, node: NodeId) -> Result<(), EditError> {
        self.whole(node)?;
        match self.page.doc.head(node) {
            Some("symbol") => Ok(()),
            _ => Err(EditError::Unsupported(node, "this is not a symbol")),
        }
    }

    /// Finds items with the members of groups. Parts of an item that is there itself are left
    /// out, so nothing moves twice.
    pub(crate) fn find(&self, nodes: &[NodeId]) -> Result<Vec<Found>, EditError> {
        self.locate(with_members(&self.page.doc, nodes))
    }

    fn locate(&self, mut wanted: HashSet<NodeId>) -> Result<Vec<Found>, EditError> {
        let doc = &self.page.doc;
        let mut found = Vec::with_capacity(wanted.len());
        for n in doc.args(doc.root()) {
            if wanted.is_empty() {
                break;
            }
            let head = doc.head(n).unwrap_or("");
            if is_setting(head) {
                continue;
            }
            let whole = wanted.remove(&n);
            if whole {
                found.push(Found { node: n, owner: None });
            }
            if wanted.is_empty() || !doc.args(n).any(|p| wanted.contains(&p)) {
                continue;
            }
            for part in doc.args(n) {
                let own = match doc.head(part) {
                    Some("property") => true,
                    Some("pin") => head == "sheet",
                    _ => false,
                };
                if own && wanted.remove(&part) && !whole {
                    found.push(Found { node: part, owner: Some(n) });
                }
            }
        }
        match wanted.into_iter().next() {
            Some(lost) => Err(EditError::NotAnItem(lost)),
            None => Ok(found),
        }
    }
}

/// The first text of an item. Fields can have `private` in front of their name.
pub(crate) fn field_name(doc: &Doc, n: NodeId) -> Option<NodeId> {
    doc.args(n).find(|&a| match doc.kind(a) {
        ecad_sexpr::Kind::Str => true,
        ecad_sexpr::Kind::Atom => doc.raw(a) != "private",
        ecad_sexpr::Kind::List => false,
    })
}

fn is_required(doc: &Doc, field: NodeId) -> bool {
    field_name(doc, field).is_some_and(|a| {
        matches!(
            &*doc.text(a),
            "Reference"
                | "Value"
                | "Footprint"
                | "Datasheet"
                | "Description"
                | "Sheetname"
                | "Sheet name"
                | "Sheetfile"
                | "Sheet file"
                | "Intersheetrefs"
                | "Intersheet References"
        )
    })
}

/// The uses of a symbol, each a `(path ...)`.
pub(crate) fn instances(doc: &Doc, symbol: NodeId) -> Vec<NodeId> {
    let all = doc.find(symbol, "instances").into_iter();
    let projects = all.flat_map(|i| doc.find_all(i, "project"));
    projects.flat_map(|p| doc.find_all(p, "path")).collect()
}

pub(crate) fn reference_value(doc: &Doc, symbol: NodeId) -> Option<NodeId> {
    let name = |p| field_name(doc, p).filter(|&a| doc.text(a) == "Reference");
    let (field, name) = doc.find_all(symbol, "property").find_map(|p| Some((p, name(p)?)))?;
    doc.args(field).skip_while(|&a| a != name).nth(1)
}

fn without_number(reference: &str) -> String {
    format!("{}?", reference.trim_end_matches(|c: char| c.is_ascii_digit() || c == '?'))
}
