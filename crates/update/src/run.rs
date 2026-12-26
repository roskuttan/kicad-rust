use crate::Options;
use crate::arrange::{Yard, extent};
use crate::follow::Joined;
use crate::links::paths;
use crate::parts::{self, quoted_all, text_of};
use crate::report::{Change, Note, NoteKind, Report, What};
use ecad_board::{Edit, EditError, Footprint};
use ecad_edit::values::quoted;
use ecad_geom::Rect;
use ecad_library::{Libraries, LibraryError};
use ecad_schematic::{Component, Terminal, Variant};
use ecad_sexpr::{Doc, NodeId};
use std::collections::{BTreeMap, HashMap, HashSet};

/// Before this version, properties held what now has a place of its own.
const OLD_PROPERTIES: u32 = 20230620;

/// Attributes of a footprint that follow the symbol, with what they are called.
const ATTRIBUTES: [(&str, &str); 4] = [
    ("exclude_from_bom", "left out of the parts list"),
    ("exclude_from_sim", "left out of simulations"),
    ("dnp", "do not populate"),
    ("exclude_from_pos_files", "left out of position files"),
];

/// The nets of the pads after the update.
#[derive(Default)]
pub struct Nets {
    schematic: HashSet<String>,
    pads: HashMap<NodeId, String>,
    changed: HashSet<NodeId>,
    /// Pads of replaced footprints, by those that were in their place.
    old_pads: HashMap<NodeId, NodeId>,
    /// How many pads went from a net to another.
    moves: HashMap<String, BTreeMap<String, usize>>,
}

impl Nets {
    fn pad_now(&self, pad: NodeId) -> NodeId {
        *self.old_pads.get(&pad).unwrap_or(&pad)
    }

    pub fn changed(&self, pad: NodeId) -> bool {
        self.changed.contains(&self.pad_now(pad))
    }

    /// `None` if the pad is gone.
    pub fn of_pad(&self, pad: NodeId) -> Option<&str> {
        self.pads.get(&self.pad_now(pad)).map(String::as_str)
    }

    pub fn in_schematic(&self, net: &str) -> bool {
        self.schematic.contains(net)
    }

    /// Boards made up names such as `GND_1` for pads that share a number.
    pub fn is_part_of_known(&self, net: &str) -> bool {
        self.schematic.iter().any(|n| !n.is_empty() && net.starts_with(n.as_str()))
    }

    /// Where most pads of a net went.
    pub fn renamed(&self, net: &str) -> Option<&str> {
        let to = self.moves.get(net)?.iter().max_by_key(|(_, count)| **count)?;
        Some(to.0)
    }
}

/// What is known about a footprint before the update.
struct Placed {
    node: NodeId,
    path: String,
    reference: String,
    lib_id: String,
    locked: bool,
    board_only: bool,
    used: bool,
}

struct Source {
    doc: Doc,
    extent: Rect,
}

pub(crate) struct Run<'a, 'b> {
    pub e: &'a mut Edit<'b>,
    libraries: &'a Libraries,
    pub options: &'a Options,
    pub report: Report,
    nets: Nets,
    sources: HashMap<String, Result<Source, String>>,
    /// The new footprints with their sheet and size.
    added: Vec<(NodeId, usize, Rect)>,
    /// The component at hand.
    index: usize,
    version: u32,
}

pub fn run(
    e: &mut Edit,
    old: &Joined,
    components: &[Component],
    variants: &[Variant],
    libraries: &Libraries,
    options: &Options,
) -> Result<Report, EditError> {
    let board = e.board();
    let yard = Yard::of(board);
    let place = |f: &Footprint| Placed {
        node: f.node,
        path: text_of(&board.doc, f.node, "path"),
        reference: f.reference().to_owned(),
        lib_id: f.lib_id.clone(),
        locked: f.locked,
        board_only: f.has_attribute("board_only"),
        used: false,
    };
    let mut footprints: Vec<Placed> = board.footprints.iter().map(place).collect();
    let key =
        |f: &Placed| if options.by_reference { f.reference.to_uppercase() } else { f.path.clone() };
    let mut by_key: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, f) in footprints.iter().enumerate() {
        by_key.entry(key(f)).or_default().push(i);
    }
    let mut nets = Nets::default();
    nets.schematic.extend(components.iter().flat_map(|c| &c.terminals).map(|t| t.net.clone()));
    for f in &board.footprints {
        nets.pads.extend(f.pads.iter().map(|p| (p.node, board.nets[p.net.0 as usize].clone())));
    }
    let version = board.version;
    let mut run = Run {
        e,
        libraries,
        options,
        report: Report::default(),
        nets,
        sources: HashMap::new(),
        added: Vec::new(),
        index: 0,
        version,
    };

    run.list_variants(variants)?;
    let mut known = HashMap::new();
    for (index, c) in components.iter().enumerate() {
        run.index = index;
        let keys: Vec<String> = if options.by_reference {
            vec![c.reference.to_uppercase()]
        } else {
            paths(c).collect()
        };
        let mut matching: Vec<usize> =
            keys.iter().filter_map(|k| by_key.get(k)).flatten().copied().collect();
        matching.sort();
        matching.dedup();
        known.extend(keys.into_iter().map(|k| (k, index)));
        matching.retain(|&i| !footprints[i].used);
        let others = crate::variants::other_footprints(c);
        let base = run.footprint_for(c, &others, &mut footprints, &matching)?;
        if let Some(node) = base {
            run.update(node, c)?;
            run.connect(node, c)?;
        }
        // All that is left of the footprints that the variants name stands beside it.
        let mut placed: Vec<_> =
            base.map(|node| (node, c.footprint.as_str())).into_iter().collect();
        for name in others {
            let same = |&&i: &&usize| !footprints[i].used && is_same(&footprints[i].lib_id, name);
            let node = match matching.iter().find(same).copied() {
                Some(i) => {
                    footprints[i].used = true;
                    Some(footprints[i].node)
                }
                None => run.add(c, name)?,
            };
            let Some(node) = node else { continue };
            let stand_in = crate::variants::stand_in(c, name);
            run.update(node, &stand_in)?;
            run.connect(node, &stand_in)?;
            placed.push((node, name));
        }
        for &(node, name) in &placed {
            run.vary(node, c, name, placed.len() > 1)?;
        }
    }

    let mut gone = Vec::new();
    for f in footprints.iter().filter(|f| !f.used) {
        let component = known.get(&key(f)).copied();
        if let Some(index) = component {
            // It may have been there for a variant.
            let varies = !components[index].variants.is_empty()
                || !ecad_board::differences(&run.e.board().doc, f.node).is_empty();
            if !options.replace_footprints || !varies {
                continue;
            }
        }
        let is_stale = component.is_some();
        let delete = options.delete_extra || is_stale;
        let locked = f.locked && !options.override_locks;
        if delete && !f.board_only && !locked {
            run.report.changes.push(Change {
                component: None,
                node: Some(f.node),
                reference: f.reference.clone(),
                what: if is_stale {
                    What::RemovedVariant { footprint: f.lib_id.clone() }
                } else {
                    What::Removed
                },
            });
            text_pads(run.e.board(), f.node).for_each(|p| {
                run.nets.pads.remove(&p);
            });
            gone.push(f.node);
            continue;
        }
        if delete && !f.board_only {
            let (node, reference) = (Some(f.node), f.reference.clone());
            run.report.notes.push(Note {
                component: None,
                node,
                reference,
                kind: NoteKind::Locked,
            });
        }
        if !f.path.is_empty() && !is_stale {
            parts::set_text(run.e, f.node, "path", "")?;
            run.report.changes.push(Change {
                component: None,
                node: Some(f.node),
                reference: f.reference.clone(),
                what: What::Link { to: String::new() },
            });
        }
    }
    if !gone.is_empty() {
        run.e.delete(&gone)?;
    }

    let sizes: Vec<(usize, Rect)> = run.added.iter().map(|(_, sheet, r)| (*sheet, *r)).collect();
    for ((node, ..), at) in run.added.iter().zip(yard.places(&sizes)) {
        run.e.translate(&[*node], at)?;
        run.report.added.push(*node);
    }
    let mut report = run.report;
    old.follow(run.e, &run.nets, &mut report.changes, &mut report.notes)?;
    Ok(report)
}

fn text_pads(board: &ecad_board::Board, footprint: NodeId) -> impl Iterator<Item = NodeId> + '_ {
    board.doc.find_all(footprint, "pad")
}

/// Whether a footprint is the one that the schematic names. It may leave out the library.
pub(crate) fn is_same(on_board: &str, wanted: &str) -> bool {
    match wanted.contains(':') {
        true => on_board == wanted,
        false => on_board.rsplit(':').next() == Some(wanted),
    }
}

impl Run<'_, '_> {
    pub fn change(&mut self, node: NodeId, reference: &str, what: What) {
        self.report.changes.push(Change {
            component: Some(self.index),
            node: Some(node),
            reference: reference.to_owned(),
            what,
        });
    }

    /// Whether it was just added.
    pub fn is_new(&self, footprint: NodeId) -> bool {
        self.added.last().is_some_and(|(n, ..)| *n == footprint)
    }

    pub fn note(&mut self, node: Option<NodeId>, reference: &str, kind: NoteKind) {
        let reference = reference.to_owned();
        self.report.notes.push(Note { component: Some(self.index), node, reference, kind });
    }

    /// Reads a footprint from its library, once.
    fn source(&mut self, id: &str) -> Result<&Source, String> {
        let libraries = self.libraries;
        let read = |id: &str| {
            let f = libraries.footprint(id).map_err(|e: LibraryError| e.to_string())?;
            Ok(Source { extent: extent(&Footprint::of_library(&f.doc)), doc: f.doc })
        };
        self.sources.entry(id.to_owned()).or_insert_with(|| read(id)).as_ref().map_err(Clone::clone)
    }

    /// The footprint of a component: the one it has, that one changed to another, or a new one.
    /// `others` are what variants want beside it.
    fn footprint_for(
        &mut self,
        c: &Component,
        others: &[&str],
        footprints: &mut [Placed],
        matching: &[usize],
    ) -> Result<Option<NodeId>, EditError> {
        let name = &c.footprint;
        if !name.is_empty() && !name.contains(':') {
            self.note(None, &c.reference, NoteKind::NoLibrary { footprint: name.clone() });
        }
        let same =
            matching.iter().find(|&&i| name.is_empty() || is_same(&footprints[i].lib_id, name));
        let is_other = |i: usize| others.iter().any(|o| is_same(&footprints[i].lib_id, o));
        if let Some(&i) = same.or(matching.iter().find(|&&i| !is_other(i))) {
            let f = &mut footprints[i];
            f.used = true;
            if same.is_some() || !self.options.replace_footprints {
                return Ok(Some(f.node));
            }
            if f.locked && !self.options.override_locks {
                self.note(Some(f.node), &c.reference, NoteKind::Locked);
                return Ok(Some(f.node));
            }
            if let Err(why) = self.source(name) {
                let kind = NoteKind::FootprintNotFound { footprint: name.clone(), why };
                self.note(Some(f.node), &c.reference, kind);
                return Ok(Some(f.node));
            }
            let new = self.replace(f.node, name)?;
            let what = What::Replaced { from: f.lib_id.clone(), to: name.clone() };
            self.change(new, &c.reference, what);
            return Ok(Some(new));
        }
        if name.is_empty() {
            self.note(None, &c.reference, NoteKind::NoFootprint);
            return Ok(None);
        }
        self.add(c, name)
    }

    fn add(&mut self, c: &Component, name: &str) -> Result<Option<NodeId>, EditError> {
        let (doc, extent) = match self.source(name) {
            Ok(s) => (s.doc.clone(), s.extent),
            Err(why) => {
                let kind = NoteKind::FootprintNotFound { footprint: name.to_owned(), why };
                self.note(None, &c.reference, kind);
                return Ok(None);
            }
        };
        let node = self.e.add_footprint(&doc, name)?;
        self.added.push((node, c.sheet, extent));
        self.change(node, &c.reference, What::Added { footprint: name.to_owned() });
        Ok(Some(node))
    }

    fn replace(&mut self, old: NodeId, name: &str) -> Result<NodeId, EditError> {
        let before = parts::pads(&self.e.board().doc, old);
        let doc = match self.source(name) {
            Ok(s) => s.doc.clone(),
            Err(_) => return Ok(old),
        };
        let new = self.e.replace_footprint(old, &doc, name)?;
        let after = parts::pads(&self.e.board().doc, new);
        let by_id: HashMap<&str, &parts::Pad> = after.iter().map(|p| (p.id.as_str(), p)).collect();
        for p in &before {
            self.nets.pads.remove(&p.node);
            if let Some(now) = by_id.get(p.id.as_str()).filter(|_| !p.id.is_empty()) {
                self.nets.old_pads.insert(p.node, now.node);
            }
        }
        Ok(new)
    }

    /// Everything but the nets.
    fn update(&mut self, f: NodeId, c: &Component) -> Result<(), EditError> {
        let r = c.reference.as_str();
        let is_new = self.is_new(f);
        let first = self.report.changes.len();
        self.fields(f, c)?;

        let path = paths(c).next().unwrap_or_default();
        if text_of(&self.e.board().doc, f, "path") != path {
            parts::set_text(self.e, f, "path", &path)?;
            self.change(f, r, What::Link { to: path });
        }
        let sheet_file = c.sheet_fields.get(1).map_or("", |(_, file)| file.as_str());
        let sheet_name = match (&*c.sheet_name, c.sheet_fields.first()) {
            ("", Some((_, name))) => name.as_str(),
            (name, _) => name,
        };
        for (list, property, to) in
            [("sheetname", "Sheetname", sheet_name), ("sheetfile", "Sheetfile", sheet_file)]
        {
            let from = self.sheet(f, list, property);
            if from == to {
                continue;
            }
            if self.version < OLD_PROPERTIES {
                self.e.set_field(f, property, to)?;
            } else {
                parts::set_text(self.e, f, list, to)?;
            }
            let to = to.to_owned();
            let what =
                if list == "sheetname" { What::Sheet { from, to } } else { What::SheetFile { to } };
            self.change(f, r, what);
        }

        let filters = c.filters.join(" ");
        if self.version >= OLD_PROPERTIES && parts::filters(&self.e.board().doc, f).1 != filters {
            self.set_filters(f, &filters)?;
            self.change(f, r, What::Filters { to: filters });
        }
        if self.options.update_fields {
            self.attributes(f, c)?;
        }
        if self.e.can_hold("component_classes") {
            let (mut from, mut to) = (parts::classes(&self.e.board().doc, f), c.classes.clone());
            from.sort();
            to.sort();
            to.dedup();
            if from != to {
                let list: String = to.iter().map(|n| format!("(class {})", quoted(n))).collect();
                let list = if to.is_empty() { list } else { format!("(component_classes {list})") };
                parts::set_list(self.e, f, "component_classes", &list)?;
                self.change(f, r, What::Classes { from, to });
            }
        }
        if self.e.can_hold("units") && parts::units(&self.e.board().doc, f) != c.units {
            let unit = |(name, pins): &(String, Vec<String>)| {
                format!("(unit (name {}) (pins {}))", quoted(name), quoted_all(pins))
            };
            let list: String = c.units.iter().map(unit).collect();
            let list = if list.is_empty() { list } else { format!("(units {list})") };
            parts::set_list(self.e, f, "units", &list)?;
            self.change(f, r, What::Units);
        }
        if is_new {
            // That it is added says it all.
            self.report.changes.truncate(first);
        }
        Ok(())
    }

    fn sheet(&self, f: NodeId, list: &str, property: &str) -> String {
        let doc = &self.e.board().doc;
        if self.version >= OLD_PROPERTIES || doc.find(f, list).is_some() {
            return text_of(doc, f, list);
        }
        let fields = parts::fields(doc, f);
        fields
            .into_iter()
            .find(|(_, name, _)| name == property)
            .map_or(String::new(), |(.., text)| text)
    }

    fn set_filters(&mut self, f: NodeId, filters: &str) -> Result<(), EditError> {
        self.e.change(f, |doc| {
            let (old, _) = parts::filters(doc, f);
            if let Some(old) = old {
                doc.remove(f, old);
            }
            if filters.is_empty() {
                return Ok(());
            }
            let new =
                doc.new_from_text(&format!("(property ki_fp_filters {})", quoted(filters)))?;
            let head = [
                "layer",
                "uuid",
                "at",
                "transform",
                "descr",
                "tags",
                "property",
                "component_classes",
            ];
            parts::insert(doc, f, new, &head);
            Ok(())
        })?
    }

    fn fields(&mut self, f: NodeId, c: &Component) -> Result<(), EditError> {
        let r = c.reference.as_str();
        let old = self.version < OLD_PROPERTIES;
        let on_board = parts::fields(&self.e.board().doc, f);
        // Old files keep the description under another name.
        let stored = |name: &str| {
            if old && name == "Description" { "ki_description" } else { name }.to_owned()
        };
        let now = |name: &str| {
            let name = stored(name);
            on_board.iter().find(|(_, n, _)| *n == name).map(|(.., text)| text.clone())
        };
        for (name, to) in [("Reference", &c.reference), ("Value", &c.value)] {
            let from = now(name).unwrap_or_default();
            if from != *to {
                self.e.set_field(f, name, to)?;
                let to = to.clone();
                let is_name = name == "Reference";
                self.change(
                    f,
                    r,
                    if is_name { What::Reference { from } } else { What::Value { from, to } },
                );
            }
        }
        let own =
            |name: &str| !matches!(name, "Reference" | "Value" | "Footprint" | "Component Class");
        // Every footprint has these, also if its file does not say so.
        let always = |name: &str| matches!(name, "Datasheet" | "Description");
        if self.options.update_fields {
            for (name, to) in c.fields.iter().filter(|(name, _)| own(name)) {
                let from = now(name);
                if from.as_ref() == Some(to) || (from.is_none() && to.is_empty() && always(name)) {
                    continue;
                }
                self.e.set_field(f, &stored(name), to)?;
                let what = What::Field { name: name.clone(), from, to: Some(to.clone()) };
                self.change(f, r, what);
            }
        }
        if self.options.remove_extra_fields {
            let settings = ["ki_description", "ki_keywords", "Sheetname", "Sheetfile"];
            for (node, name, from) in &on_board {
                let kept = !own(name) || always(name) || (old && settings.contains(&name.as_str()));
                if kept || c.fields.iter().any(|(n, _)| n == name) {
                    continue;
                }
                self.e.change(f, |doc| doc.remove(f, *node))?;
                self.change(
                    f,
                    r,
                    What::Field { name: name.clone(), from: Some(from.clone()), to: None },
                );
            }
        }
        Ok(())
    }

    fn attributes(&mut self, f: NodeId, c: &Component) -> Result<(), EditError> {
        let r = c.reference.as_str();
        // Holes and test points are left out of position files by their footprints. Their symbols
        // know nothing of that, and a machine must not look for them.
        let has = |word| parts::has_attribute(&self.e.board().doc, f, word);
        let is_nothing = !c.in_bom && has("exclude_from_pos_files");
        let is_out = !c.in_position_files || is_nothing;
        for ((word, name), on) in
            ATTRIBUTES.into_iter().zip([!c.in_bom, !c.in_simulation, c.dnp, is_out])
        {
            if self.e.can_hold(word) && parts::has_attribute(&self.e.board().doc, f, word) != on {
                parts::set_attribute(self.e, f, word, on)?;
                self.change(f, r, What::Attribute { name, on });
            }
        }
        if !self.e.can_hold("jumper_pad_groups") {
            return Ok(());
        }
        let doc = &self.e.board().doc;
        let joined = "duplicate_pad_numbers_are_jumpers";
        let same_number = text_of(doc, f, joined) == "yes";
        let sorted = |mut groups: Vec<Vec<String>>| {
            groups.iter_mut().for_each(|g| g.sort());
            groups.sort();
            groups
        };
        let differ = sorted(parts::jumpers(doc, f)) != sorted(c.jumpers.clone());
        if same_number != c.same_number_joined {
            let text = if c.same_number_joined { "yes" } else { "no" };
            parts::set_list(self.e, f, joined, &format!("({joined} {text})"))?;
        }
        if differ {
            let groups: String = c.jumpers.iter().map(|g| format!("({})", quoted_all(g))).collect();
            let list =
                if groups.is_empty() { groups } else { format!("(jumper_pad_groups {groups})") };
            parts::set_list(self.e, f, "jumper_pad_groups", &list)?;
        }
        if differ || same_number != c.same_number_joined {
            self.change(f, r, What::Jumpers);
        }
        Ok(())
    }

    fn connect(&mut self, f: NodeId, c: &Component) -> Result<(), EditError> {
        let r = c.reference.as_str();
        let is_new = self.is_new(f);
        // An own name counts more than one that was made up, where units share a pin.
        let made_up =
            |t: &Terminal| t.net.starts_with("unconnected-(") || t.net.starts_with("Net-(");
        let mut by_number: HashMap<&str, &Terminal> = HashMap::new();
        for t in &c.terminals {
            by_number
                .entry(&t.number)
                .and_modify(|had| {
                    if (made_up(had) || had.net.is_empty()) && !made_up(t) && !t.net.is_empty() {
                        *had = t;
                    }
                })
                .or_insert(t);
        }
        let mut pads = parts::pads(&self.e.board().doc, f);
        pads.sort_by(|a, b| a.id.cmp(&b.id));
        let mut numbers: HashSet<&str> = HashSet::new();
        let mut names = HashSet::new();
        for p in &pads {
            numbers.insert(&p.number);
            let pin = by_number.get(p.number.as_str());
            let (function, kind) = match pin {
                Some(t) => {
                    let open = if t.no_connect { "+no_connect" } else { "" };
                    (t.function.as_str(), format!("{}{open}", t.kind.name()))
                }
                None => ("", String::new()),
            };
            for (list, from, to) in
                [("pinfunction", &p.function, function), ("pintype", &p.kind, &*kind)]
            {
                if from != to {
                    self.pin(f, p.node, list, to)?;
                }
            }
            let net = match pin.filter(|_| p.on_copper) {
                None => {
                    if p.net.is_empty() && p.on_copper && !p.number.is_empty() {
                        self.note(
                            Some(p.node),
                            r,
                            NoteKind::PadWithoutPin { pad: p.number.clone() },
                        );
                    }
                    String::new()
                }
                // Each of several pads for a pin that is left open gets a net of its own.
                Some(t) if kind.contains("no_connect") => {
                    let mut net = t.net.clone();
                    let mut count = 0;
                    while !names.insert(net.clone()) || (count > 0 && self.nets.in_schematic(&net))
                    {
                        count += 1;
                        net = format!("{}_{count}", t.net);
                    }
                    net
                }
                Some(t) => t.net.clone(),
            };
            if net != p.net {
                self.e.set_net(p.node, &net)?;
                self.nets.changed.insert(p.node);
                if !p.net.is_empty() && !net.is_empty() {
                    *self
                        .nets
                        .moves
                        .entry(p.net.clone())
                        .or_default()
                        .entry(net.clone())
                        .or_default() += 1;
                }
                if !is_new {
                    let what =
                        What::Net { pad: p.number.clone(), from: p.net.clone(), to: net.clone() };
                    self.change(f, r, what);
                }
            }
            self.nets.pads.insert(p.node, net);
        }
        let footprint = if c.footprint.is_empty() { "on the board" } else { &c.footprint };
        let mut missing: Vec<&str> =
            by_number.keys().copied().filter(|n| !numbers.contains(n)).collect();
        missing.sort_by(|a, b| ecad_schematic::natural_order(a, b));
        for pin in missing {
            let kind = match pin {
                "" => NoteKind::PinWithoutNumber,
                pin => {
                    NoteKind::PinWithoutPad { pin: pin.to_owned(), footprint: footprint.to_owned() }
                }
            };
            self.note(Some(f), r, kind);
        }
        Ok(())
    }

    /// Sets the name or type of the pin that a pad belongs to. They stand behind its net.
    fn pin(&mut self, f: NodeId, pad: NodeId, list: &str, to: &str) -> Result<(), EditError> {
        // Old files do not have the type.
        if list == "pintype" && self.version < 20210126 {
            return Ok(());
        }
        self.e.change(f, |doc| {
            if to.is_empty() {
                doc.remove_where(pad, |doc, n| doc.head(n) == Some(list));
                return Ok(());
            }
            ecad_edit::values::set_value(doc, pad, list, &quoted(to))
        })?
    }
}
