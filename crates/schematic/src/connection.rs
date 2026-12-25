//! What a wire or a bus carries, with its name in all its parts. Port of `SCH_CONNECTION`.
//!
//! A bus has members, which are connections too, and which get their names replaced one by one as
//! the sheets are linked. So they live in one arena and are named by index.

use crate::BusAlias;
use crate::bus;
use ecad_sexpr::markup::{escape_net_name, unescape};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ConnId(u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Carries {
    Net,
    /// `D[0..7]`
    Vector,
    /// `USB{DP DM}`
    Group,
}

#[derive(Debug, Clone)]
pub struct Connection {
    pub carries: Carries,
    /// The name of the sheet `sheet` goes in front of the name.
    pub with_path: bool,
    pub sheet: usize,
    name: String,
    /// The name on this sheet, which stays when the connection takes over another name.
    local_name: String,
    local_prefix: String,
    prefix: String,
    suffix: String,
    pub bus_prefix: String,
    pub members: Vec<ConnId>,
    pub vector_index: usize,
    short: String,
    full: String,
}

impl Connection {
    /// The name without the sheets.
    pub fn short_name(&self) -> &str {
        &self.short
    }

    pub fn full_name(&self) -> &str {
        &self.full
    }

    pub fn is_bus(&self) -> bool {
        self.carries != Carries::Net
    }

    pub fn full_local_name(&self) -> String {
        format!("{}{}{}", self.local_prefix, self.local_name, self.suffix)
    }
}

pub struct Connections<'a> {
    all: Vec<Connection>,
    sheet_names: Vec<&'a str>,
    aliases: Vec<&'a BusAlias>,
}

impl std::ops::Index<ConnId> for Connections<'_> {
    type Output = Connection;
    fn index(&self, id: ConnId) -> &Connection {
        &self.all[id.0 as usize]
    }
}

impl<'a> Connections<'a> {
    pub fn new(sheet_names: Vec<&'a str>, aliases: Vec<&'a BusAlias>) -> Self {
        Connections {
            all: Vec::new(),
            sheet_names,
            aliases,
        }
    }

    fn get(&mut self, id: ConnId) -> &mut Connection {
        &mut self.all[id.0 as usize]
    }

    fn blank(&mut self, sheet: usize, with_path: bool) -> ConnId {
        self.all.push(Connection {
            carries: Carries::Net,
            with_path,
            sheet,
            name: String::new(),
            local_name: String::new(),
            local_prefix: String::new(),
            prefix: String::new(),
            suffix: String::new(),
            bus_prefix: String::new(),
            members: Vec::new(),
            vector_index: 0,
            short: String::new(),
            full: String::new(),
        });
        ConnId(self.all.len() as u32 - 1)
    }

    /// A connection with this name, which must be escaped.
    pub fn named(&mut self, name: &str, sheet: usize, with_path: bool) -> ConnId {
        let id = self.blank(sheet, with_path);
        self.set_label(id, name);
        id
    }

    /// Always a single net, even if the name looks like a bus.
    pub fn net(&mut self, name: String, sheet: usize) -> ConnId {
        let id = self.blank(sheet, true);
        self.get(id).name = name;
        self.rename(id);
        id
    }

    fn rename(&mut self, id: ConnId) {
        let c = &mut self.all[id.0 as usize];
        c.short = format!("{}{}{}", c.prefix, c.name, c.suffix);
        c.full = match c.with_path {
            true => format!("{}{}", self.sheet_names[c.sheet], c.short),
            false => c.short.clone(),
        };
    }

    pub fn set_suffix(&mut self, id: ConnId, suffix: String) {
        self.get(id).suffix = suffix;
        self.rename(id);
    }

    /// Takes the name apart, and creates the members if it is one of a bus.
    pub fn set_label(&mut self, id: ConnId, label: &str) {
        self.set_label_inside(id, label, &mut Vec::new());
    }

    fn set_label_inside(&mut self, id: ConnId, label: &str, inside: &mut Vec<String>) {
        let (sheet, with_path, prefix) = {
            let c = self.get(id);
            c.name = label.to_owned();
            c.local_name = label.to_owned();
            c.local_prefix = c.prefix.clone();
            c.members.clear();
            c.carries = Carries::Net;
            (c.sheet, c.with_path, c.prefix.clone())
        };
        let plain = unescape(label);
        let mut members = Vec::new();
        if let Some(names) = bus::vector(&plain) {
            for (i, name) in names.iter().enumerate() {
                let m = self.member(sheet, with_path, &prefix, escape_net_name(name));
                self.get(m).vector_index = i;
                members.push(m);
            }
            self.get(id).carries = Carries::Vector;
        } else if let Some((bus_prefix, names)) = bus::group(&plain) {
            let prefix = match bus_prefix.is_empty() {
                true => String::new(),
                false => format!("{bus_prefix}."),
            };
            for name in names {
                match self.alias(&name) {
                    None => {
                        let m = self.member(sheet, with_path, &prefix, String::new());
                        self.set_label_inside(m, &escape_net_name(&name), inside);
                        members.push(m);
                    }
                    // An alias inside itself is just a name.
                    Some(alias) if inside.contains(&alias.name) => {
                        let name = escape_net_name(&alias.name);
                        members.push(self.member(sheet, with_path, &prefix, name));
                    }
                    Some(alias) => {
                        inside.push(alias.name.clone());
                        for name in &alias.members {
                            let m = self.member(sheet, with_path, &prefix, String::new());
                            self.set_label_inside(m, &escape_net_name(name), inside);
                            members.push(m);
                        }
                        inside.pop();
                    }
                }
            }
            let c = self.get(id);
            c.carries = Carries::Group;
            c.bus_prefix = bus_prefix;
        }
        self.get(id).members = members;
        self.rename(id);
    }

    fn member(&mut self, sheet: usize, with_path: bool, prefix: &str, name: String) -> ConnId {
        let id = self.blank(sheet, with_path);
        let c = self.get(id);
        c.prefix = prefix.to_owned();
        c.local_prefix = prefix.to_owned();
        c.local_name = name.clone();
        c.name = name;
        self.rename(id);
        id
    }

    fn alias(&self, member: &str) -> Option<&'a BusAlias> {
        let plain = unescape(member).replace("\\ ", " ");
        self.aliases
            .iter()
            .copied()
            .find(|a| a.name == member || a.name == plain)
    }

    /// Makes `to` carry what `from` carries. The names on the sheet stay, so that the members of
    /// a bus can still be found by them.
    pub fn take_over(&mut self, to: ConnId, from: ConnId) {
        if to == from {
            return;
        }
        let source = self[from].clone();
        let c = self.get(to);
        let before = c.carries;
        c.carries = source.carries;
        c.with_path = source.with_path;
        c.sheet = source.sheet;
        c.name = source.name;
        c.prefix = source.prefix;
        c.suffix = source.suffix;
        if c.local_name.is_empty() {
            c.local_name = source.local_name;
            c.local_prefix = source.local_prefix;
        }
        let mine = c.members.clone();
        self.rename(to);
        if source.carries == Carries::Net {
            return;
        }
        if before != source.carries || mine.is_empty() {
            let copies = source.members.iter().map(|&m| self.copy(m)).collect();
            self.get(to).members = copies;
        } else if before == Carries::Vector {
            for (mine, theirs) in mine.into_iter().zip(source.members) {
                self.take_over(mine, theirs);
            }
        } else {
            for m in mine {
                let same = |&&t: &&ConnId| self[t].local_name == self[m].local_name;
                if let Some(&theirs) = source.members.iter().find(same) {
                    self.take_over(m, theirs);
                }
            }
        }
    }

    pub fn copy(&mut self, id: ConnId) -> ConnId {
        let mut c = self[id].clone();
        c.members = c.members.iter().map(|&m| self.copy(m)).collect();
        self.all.push(c);
        ConnId(self.all.len() as u32 - 1)
    }

    /// The member of `bus` that `wanted`, a member of the same bus on another sheet, stands for.
    pub fn find_member(&self, bus: ConnId, wanted: ConnId) -> Option<ConnId> {
        let wanted = &self[wanted];
        let bus = &self[bus];
        match bus.carries {
            Carries::Net => None,
            // The name of the bus can differ between sheets, so the position counts.
            Carries::Vector => {
                let same = |&&m: &&ConnId| self[m].vector_index == wanted.vector_index;
                bus.members.iter().find(same).copied()
            }
            Carries::Group => {
                let flat = || {
                    bus.members.iter().flat_map(|m| match self[*m].carries {
                        Carries::Vector => self[*m].members.as_slice(),
                        _ => std::slice::from_ref(m),
                    })
                };
                flat()
                    .find(|&&m| self[m].local_name == wanted.local_name)
                    .or_else(|| flat().nth(wanted.vector_index))
                    .copied()
            }
        }
    }

    /// Whether every net of the bus `a` is also one of the bus `b`.
    pub fn is_within(&self, a: ConnId, b: ConnId) -> bool {
        let names = |id: ConnId| -> Vec<String> {
            self[id]
                .members
                .iter()
                .map(|&m| self[m].full_local_name())
                .collect()
        };
        let all = names(b);
        names(a).iter().all(|n| all.contains(n))
    }
}
