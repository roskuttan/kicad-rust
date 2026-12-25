//! Net classes, and which net has which.

use crate::bus::for_each_member;
use crate::pattern::{NetPattern, matches};
use ecad_geom::Nm;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

pub const DEFAULT: &str = "Default";

/// The sizes a net class can set.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Size {
    Clearance,
    TrackWidth,
    ViaDiameter,
    ViaDrill,
    MicroviaDiameter,
    MicroviaDrill,
    PairWidth,
    PairGap,
    PairViaGap,
    WireWidth,
    BusWidth,
}

const MIL: Nm = 25_400;

impl Size {
    pub const ALL: [Size; 11] = [
        Size::Clearance,
        Size::TrackWidth,
        Size::ViaDiameter,
        Size::ViaDrill,
        Size::MicroviaDiameter,
        Size::MicroviaDrill,
        Size::PairWidth,
        Size::PairGap,
        Size::PairViaGap,
        Size::WireWidth,
        Size::BusWidth,
    ];

    /// The name in project files.
    pub(crate) fn key(self) -> &'static str {
        match self {
            Size::Clearance => "clearance",
            Size::TrackWidth => "track_width",
            Size::ViaDiameter => "via_diameter",
            Size::ViaDrill => "via_drill",
            Size::MicroviaDiameter => "microvia_diameter",
            Size::MicroviaDrill => "microvia_drill",
            Size::PairWidth => "diff_pair_width",
            Size::PairGap => "diff_pair_gap",
            Size::PairViaGap => "diff_pair_via_gap",
            Size::WireWidth => "wire_width",
            Size::BusWidth => "bus_width",
        }
    }

    /// Project files give sizes for schematics in mils and the others in millimetres.
    pub(crate) fn unit(self) -> Nm {
        match self {
            Size::WireWidth | Size::BusWidth => MIL,
            _ => 1_000_000,
        }
    }

    fn default(self) -> Nm {
        match self {
            Size::Clearance | Size::TrackWidth | Size::PairWidth => 200_000,
            Size::ViaDiameter => 600_000,
            Size::ViaDrill | Size::MicroviaDiameter => 300_000,
            Size::MicroviaDrill => 100_000,
            Size::PairGap | Size::PairViaGap => 250_000,
            Size::WireWidth => 6 * MIL,
            Size::BusWidth => 12 * MIL,
        }
    }
}

/// A net class, or several that apply to a net together.
#[derive(Clone, PartialEq, Debug)]
pub struct NetClass {
    /// The names of all parts joined with commas.
    pub name: String,
    /// The classes this one is made of, the most important first. Only itself for a plain class.
    pub parts: Vec<Arc<str>>,
    /// Lower numbers win.
    pub priority: i32,
    /// Values with the plain class each comes from.
    sizes: [Option<(Nm, Arc<str>)>; Size::ALL.len()],
    tuning_profile: Option<(String, Arc<str>)>,
}

impl NetClass {
    pub fn new(name: &str) -> NetClass {
        NetClass {
            name: name.to_owned(),
            parts: vec![name.into()],
            priority: -1,
            sizes: [const { None }; Size::ALL.len()],
            tuning_profile: None,
        }
    }

    /// The default class as it is before anyone changes it.
    pub fn default_class() -> NetClass {
        NetClass::with_defaults(DEFAULT)
    }

    pub(crate) fn with_defaults(name: &str) -> NetClass {
        let mut class = NetClass::new(name);
        for size in Size::ALL {
            class.set(size, size.default());
        }
        class
    }

    pub fn get(&self, size: Size) -> Option<Nm> {
        self.sizes[size as usize].as_ref().map(|(v, _)| *v)
    }

    /// The plain class that a value comes from.
    pub fn source(&self, size: Size) -> &str {
        self.sizes[size as usize].as_ref().map_or(&self.name, |(_, from)| from)
    }

    pub fn set(&mut self, size: Size, value: Nm) {
        self.sizes[size as usize] = Some((value, self.name.as_str().into()));
    }

    pub fn tuning_profile(&self) -> Option<&str> {
        self.tuning_profile.as_ref().map(|(p, _)| p.as_str())
    }

    pub fn set_tuning_profile(&mut self, name: &str) {
        let from = self.name.as_str().into();
        self.tuning_profile = (!name.is_empty()).then(|| (name.to_owned(), from));
    }

    /// Whether a part's name fits a pattern with `*` and `?`.
    pub fn has_part(&self, pattern: &str) -> bool {
        self.parts.iter().any(|p| matches(pattern, p))
    }

    /// How KiCad writes the name for people.
    pub fn display_name(&self) -> String {
        match &self.parts[..] {
            [a, b] => format!("{a} and {b}"),
            [a, b, c] => format!("{a}, {b} and {c}"),
            [a, b, rest @ ..] if !rest.is_empty() => format!("{a}, {b} and {} more", rest.len()),
            _ => self.name.clone(),
        }
    }

    /// Puts classes together, the most important first. What none of them sets comes from the
    /// default class, which then counts as one of them.
    fn combine(mut classes: Vec<Arc<NetClass>>, default: &Arc<NetClass>) -> Arc<NetClass> {
        classes.sort_by(|a, b| a.priority.cmp(&b.priority).then_with(|| a.name.cmp(&b.name)));
        let mut all = NetClass::new("");
        for class in classes.iter().rev() {
            for (to, from) in all.sizes.iter_mut().zip(&class.sizes) {
                if from.is_some() {
                    to.clone_from(from);
                }
            }
            if class.tuning_profile.is_some() {
                all.tuning_profile.clone_from(&class.tuning_profile);
            }
        }
        let mut uses_default = false;
        for size in Size::ALL {
            let i = size as usize;
            if all.sizes[i].is_none() && size != Size::PairViaGap {
                all.sizes[i].clone_from(&default.sizes[i]);
                uses_default = true;
            }
        }
        if all.tuning_profile.is_none() && default.tuning_profile.is_some() {
            all.tuning_profile.clone_from(&default.tuning_profile);
            uses_default = true;
        }
        if uses_default {
            classes.push(default.clone());
        }
        if classes.len() == 1 {
            return classes.remove(0);
        }
        all.parts = classes.iter().map(|c| c.parts[0].clone()).collect();
        all.name = all.parts.join(",");
        Arc::new(all)
    }
}

/// A project's net classes and what assigns nets to them.
#[derive(Clone, Debug)]
pub struct NetClasses {
    pub default: Arc<NetClass>,
    pub classes: BTreeMap<String, Arc<NetClass>>,
    /// Classes given to a net by its name, as from labels in the schematic.
    pub assignments: HashMap<String, BTreeSet<String>>,
    patterns: Vec<(NetPattern, String)>,
    /// Which kind of chain a net chain is, for `inNetChainClass`.
    pub chain_classes: HashMap<String, String>,
    /// The net class that a net chain gives its nets.
    pub chain_net_classes: HashMap<String, String>,
}

impl Default for NetClasses {
    fn default() -> Self {
        let mut default = NetClass::default_class();
        default.priority = i32::MAX;
        NetClasses {
            default: default.into(),
            classes: BTreeMap::new(),
            assignments: HashMap::new(),
            patterns: Vec::new(),
            chain_classes: HashMap::new(),
            chain_net_classes: HashMap::new(),
        }
    }
}

impl NetClasses {
    pub fn insert(&mut self, class: NetClass) {
        if class.name == DEFAULT {
            self.default = class.into();
        } else {
            self.classes.insert(class.name.clone(), class.into());
        }
    }

    pub fn has(&self, name: &str) -> bool {
        self.classes.contains_key(name)
    }

    /// Gives a class to the nets that fit a pattern. A bus stands for its members.
    pub fn assign(&mut self, pattern: &str, class: &str) {
        for_each_member(pattern, &mut |member| {
            if !self.patterns.iter().any(|(p, c)| p.text() == member && c == class) {
                self.patterns.push((NetPattern::new(member), class.to_owned()));
            }
        });
    }

    pub(crate) fn clear_patterns(&mut self) {
        self.patterns.clear();
    }

    /// The class of each net. `chain` tells the name of the net chain that a net is in.
    pub fn resolve<'n>(
        &self,
        nets: impl Iterator<Item = &'n str>,
        chain: impl Fn(&str) -> Option<&'n str>,
    ) -> Vec<Arc<NetClass>> {
        // One object for each combination, however many nets have it.
        let mut combined: HashMap<BTreeSet<&str>, Arc<NetClass>> = HashMap::new();
        nets.map(|net| {
            let mut names = self.names_for(net);
            let by_chain = chain(net).and_then(|c| self.chain_net_classes.get(c));
            names.extend(by_chain.filter(|c| self.has(c)).map(String::as_str));
            self.combined(names, &mut combined).or_else(|| self.of_bus(net)).unwrap_or_else(|| self.default.clone())
        })
        .collect()
    }

    fn names_for(&self, net: &str) -> BTreeSet<&str> {
        if net.is_empty() {
            return BTreeSet::new();
        }
        let given = self.assignments.get(net).into_iter().flatten().map(String::as_str);
        let fitting = self.patterns.iter().filter(|(p, _)| p.matches(net)).map(|(_, c)| c.as_str());
        given.chain(fitting).collect()
    }

    fn combined<'s>(
        &'s self,
        names: BTreeSet<&'s str>,
        known: &mut HashMap<BTreeSet<&'s str>, Arc<NetClass>>,
    ) -> Option<Arc<NetClass>> {
        if names.is_empty() {
            return None;
        }
        if let Some(class) = known.get(&names) {
            return Some(class.clone());
        }
        let classes = names.iter().map(|&name| self.find_or_make(name)).collect();
        let class = NetClass::combine(classes, &self.default);
        known.insert(names, class.clone());
        Some(class)
    }

    /// A class that is used but not set up still has a name that rules can ask for.
    fn find_or_make(&self, name: &str) -> Arc<NetClass> {
        if name == DEFAULT {
            return self.default.clone();
        }
        self.classes.get(name).cloned().unwrap_or_else(|| {
            let mut class = NetClass::new(name);
            class.priority = i32::MAX - 1;
            class.into()
        })
    }

    /// A net with a bus's name has the class of the members, if they agree.
    fn of_bus(&self, net: &str) -> Option<Arc<NetClass>> {
        let mut shared: Option<Arc<NetClass>> = None;
        let mut agree = true;
        for_each_member(net, &mut |member| {
            if member == net || !agree {
                return;
            }
            let class = self
                .combined(self.names_for(member), &mut HashMap::new())
                .unwrap_or_else(|| self.default.clone());
            agree = shared.as_ref().is_none_or(|s| s.name == class.name);
            shared.get_or_insert(class);
        });
        shared.filter(|s| agree && s.name != DEFAULT)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn class(name: &str, priority: i32, sizes: &[(Size, Nm)]) -> NetClass {
        let mut c = NetClass::new(name);
        c.priority = priority;
        sizes.iter().for_each(|&(s, v)| c.set(s, v));
        c
    }

    fn resolve(classes: &NetClasses, net: &str) -> Arc<NetClass> {
        classes.resolve([net].into_iter(), |_| None).remove(0)
    }

    #[test]
    fn combines_by_priority() {
        let mut all = NetClasses::default();
        all.insert(class("Power", 1, &[(Size::Clearance, 400_000), (Size::TrackWidth, 500_000)]));
        all.insert(class("Fast", 0, &[(Size::Clearance, 100_000)]));
        all.assign("V*", "Power");
        all.assign("VF", "Fast");
        let both = resolve(&all, "VF");
        assert_eq!(both.name, "Fast,Power,Default");
        assert_eq!(both.display_name(), "Fast, Power and Default");
        assert_eq!((both.get(Size::Clearance), both.source(Size::Clearance)), (Some(100_000), "Fast"));
        assert_eq!((both.get(Size::TrackWidth), both.source(Size::TrackWidth)), (Some(500_000), "Power"));
        assert_eq!((both.get(Size::ViaDrill), both.source(Size::ViaDrill)), (Some(300_000), "Default"));
        assert_eq!(resolve(&all, "GND").name, "Default");
        assert_eq!(resolve(&all, "").name, "Default");
    }

    #[test]
    fn complete_class_stands_alone() {
        let mut all = NetClasses::default();
        all.insert(class("Full", 0, &Size::ALL.map(|s| (s, 1000))));
        all.assign("A[0..1]", "Full");
        all.assign("B", "Missing");
        assert_eq!(resolve(&all, "A1").name, "Full");
        assert_eq!(resolve(&all, "A[0..1]").name, "Full");
        assert_eq!(resolve(&all, "B").name, "Missing,Default");
    }
}
