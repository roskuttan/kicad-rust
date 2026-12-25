//! Puts the islands of all sheets together to nets, and names the nets. Port of the second half
//! of KiCad's `CONNECTION_GRAPH`, because board files refer to nets by the names it gives.

use crate::connection::{Carries, ConnId, Connections};
use crate::design::Design;
use crate::island::{self, Driver, Island, Item, Strength, stacked_numbers};
use crate::netlist::natural_order;
use crate::PinKind;
use rayon::prelude::*;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// Everything that is connected.
#[derive(Debug, Clone)]
pub struct Nets {
    /// Sorted by name.
    pub all: Vec<Net>,
}

#[derive(Debug, Clone)]
pub struct Net {
    /// As KiCad writes it, with a slash inside a name as `{slash}`.
    pub name: String,
    pub items: Vec<(usize, Item)>,
    pub nodes: Vec<Node>,
    /// The names of the nets in it, if it is a bus.
    pub members: Vec<String>,
}

/// A pad that is on a net.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    pub reference: String,
    pub pin: String,
    /// The name of the pin.
    pub name: String,
    /// The name and the number together, `EN_7`, which boards show on the pad.
    pub function: String,
    pub kind: PinKind,
    /// A cross on the page says that nothing else belongs on this net.
    pub no_connect: bool,
}

type GroupId = usize;

/// Port of `CONNECTION_SUBGRAPH`: an island, and the others on its sheet that turned out to be
/// the same.
struct Group {
    sheet: usize,
    items: Vec<Item>,
    drivers: Vec<Driver>,
    /// The connection each driver would make, once it has been needed.
    of_driver: Vec<Option<ConnId>>,
    /// Index into `drivers`. The members of a bus have a name but no driver.
    driver: Option<usize>,
    conn: ConnId,
    strong: bool,
    several_drivers: bool,
    absorbed_by: Option<GroupId>,
    dirty: bool,
    /// The connections to other sheets, by sheet symbol and name, and by name.
    pins: Vec<(usize, String)>,
    ports: Vec<String>,
    /// The nets that this bus has on this sheet, by its member, and the other way round.
    bus_neighbors: Vec<(ConnId, Vec<GroupId>)>,
    bus_parents: Vec<(ConnId, Vec<GroupId>)>,
}

impl Group {
    fn strength(&self) -> Strength {
        self.driver.map_or(Strength::None, |d| self.drivers[d].strength)
    }

    fn is_global(&self) -> bool {
        self.driver.is_none_or(|d| self.drivers[d].strength >= Strength::GlobalPower)
    }
}

pub(crate) struct Graph<'a> {
    design: &'a Design,
    conns: Connections<'a>,
    groups: Vec<Group>,
    /// The groups on each sheet, and those that have a name.
    on_sheet: Vec<Vec<GroupId>>,
    by_name: HashMap<String, Vec<GroupId>>,
    /// The sheet behind a sheet symbol.
    below: HashMap<(usize, usize), usize>,
    /// How many groups there were before the members of buses.
    from_islands: usize,
}

/// The islands of all sheets.
pub(crate) fn islands(design: &Design) -> Vec<Vec<Island>> {
    (0..design.sheets.len()).into_par_iter().map(|s| island::find(design, s)).collect()
}

/// Joins islands to nets. The groups come from the islands with drivers, in the same order.
pub(crate) fn build(design: &Design, islands: Vec<Vec<Island>>) -> Graph<'_> {
    let names = design.sheets.iter().map(|s| s.name.as_str()).collect();
    let aliases = match &design.project.bus_aliases {
        Some(a) => a.iter().collect(),
        None => design.pages.iter().flat_map(|(_, p)| &p.bus_aliases).collect(),
    };
    let mut g = Graph {
        design,
        conns: Connections::new(names, aliases),
        groups: Vec::new(),
        on_sheet: vec![Vec::new(); design.sheets.len()],
        by_name: HashMap::new(),
        below: HashMap::new(),
        from_islands: 0,
    };
    for (i, s) in design.sheets.iter().enumerate() {
        if let Some(parent) = s.parent {
            g.below.insert(parent, i);
        }
    }
    for (sheet, islands) in islands.into_iter().enumerate() {
        islands.into_iter().filter(|i| !i.drivers.is_empty()).for_each(|i| g.add(sheet, i));
    }
    g.from_islands = g.groups.len();
    g.collect_names();
    g.add_bus_members();
    g.link_on_sheets();
    g.link_global_names();
    g.link_sheets();
    g.link_buses();
    g.name_open_pins();
    g
}

impl Nets {
    pub fn new(design: &Design) -> Nets {
        build(design, islands(design)).finish()
    }

    pub fn find(&self, name: &str) -> Option<&Net> {
        self.all.iter().find(|n| n.name == name)
    }
}

/// Which of two drivers names the net. `Less` is better.
fn compare(
    conns: &Connections,
    (a, conn_a, name_a): (&Driver, ConnId, &str),
    (b, conn_b, name_b): (&Driver, ConnId, &str),
) -> Ordering {
    let wider = || {
        if !conns[conn_a].is_bus() || !conns[conn_b].is_bus() {
            return Ordering::Equal;
        }
        conns.is_within(conn_a, conn_b).cmp(&conns.is_within(conn_b, conn_a))
    };
    let sheet_pins = a.strength == Strength::SheetPin && b.strength == Strength::SheetPin;
    let poor = |name: &str| name.contains("-Pad");
    (b.strength.cmp(&a.strength))
        .then_with(wider)
        .then(b.on_power_symbol.cmp(&a.on_power_symbol))
        .then_with(|| if sheet_pins { b.output.cmp(&a.output) } else { Ordering::Equal })
        .then_with(|| poor(name_a).cmp(&poor(name_b)))
        .then_with(|| name_a.cmp(name_b))
}

impl Graph<'_> {
    fn add(&mut self, sheet: usize, island: Island) {
        let mut pins = Vec::new();
        let mut ports = Vec::new();
        for d in &island.drivers {
            match (d.item, d.strength) {
                (Item::SheetPin { sheet, .. }, _) => pins.push((sheet as usize, d.name.clone())),
                (_, Strength::HierarchicalLabel) => ports.push(d.name.clone()),
                _ => {}
            }
        }
        let id = self.groups.len();
        self.groups.push(Group {
            sheet,
            items: island.items,
            of_driver: vec![None; island.drivers.len()],
            drivers: island.drivers,
            driver: None,
            conn: self.conns.net(String::new(), sheet),
            strong: false,
            several_drivers: false,
            absorbed_by: None,
            dirty: true,
            pins,
            ports,
            bus_neighbors: Vec::new(),
            bus_parents: Vec::new(),
        });
        self.on_sheet[sheet].push(id);
        self.choose_driver(id);
    }

    /// Port of `ResolveDrivers`.
    fn choose_driver(&mut self, id: GroupId) -> bool {
        let g = &mut self.groups[id];
        let Some(best) = g.drivers.iter().map(|d| d.strength).max() else { return false };
        if best >= Strength::HierarchicalLabel {
            g.strong = true;
            let keep: Vec<bool> =
                g.drivers.iter().map(|d| d.strength >= Strength::HierarchicalLabel).collect();
            let mut k = keep.iter();
            g.of_driver.retain(|_| *k.next().unwrap_or(&true));
            let mut k = keep.iter();
            g.drivers.retain(|_| *k.next().unwrap_or(&true));
            g.several_drivers |= g.drivers.len() > 1;
        }
        let sheet = g.sheet;
        for i in 0..g.drivers.len() {
            let g = &mut self.groups[id];
            let d = &g.drivers[i];
            if d.strength == best && g.of_driver[i].is_none() {
                g.of_driver[i] = Some(self.conns.named(&d.name, sheet, d.with_path));
            }
        }
        let g = &self.groups[id];
        let candidates = g.drivers.iter().zip(&g.of_driver).enumerate();
        let chosen = candidates
            .filter(|(_, (d, _))| d.strength == best)
            .filter_map(|(i, (d, c))| Some((i, d, (*c)?)))
            .min_by(|(_, a, conn_a), (_, b, conn_b)| {
                compare(&self.conns, (a, *conn_a, &a.name), (b, *conn_b, &b.name))
                    .then_with(|| a.identity.cmp(&b.identity))
            })
            .map(|(i, _, conn)| (i, conn));
        let Some((driver, conn)) = chosen else { return false };
        let g = &mut self.groups[id];
        g.driver = Some(driver);
        g.conn = conn;
        true
    }

    fn name(&self, id: GroupId) -> &str {
        self.conns[self.groups[id].conn].full_name()
    }

    fn short_name(&self, id: GroupId) -> &str {
        self.conns[self.groups[id].conn].short_name()
    }

    /// The group that `id` became a part of.
    fn alive(&self, mut id: GroupId) -> GroupId {
        while let Some(by) = self.groups[id].absorbed_by {
            id = by;
        }
        id
    }

    fn collect_names(&mut self) {
        for id in 0..self.groups.len() {
            let name = self.name(id).to_owned();
            // Two weak buses that differ only in their range must not become one either.
            if self.conns[self.groups[id].conn].carries == Carries::Vector {
                let prefix = name.split('[').next().unwrap_or("");
                self.by_name.entry(format!("{prefix}[]")).or_default().push(id);
            }
            self.by_name.entry(name).or_default().push(id);
        }
    }

    /// Port of `generateBusAliasMembers`: every net of a labelled bus exists on its sheet, also
    /// if nothing there uses it.
    fn add_bus_members(&mut self) {
        for id in 0..self.groups.len() {
            let sheet = self.groups[id].sheet;
            for i in 0..self.groups[id].drivers.len() {
                let d = &self.groups[id].drivers[i];
                if !matches!(d.item, Item::Label(_)) || !d.name.contains(['[', '{']) {
                    continue;
                }
                let bus = self.conns.named(&d.name, sheet, d.with_path);
                for m in self.conns[bus].members.clone() {
                    if self.conns[m].is_bus() {
                        continue;
                    }
                    let name = self.conns[m].full_local_name();
                    let conn = self.conns.net(name.clone(), sheet);
                    let new = self.groups.len();
                    self.groups.push(Group {
                        sheet,
                        items: Vec::new(),
                        drivers: Vec::new(),
                        of_driver: Vec::new(),
                        driver: None,
                        conn,
                        strong: true,
                        several_drivers: false,
                        absorbed_by: None,
                        dirty: true,
                        pins: Vec::new(),
                        ports: Vec::new(),
                        bus_neighbors: Vec::new(),
                        bus_parents: Vec::new(),
                    });
                    self.on_sheet[sheet].push(new);
                    self.by_name.entry(name).or_default().push(new);
                }
            }
        }
    }

    /// The order in which equal weak names get their numbers must not depend on the file.
    fn processing_order(&self) -> Vec<GroupId> {
        let mut order: Vec<GroupId> = (0..self.groups.len()).collect();
        let mut rivals: BTreeMap<&str, Vec<GroupId>> = BTreeMap::new();
        for id in 0..self.groups.len() {
            let g = &self.groups[id];
            let name = self.name(id);
            if !g.strong && !self.conns[g.conn].is_bus() && self.by_name[name].len() > 1 {
                rivals.entry(name).or_default().push(id);
            }
        }
        for places in rivals.values() {
            let mut sorted = places.clone();
            sorted.sort_by_key(|&id| {
                let g = &self.groups[id];
                (&self.design.sheets[g.sheet].path, g.driver.map(|d| &g.drivers[d].identity))
            });
            for (&place, id) in places.iter().zip(sorted) {
                order[place] = id;
            }
        }
        order
    }

    /// Port of `processSubGraphs`: joins what has the same name on a sheet, and tells apart
    /// what only happens to have the same name.
    fn link_on_sheets(&mut self) {
        // All names a group could be joined by, to find candidates quickly.
        let mut index: HashMap<(usize, String), Vec<GroupId>> = HashMap::new();
        for id in 0..self.groups.len() {
            let sheet = self.groups[id].sheet;
            for name in self.names_of(id) {
                index.entry((sheet, name)).or_default().push(id);
            }
        }
        let mut changed = Vec::new();
        for id in self.processing_order() {
            if self.groups[id].absorbed_by.is_some() {
                continue;
            }
            let sheet = self.groups[id].sheet;
            if !self.groups[id].strong {
                if self.make_name_unique(id) {
                    let name = self.short_name(id).to_owned();
                    index.entry((sheet, name)).or_default().push(id);
                }
                self.promote_sheet_pin(id);
            }
            if !self.groups[id].strong {
                continue;
            }
            let conn = self.groups[id].conn;
            let mut to_check = vec![self.conns.copy(conn)];
            self.add_other_drivers(id, &mut to_check);
            let mut i = 0;
            while i < to_check.len() {
                let member = to_check[i];
                i += 1;
                to_check.extend_from_slice(&self.conns[member].members);
                let key = (sheet, self.conns[member].short_name().to_owned());
                let Some(found) = index.get(&key) else { continue };
                for other in found.clone() {
                    let o = &self.groups[other];
                    if other == id || o.absorbed_by.is_some() || !o.strong {
                        continue;
                    }
                    if !self.names_of(other).contains(&key.1) {
                        continue;
                    }
                    let (mine, theirs) = (&self.conns[conn], &self.conns[self.groups[other].conn]);
                    if mine.is_bus() && !theirs.is_bus() {
                        link(&mut self.groups[id].bus_neighbors, member, other);
                        link(&mut self.groups[other].bus_parents, member, id);
                    } else if mine.carries == theirs.carries {
                        self.add_other_drivers(other, &mut to_check);
                        for name in self.names_of(other) {
                            index.entry((sheet, name)).or_default().push(id);
                        }
                        self.absorb(id, other);
                        changed.push(id);
                    }
                }
            }
        }
        for id in changed {
            if self.groups[id].absorbed_by.is_none() {
                self.choose_driver(id);
            }
        }
    }

    /// The names that join another group on the sheet with this one.
    fn names_of(&self, id: GroupId) -> Vec<String> {
        let g = &self.groups[id];
        let mut names = vec![self.short_name(id).to_owned()];
        if g.several_drivers {
            let others = g.drivers.iter().enumerate().filter(|(i, d)| {
                Some(*i) != g.driver && d.strength >= Strength::HierarchicalLabel
            });
            names.extend(others.map(|(_, d)| d.name.clone()));
        }
        names
    }

    fn add_other_drivers(&mut self, id: GroupId, to_check: &mut Vec<ConnId>) {
        let conn = self.groups[id].conn;
        for i in 0..self.groups[id].drivers.len() {
            let g = &self.groups[id];
            let d = &g.drivers[i];
            if Some(i) == g.driver || d.strength < Strength::HierarchicalLabel {
                continue;
            }
            let c = self.conns.named(&d.name, g.sheet, d.with_path);
            let (new, own) = (&self.conns[c], &self.conns[conn]);
            if new.carries == own.carries && new.short_name() != own.short_name() {
                to_check.push(c);
            }
        }
    }

    /// Gives a weak name a number if another group has it too. Tells whether it did.
    fn make_name_unique(&mut self, id: GroupId) -> bool {
        let conn = self.groups[id].conn;
        let name = self.name(id).to_owned();
        let mut rivals = name.clone();
        if self.by_name.get(&name).map_or(0, Vec::len) <= 1
            && self.conns[conn].carries == Carries::Vector
        {
            rivals = format!("{}[]", name.split('[').next().unwrap_or(""));
        }
        if self.by_name.get(&rivals).map_or(0, Vec::len) <= 1 {
            return false;
        }
        let bus_prefix = self.conns[conn].bus_prefix.clone();
        let label = self.conns[conn].short_name().to_owned();
        let mut number = 1;
        loop {
            if self.conns[conn].carries == Carries::Group {
                // A prefix keeps the members of two buses apart.
                let prefix = if bus_prefix.is_empty() { "BUS" } else { &bus_prefix };
                let members = label.get(bus_prefix.len()..).unwrap_or("").to_owned();
                self.conns.set_label(conn, &format!("{prefix}_{number}{members}"));
            } else {
                self.conns.set_suffix(conn, format!("_{number}"));
            }
            number += 1;
            if !self.by_name.contains_key(self.name(id)) {
                break;
            }
        }
        if let Some(all) = self.by_name.get_mut(&rivals) {
            all.retain(|&o| o != id);
        }
        self.by_name.entry(self.name(id).to_owned()).or_default().push(id);
        true
    }

    /// A net that has only a sheet pin to name it still has to join the sheet below.
    fn promote_sheet_pin(&mut self, id: GroupId) {
        if self.groups[id].strength() != Strength::SheetPin {
            return;
        }
        // Not if a global net on this sheet has the name, because they would become one.
        let sheet = self.groups[id].sheet;
        let same = self.by_name.get(self.short_name(id)).into_iter().flatten();
        if !same.into_iter().any(|&o| self.groups[o].sheet == sheet) {
            self.groups[id].strong = true;
        }
    }

    fn absorb(&mut self, id: GroupId, other: GroupId) {
        let o = &mut self.groups[other];
        o.absorbed_by = Some(id);
        o.dirty = false;
        o.driver = None;
        let taken = (
            std::mem::take(&mut o.items),
            std::mem::take(&mut o.drivers),
            std::mem::take(&mut o.of_driver),
            std::mem::take(&mut o.pins),
            std::mem::take(&mut o.ports),
            std::mem::take(&mut o.bus_neighbors),
            std::mem::take(&mut o.bus_parents),
            o.several_drivers,
        );
        let g = &mut self.groups[id];
        g.items.extend(taken.0);
        g.drivers.extend(taken.1);
        g.of_driver.extend(taken.2);
        g.pins.extend(taken.3);
        g.ports.extend(taken.4);
        g.bus_neighbors.extend(taken.5);
        g.bus_parents.extend(taken.6);
        g.several_drivers |= taken.7;
    }

    fn living(&self) -> Vec<GroupId> {
        (0..self.groups.len()).filter(|&i| self.groups[i].absorbed_by.is_none()).collect()
    }

    /// Joins all sheets' groups that share a global name, directly or through others.
    fn link_global_names(&mut self) {
        for list in &mut self.on_sheet {
            list.retain(|&i| self.groups[i].absorbed_by.is_none());
        }
        let mut same: BTreeMap<&str, Vec<GroupId>> = BTreeMap::new();
        for id in self.living() {
            let g = &self.groups[id];
            if !g.is_global() {
                continue;
            }
            for d in g.drivers.iter().filter(|d| d.strength >= Strength::GlobalPower) {
                same.entry(&d.name).or_default().push(id);
            }
        }
        let mut up: Vec<GroupId> = (0..self.groups.len()).collect();
        let find = |up: &mut Vec<GroupId>, mut i: GroupId| {
            while up[i] != i {
                up[i] = up[up[i]];
                i = up[i];
            }
            i
        };
        for ids in same.values() {
            for w in ids.windows(2) {
                let (a, b) = (find(&mut up, w[0]), find(&mut up, w[1]));
                if a == b {
                    continue;
                }
                let of = |id: GroupId| {
                    let g = &self.groups[id];
                    g.driver.map(|d| (&g.drivers[d], g.conn, self.name(id)))
                };
                let a_wins = match (of(a), of(b)) {
                    (Some(a), Some(b)) => compare(&self.conns, a, b) == Ordering::Less,
                    (a, _) => a.is_some(),
                };
                if a_wins { up[b] = a } else { up[a] = b }
            }
        }
        for id in 0..up.len() {
            let root = find(&mut up, id);
            if root != id && self.name(id) != self.name(root) {
                self.conns.take_over(self.groups[id].conn, self.groups[root].conn);
            }
        }
    }

    /// Follows the names through the hierarchy.
    fn link_sheets(&mut self) {
        let living = self.living();
        let mut global: HashMap<String, Vec<GroupId>> = HashMap::new();
        for &id in living.iter().filter(|&&id| self.groups[id].is_global()) {
            for d in &self.groups[id].drivers {
                global.entry(d.name.clone()).or_default().push(id);
            }
        }
        for &id in &living {
            if !self.groups[id].dirty {
                continue;
            }
            // A global net can have other names, which nets elsewhere are known by.
            let g = &self.groups[id];
            if g.is_global() && g.several_drivers {
                for i in 0..g.drivers.len() {
                    let g = &self.groups[id];
                    let d = &g.drivers[i];
                    if Some(i) == g.driver || d.name == self.name(id) {
                        continue;
                    }
                    let everywhere = d.strength >= Strength::GlobalPower;
                    let others = global.get(&d.name).cloned().unwrap_or_default();
                    for other in others {
                        let same_sheet = self.groups[other].sheet == self.groups[id].sheet;
                        if other != id && (everywhere || same_sheet) {
                            self.conns.take_over(self.groups[other].conn, self.groups[id].conn);
                            self.groups[other].dirty = false;
                            self.follow(other, false);
                        }
                    }
                }
            }
            self.follow(id, false);
        }
        for &id in &living {
            if self.groups[id].dirty {
                self.follow(id, true);
            }
        }
    }

    /// The groups on the sheets above and below that this one goes on in.
    fn across_sheets(&self, id: GroupId) -> Vec<GroupId> {
        let g = &self.groups[id];
        let mut found = Vec::new();
        for (symbol, name) in &g.pins {
            let Some(&sheet) = self.below.get(&(g.sheet, *symbol)) else { continue };
            found.extend(self.on_sheet[sheet].iter().copied().filter(|&c| {
                self.groups[c].strong && self.groups[c].ports.contains(name)
            }));
        }
        if let Some((above, symbol)) = self.design.sheets[g.sheet].parent {
            for name in &g.ports {
                found.extend(self.on_sheet[above].iter().copied().filter(|&c| {
                    let c = &self.groups[c];
                    self.conns[c.conn].carries == self.conns[g.conn].carries
                        && c.pins.iter().any(|(s, n)| *s == symbol && n == name)
                }));
            }
        }
        found
    }

    /// Port of `propagateToNeighbors`: gives a net one name on all sheets it reaches.
    fn follow(&mut self, id: GroupId, all: bool) {
        let mut stale = Vec::new();
        if self.conns[self.groups[id].conn].is_bus() {
            self.follow_bus_members(id, all, &mut stale);
        }
        let g = &self.groups[id];
        match (g.pins.is_empty(), g.ports.is_empty()) {
            (true, true) => {
                self.groups[id].dirty = false;
                return;
            }
            // One of the ends will come by here.
            (false, false) if !all => return,
            _ => {}
        }
        let mut visited = vec![id];
        let mut seen = HashSet::from([id]);
        let mut i = 0;
        while i < visited.len() {
            for next in self.across_sheets(visited[i]) {
                if seen.insert(next) {
                    visited.push(next);
                    self.groups[next].dirty = false;
                }
            }
            i += 1;
        }

        // A global name reads the same wherever it is.
        let depth = |g: &Self, id: GroupId| match g.groups[id].strength() {
            Strength::GlobalPower | Strength::GlobalLabel => 0,
            _ => g.design.sheets[g.groups[id].sheet].depth,
        };
        let mut best = id;
        for &c in &visited[1..] {
            let (ours, theirs) = (self.groups[best].strength(), self.groups[c].strength());
            let strong = theirs >= Strength::HierarchicalLabel;
            let best_strong = ours >= Strength::HierarchicalLabel;
            let (depth, best_depth) = (depth(self, c), depth(self, best));
            let better = (strong && !best_strong)
                || (strong && theirs > ours)
                || (strong && theirs == ours && depth < best_depth)
                || (theirs == ours && depth <= best_depth && self.name(c) < self.name(best));
            if better {
                best = c;
            }
        }
        let conn = self.groups[best].conn;
        let is_bus = self.conns[conn].is_bus();
        for &v in &visited {
            let old = self.name(v).to_owned();
            self.conns.take_over(self.groups[v].conn, conn);
            self.rename(v, &old);
            if is_bus {
                self.follow_bus_members(v, all, &mut stale);
            }
        }
        // A member may have got a global name on the way, which the other sheets need as well.
        if is_bus {
            for member in stale.clone() {
                for &v in &visited {
                    if let Some(own) = self.conns.find_member(self.groups[v].conn, member) {
                        self.conns.take_over(own, member);
                        self.follow_bus_members(v, all, &mut stale);
                    }
                }
            }
        }
        self.groups[id].dirty = false;
    }

    /// Gives the nets that leave a bus on its sheet the names of its members.
    fn follow_bus_members(&mut self, bus: GroupId, all: bool, stale: &mut Vec<ConnId>) {
        let mut neighbors = self.groups[bus].bus_neighbors.clone();
        neighbors.sort_by(|a, b| self.conns[a.0].full_name().cmp(self.conns[b.0].full_name()));
        let parent = self.groups[bus].conn;
        for (local, ids) in neighbors {
            for &id in &ids {
                let id = self.alive(id);
                let mut member = self.conns.find_member(parent, local);
                if member.is_none() {
                    member = self.member_by_other_driver(parent, &ids);
                }
                let Some(member) = member else { continue };
                let conn = self.groups[id].conn;
                let name = self.name(id).to_owned();
                if name == self.conns[member].full_name() || self.conns[conn].is_bus() {
                    continue;
                }
                // Another bus has named it already, or another member of this one.
                if self.conns[conn].sheet != self.groups[id].sheet {
                    let by_this_bus = self.conns[conn].sheet == self.conns[parent].sheet;
                    let members = &self.conns[parent].members;
                    if !by_this_bus || members.iter().any(|&m| self.conns[m].full_name() == name) {
                        continue;
                    }
                }
                if self.groups[id].strength() >= Strength::GlobalPower {
                    self.conns.take_over(member, conn);
                    push_new(stale, member);
                    continue;
                }
                self.conns.take_over(conn, member);
                self.rename(id, &name);
                self.groups[id].dirty = true;
                self.follow(id, all);
                if self.name(id) != self.conns[member].full_name() {
                    self.conns.take_over(member, conn);
                    push_new(stale, member);
                }
            }
        }
    }

    fn member_by_other_driver(&mut self, bus: ConnId, ids: &[GroupId]) -> Option<ConnId> {
        for &id in ids.iter().filter(|&&id| self.groups[id].several_drivers) {
            for i in 0..self.groups[id].drivers.len() {
                let g = &self.groups[id];
                let d = &g.drivers[i];
                if d.strength < Strength::HierarchicalLabel {
                    continue;
                }
                let c = self.conns.named(&d.name, g.sheet, d.with_path);
                if let Some(m) = self.conns.find_member(bus, c) {
                    return Some(m);
                }
            }
        }
        None
    }

    /// Keeps `by_name` right after the name of a group has changed.
    fn rename(&mut self, id: GroupId, old: &str) {
        if self.name(id) == old {
            return;
        }
        if let Some(all) = self.by_name.get_mut(old) {
            all.retain(|&o| o != id);
        }
        self.by_name.entry(self.name(id).to_owned()).or_default().push(id);
    }

    /// Two buses that share a net carry the same net, whatever they call it.
    fn link_buses(&mut self) {
        for id in self.living() {
            if self.groups[id].bus_parents.len() < 2 {
                continue;
            }
            let conn = self.groups[id].conn;
            for (local, parents) in self.groups[id].bus_parents.clone() {
                for parent in parents {
                    let bus = self.groups[self.alive(parent)].conn;
                    let Some(member) = self.conns.find_member(bus, local) else { continue };
                    let old = self.conns[member].full_name().to_owned();
                    if old == self.name(id) {
                        continue;
                    }
                    self.conns.take_over(member, conn);
                    for other in self.by_name.get(&old).cloned().unwrap_or_default() {
                        let other = self.alive(other);
                        let before = self.name(other).to_owned();
                        self.conns.take_over(self.groups[other].conn, conn);
                        self.rename(other, &before);
                    }
                }
            }
        }
    }

    /// A lone pin gets a name that says so.
    fn name_open_pins(&mut self) {
        for id in self.living() {
            let g = &self.groups[id];
            let [d] = g.drivers.as_slice() else { continue };
            let Item::Pin { part, pin } = d.item else { continue };
            if g.strong {
                continue;
            }
            let part = &self.design.parts[part as usize];
            let Some(p) = self.design.pin(part, pin as usize) else { continue };
            let name = island::pin_net_name(self.design, part, &p, true);
            self.conns.set_label(g.conn, &name);
        }
    }

    /// The nets in a bus, and in the buses in it.
    fn member_names(&self, bus: ConnId) -> Vec<String> {
        let mut all = Vec::new();
        for &m in &self.conns[bus].members {
            match self.conns[m].is_bus() {
                true => all.extend(self.member_names(m)),
                false => all.push(self.conns[m].full_name().to_owned()),
            }
        }
        all
    }

    /// The net each island with drivers is on.
    pub fn names_of_islands(&self) -> Vec<String> {
        (0..self.from_islands).map(|id| self.name(self.alive(id)).to_owned()).collect()
    }

    /// For every net in every bus, its name, the sheet, and what the bus calls it there.
    pub fn names_in_buses(&self) -> Vec<(String, usize, String)> {
        let mut all = Vec::new();
        for id in self.living() {
            self.collect_members(self.groups[id].conn, self.groups[id].sheet, &mut all);
        }
        all
    }

    fn collect_members(&self, bus: ConnId, sheet: usize, all: &mut Vec<(String, usize, String)>) {
        for &m in &self.conns[bus].members {
            let c = &self.conns[m];
            match c.is_bus() {
                true => self.collect_members(m, sheet, all),
                false => all.push((c.full_name().to_owned(), sheet, c.full_local_name())),
            }
        }
    }

    /// What a name stands for on its own, if it is that of a bus.
    pub fn bus(&mut self, name: &str, sheet: usize) -> Option<(Carries, BTreeSet<String>)> {
        let bus = self.conns.named(name, sheet, false);
        let mut all = Vec::new();
        self.collect_members(bus, sheet, &mut all);
        let carries = self.conns[bus].carries;
        (carries != Carries::Net).then(|| (carries, all.into_iter().map(|m| m.2).collect()))
    }

    pub fn finish(mut self) -> Nets {
        type Content = (Vec<(usize, Item)>, Vec<String>);
        let mut nets: HashMap<String, Content> = HashMap::new();
        for id in self.living() {
            // The net of a bus member that nothing uses.
            if self.groups[id].driver.is_none() {
                continue;
            }
            let name = self.name(id).to_owned();
            let members = self.member_names(self.groups[id].conn);
            let g = &mut self.groups[id];
            let sheet = g.sheet;
            let items = std::mem::take(&mut g.items);
            let net = nets.entry(name).or_default();
            net.0.extend(items.into_iter().map(|i| (sheet, i)));
            net.1.extend(members);
        }
        let mut all: Vec<Net> = nets
            .into_par_iter()
            .map(|(name, (items, mut members))| {
                members.sort();
                members.dedup();
                Net { nodes: self::nodes(self.design, &items), name, items, members }
            })
            .collect();
        all.par_sort_by(|a, b| natural_order(&a.name, &b.name).then_with(|| a.name.cmp(&b.name)));
        Nets { all }
    }
}

fn push_new(list: &mut Vec<ConnId>, id: ConnId) {
    if !list.contains(&id) {
        list.push(id);
    }
}

fn link(list: &mut Vec<(ConnId, Vec<GroupId>)>, member: ConnId, id: GroupId) {
    match list.iter_mut().find(|(m, _)| *m == member) {
        Some((_, ids)) if ids.contains(&id) => {}
        Some((_, ids)) => ids.push(id),
        None => list.push((member, vec![id])),
    }
}

/// The pads of a net. Symbols that are not on the board have none.
fn nodes(design: &Design, items: &[(usize, Item)]) -> Vec<Node> {
    let mut nodes: Vec<Node> = Vec::new();
    // Whether all pins are of one symbol, at the same place and of the same name.
    let (mut first, mut stacked) = (None, true);
    for &(_, item) in items {
        let Item::Pin { part, pin } = item else { continue };
        let part = &design.parts[part as usize];
        let symbol = design.symbol(part);
        if !symbol.on_board || !design.is_on_board(part.sheet) {
            continue;
        }
        let Some(p) = design.pin(part, pin as usize) else { continue };
        let place = (part.sheet, part.symbol, p.at, p.name);
        stacked &= *first.get_or_insert(place) == place;
        if part.reference.starts_with('#') {
            continue;
        }
        let numbers = stacked_numbers(&design.pad(part, &p.pin.number));
        let several = numbers.len() > 1;
        nodes.extend(numbers.into_iter().map(|number| Node {
            reference: part.reference.clone(),
            function: match p.name {
                "" if several => number.clone(),
                "" => String::new(),
                name => format!("{name}_{number}"),
            },
            pin: number,
            name: p.name.to_owned(),
            kind: p.kind,
            no_connect: false,
        }));
    }
    if stacked && items.iter().any(|(_, i)| matches!(i, Item::NoConnect(_))) {
        nodes.iter_mut().for_each(|n| n.no_connect = true);
    }
    nodes.sort_by(|a, b| (&a.reference, &a.pin).cmp(&(&b.reference, &b.pin)));
    nodes.dedup_by(|a, b| a.reference == b.reference && a.pin == b.pin);
    nodes
}
