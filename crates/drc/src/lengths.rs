//! How long connections are, how much they differ in it, and how many vias they have.

use crate::describe::place;
use crate::{Kind, chains};
use crate::numbers::Unit;
use crate::report::Report;
use crate::site::Site;
use ecad_board::NetId;
use ecad_connect::{Length, Lengths};
use ecad_finding::Finding;
use ecad_geom::Nm;
use ecad_rules::{self as rules, Constraint, Item, Limit, Range, Rule, Severity};
use ecad_sexpr::NodeId;
use rayon::prelude::*;
use std::collections::{BTreeMap, HashMap};

/// The kinds of rules that are about whole connections.
const KINDS: [rules::Kind; 6] = [
    rules::Kind::Length,
    rules::Kind::NetChainLength,
    rules::Kind::StubLength,
    rules::Kind::ReturnPath,
    rules::Kind::Skew,
    rules::Kind::ViaCount,
];

/// The items of one net that a rule is about.
pub(crate) struct Connection<'a> {
    pub net: NetId,
    pub name: &'a str,
    /// In an order that does not change.
    pub items: Vec<Item<'a>>,
    pub length: Length,
}

/// A rule and what it applies to, by the names of the nets.
pub(crate) struct Ruled<'a> {
    pub rule: &'a Rule,
    pub connections: Vec<Connection<'a>>,
}

impl<'a> Ruled<'a> {
    /// What the rule says about something, unless its findings are not wanted.
    pub fn limit(&self, kind: rules::Kind) -> Option<(Limit<'a>, &'a Constraint)> {
        let constraint = self.rule.constraints.iter().find(|c| c.kind == kind)?;
        let limit = Limit {
            range: constraint.range,
            options: constraint.options,
            constraint: Some(constraint),
            ..Limit::of(kind, self.rule)
        };
        (self.rule.severity != Severity::Ignore).then_some((limit, constraint))
    }
}

/// All rules about connections, with what they apply to.
fn ruled<'a>(site: &Site<'a>, lengths: &Lengths) -> Vec<Ruled<'a>> {
    let kinds: Vec<_> = KINDS.into_iter().filter(|&k| site.rules.has(k)).collect();
    if kinds.is_empty() {
        return Vec::new();
    }
    let rules_of = |&item: &Item<'a>| {
        let layer = item.main_layer(site.board);
        let limits = kinds.iter().filter_map(move |&k| site.check.eval(k, item, None, layer));
        let mut found: Vec<&'a Rule> = Vec::new();
        for rule in limits.filter_map(|l| l.rule) {
            if !found.iter().any(|r| std::ptr::eq(*r, rule)) {
                found.push(rule);
            }
        }
        found.into_iter().map(move |r| (r, item))
    };
    let is_copper = |i: &Item| !(i.layers(site.board) & site.copper).is_empty();
    let all: Vec<Item> = site.tracks.iter().copied().chain(site.pads()).filter(is_copper).collect();
    let all: Vec<(&Rule, Item)> = all.par_iter().with_min_len(64).flat_map_iter(rules_of).collect();
    let mut by_rule: HashMap<*const Rule, BTreeMap<NetId, Vec<Item>>> = HashMap::new();
    for (rule, item) in all {
        by_rule.entry(rule).or_default().entry(item.net().unwrap_or(NetId::NONE)).or_default().push(item);
    }
    let connection = |(net, mut items): (NetId, Vec<Item<'a>>)| {
        items.sort_by_cached_key(|i| site.id(*i));
        Connection { net, name: site.net_name(net), length: lengths.of(&items), items }
    };
    let ruled = site.rules.all().iter().filter_map(|rule| {
        let nets: Vec<_> = by_rule.remove(&std::ptr::from_ref(rule))?.into_iter().collect();
        let mut connections: Vec<Connection> = nets.into_par_iter().map(connection).collect();
        connections.sort_by_key(|c| c.name);
        Some(Ruled { rule, connections })
    });
    ruled.collect()
}

/// Some copper that is measured as one, such as the tracks, vias and pads of a net.
#[derive(Clone, PartialEq, Debug)]
pub struct Stretch {
    pub net: NetId,
    pub items: Vec<NodeId>,
    pub length: Length,
}

/// What a rule about lengths compares.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Compared {
    /// Each connection with the range.
    Each,
    /// Each connection with the longest one. The range is how much shorter it may be.
    All,
    /// The two lines of each pair.
    Pairs,
}

/// A rule about how long connections are, and all that it applies to.
#[derive(Clone, PartialEq, Debug)]
pub struct LengthRule {
    pub title: String,
    pub compared: Compared,
    pub range: Range,
    /// The range is in attoseconds, not in nanometres.
    pub is_time: bool,
    pub stretches: Vec<Stretch>,
}

pub(crate) fn rules(site: &Site) -> Vec<LengthRule> {
    let lengths = Lengths::new(site.network, site.rules);
    let mut found = Vec::new();
    for ruled in ruled(site, &lengths) {
        for kind in [rules::Kind::Length, rules::Kind::Skew] {
            let Some((limit, _)) = ruled.limit(kind) else { continue };
            let compared = match kind {
                rules::Kind::Length => Compared::Each,
                _ if limit.options.within_pairs => Compared::Pairs,
                _ => Compared::All,
            };
            let stretch = |c: &Connection| Stretch {
                net: c.net,
                items: c.items.iter().filter_map(|i| i.node()).collect(),
                length: c.length,
            };
            found.push(LengthRule {
                title: limit.title(),
                compared,
                range: limit.range,
                is_time: limit.options.is_time,
                stretches: ruled.connections.iter().map(stretch).collect(),
            });
        }
    }
    found
}

/// How long some tracks, vias and pads are together.
pub(crate) fn measure(site: &Site, items: &[Vec<NodeId>]) -> Vec<Length> {
    let lengths = Lengths::new(site.network, site.rules);
    let all = site.tracks.iter().copied().chain(site.pads());
    let by_node: HashMap<NodeId, Item> = all.filter_map(|i| Some((i.node()?, i))).collect();
    let length = |nodes: &Vec<NodeId>| {
        lengths.of(&nodes.iter().filter_map(|n| by_node.get(n).copied()).collect::<Vec<_>>())
    };
    items.par_iter().map(length).collect()
}

pub(crate) fn lengths(site: &Site) -> Vec<Finding<Kind>> {
    let mut report = Report::new(site);
    let lengths = Lengths::new(site.network, site.rules);
    let mut known = chains::Known::default();
    for ruled in ruled(site, &lengths) {
        chains::check(&mut report, &lengths, &ruled, &mut known);
        if let Some((limit, _)) = ruled.limit(rules::Kind::Length) {
            for c in &ruled.connections {
                let measured = if limit.options.is_time { c.length.delay.total() } else { c.length.total() };
                length(&mut report, &limit, measured as f64, &c.items);
            }
        }
        if let Some((limit, _)) = ruled.limit(rules::Kind::Skew) {
            if limit.options.within_pairs {
                pairs(site, &ruled.connections).iter().for_each(|p| skews(&mut report, &limit, p));
            } else {
                skews(&mut report, &limit, &ruled.connections.iter().collect::<Vec<_>>());
            }
        }
        if let Some((limit, _)) = ruled.limit(rules::Kind::ViaCount) {
            ruled.connections.iter().for_each(|c| via_count(&mut report, &limit, c));
        }
    }
    report.found
}

/// A length or time that is out of range.
pub(crate) fn length<'a>(report: &mut Report<'_, 'a>, limit: &Limit<'a>, measured: f64, items: &[Item<'a>]) {
    let range = &limit.range;
    let (name, wanted) = match (range.min, range.max) {
        (Some(min), _) if measured < f64::from(min) => ("min", min),
        (_, Some(max)) if measured > f64::from(max) => ("max", max),
        _ => return,
    };
    let unit = if limit.options.is_time { Unit::Ps } else { Unit::Mm };
    let [to_have, is] = unit.pair(f64::from(wanted), measured);
    let detail = format!("({} {name} length {to_have}; actual {is})", limit.title());
    add(report, Kind::LengthOutOfRange, limit, &detail, wanted, measured.round() as i64, items);
}

/// Adds a finding at the first of its items.
fn add<'a>(
    report: &mut Report<'_, 'a>,
    kind: Kind,
    limit: &Limit<'a>,
    detail: &str,
    wanted: Nm,
    actual: i64,
    items: &[Item<'a>],
) -> Option<()> {
    let first = *items.first()?;
    let layer = first.main_layer(report.site.board);
    let found = report.add(kind, Some(limit), detail, place(first), layer, items)?;
    if limit.options.is_length {
        (found.wanted, found.actual) = (Some(wanted), Nm::try_from(actual).ok());
    }
    Some(())
}

/// The connections whose nets make a differential pair, two by two.
fn pairs<'c, 'a>(site: &Site<'a>, all: &'c [Connection<'a>]) -> Vec<[&'c Connection<'a>; 2]> {
    let mut by_net: BTreeMap<NetId, &Connection> = all.iter().map(|c| (c.net, c)).collect();
    let mut pairs = Vec::new();
    while let Some((net, first)) = by_net.pop_first() {
        let other = site.rules.coupled_net(net).and_then(|n| by_net.remove(&n));
        pairs.extend(other.map(|other| [first, other]));
    }
    pairs
}

/// Compares connections with the longest of them.
fn skews<'a>(report: &mut Report<'_, 'a>, limit: &Limit<'a>, all: &[&Connection<'a>]) {
    let is_time = limit.options.is_time;
    let unit = if is_time { Unit::Ps } else { Unit::Mm };
    let measured = |c: &Connection| if is_time { c.length.delay.total() } else { c.length.total() };
    // The first one if several are as long.
    let Some(longest) = all.iter().copied().rev().max_by_key(|c| measured(c)) else { return };
    let target = measured(longest);
    for c in all {
        let skew = measured(c) - target;
        let (name, wanted) = match (limit.range.min, limit.range.max) {
            (_, Some(max)) if -skew > i64::from(max) => ("max", max),
            (Some(min), _) if -skew < i64::from(min) && c.net != longest.net => ("min", min),
            _ => continue,
        };
        let [to_have, is, longest_is, own] =
            [i64::from(wanted), skew, target, measured(c)].map(|v| unit.write(v as f64));
        let detail = format!(
            "({} {name} skew {to_have}; actual {is}; target net length {longest_is} (from {}); actual {own})",
            limit.title(),
            longest.name,
        );
        add(report, Kind::SkewOutOfRange, limit, &detail, wanted, skew, &c.items);
    }
}

fn via_count<'a>(report: &mut Report<'_, 'a>, limit: &Limit<'a>, c: &Connection<'a>) {
    let count = c.length.via_count;
    let is_beyond = |limit: Option<Nm>, order| limit.filter(|&l| (count as i64).cmp(&i64::from(l)) == order);
    let too_many = is_beyond(limit.range.max, std::cmp::Ordering::Greater);
    let too_few = is_beyond(limit.range.min, std::cmp::Ordering::Less);
    let (word, name, wanted) = match (too_many, too_few) {
        (Some(max), _) => ("many", "max", max),
        (_, Some(min)) => ("few", "min", min),
        _ => return,
    };
    let Some(&first) = c.items.first() else { return };
    let layer = first.main_layer(report.site.board);
    let message =
        format!("Too {word} vias on a connection ({} {name} count {wanted}; actual {count})", limit.title());
    if let Some(found) = report.add(Kind::TooManyVias, Some(limit), "", place(first), layer, &c.items) {
        found.message = message;
    }
}
