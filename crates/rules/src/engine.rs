//! Finds what applies to actual items. Follows KiCad's `DRC_ENGINE`: the last rule that fits wins,
//! wishes of single pads and footprints come first, and those of zones last.

use std::borrow::Cow;
use crate::context::{Context, zone_name};
use crate::dru::{self, RuleError};
use crate::expr::{Expr, Units};
use crate::implicit;
use crate::item::Item;
use crate::kind::Kind;
use crate::known::Known;
use crate::local::ZoneConnection;
use crate::netclass::NetClass;
use crate::pattern::starts_ignoring_case;
use crate::property::Property;
use crate::settings::{Settings, TuningProfile};
use crate::rule::{Constraint, Disallow, Limit, Rule, Source};
use crate::shapes::{Part, Shapes};
use crate::sort::{MANY, Sieve, Sort, Sorts};
use crate::value::PropertyValue;
use ecad_board::{Board, Footprint, Layer, LayerSet, NetId, Pad, PadKind, ViaKind, Zone};
use ecad_geom::{Nm, round};
use ecad_project::{expand, has_variable};
use ecad_sexpr::NodeId;
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

/// All rules of a board, ready to be asked.
#[derive(Debug)]
pub struct Rules {
    pub settings: Settings,
    /// Why the rule file was dropped. The board's own rules apply alone then.
    pub error: Option<RuleError>,
    known: Known,
    all: Vec<Rule>,
    /// Constraints in the order of their rules, by the number of their kind.
    by_kind: Vec<Vec<Entry>>,
    /// The clearance rule of each net class, by its number.
    class_clearances: Vec<Option<usize>>,
    /// Whether the clearance between two nets only depends on their classes.
    plain_clearances: bool,
    /// The nets that a pad or drawing of a net tie joins on purpose.
    net_ties: HashMap<NodeId, Vec<NetId>>,
}

#[derive(Clone, Copy, Debug)]
struct Entry {
    rule: usize,
    constraint: usize,
    /// Set for the rules that a net class makes. They only matter if an item is in it.
    class: Option<u32>,
}

/// An entry that may apply to two items of some sort.
#[derive(Clone, Copy, Debug)]
struct Left {
    entry: Entry,
    /// Whether its condition holds anyway.
    is_sure: bool,
}

/// KiCad caps clearances here so that sums of them fit.
const LARGEST_CLEARANCE: Nm = 500_000_000;

impl Rules {
    /// Reads the project and the rule file next to a board.
    pub fn load(board: &Board, shapes: &dyn Shapes) -> Rules {
        if let Some(text) = &board.beside.rules {
            return Rules::new(board, Settings::of(board), Some(text), shapes);
        }
        let file = board.path.with_extension("kicad_dru");
        let text = std::fs::read(file).ok().filter(|_| !board.path.as_os_str().is_empty());
        let text = text.map(|t| String::from_utf8_lossy(&t).into_owned());
        Rules::new(board, Settings::of(board), text.as_deref(), shapes)
    }

    /// `text` is what a rule file holds.
    pub fn new(board: &Board, settings: Settings, text: Option<&str>, shapes: &dyn Shapes) -> Rules {
        let mut known = Known::new(board, &settings);
        assign_component_classes(board, &settings, &mut known, shapes);
        let implicit::Implicit { rules: mut all, has_pair_clearances } =
            implicit::rules(board, &settings, known.nets.classes());
        let mut error = None;
        match text.map(|t| dru::parse(&fill_in(t, board), &known.layer_names)) {
            Some(Ok(mut custom)) => all.append(&mut custom),
            Some(Err(e)) => error = Some(e),
            None => {}
        }
        for condition in all.iter_mut().filter_map(|r| r.condition.as_mut()) {
            condition.cheap_first();
        }

        let kinds = Kind::ALL.iter().map(|k| *k as usize).max().unwrap_or(0) + 1;
        let mut by_kind = vec![Vec::new(); kinds];
        let mut class_clearances = vec![None; known.nets.class_count()];
        for (rule, r) in all.iter().enumerate() {
            let class = match &r.source {
                Source::NetClass(name) => Some(known.nets.class_number(name).unwrap_or(u32::MAX)),
                _ => None,
            };
            for (constraint, c) in r.constraints.iter().enumerate() {
                by_kind[c.kind as usize].push(Entry { rule, constraint, class });
                let is_general = c.kind == Kind::Clearance && c.range.opt.is_none();
                if let Some(slot) = class.and_then(|c| class_clearances.get_mut(c as usize))
                    && is_general
                    && slot.is_none()
                {
                    *slot = Some(rule);
                }
            }
        }
        let is_custom = |e: &Entry| all[e.rule].is_custom();
        let plain_clearances =
            !has_pair_clearances && !by_kind[Kind::Clearance as usize].iter().any(is_custom);
        let net_ties = net_ties(board, &known, shapes);
        Rules {
            settings,
            error,
            known,
            all,
            by_kind,
            class_clearances,
            plain_clearances,
            net_ties,
        }
    }

    /// The board's own rules, then those of the rule file.
    pub fn all(&self) -> &[Rule] {
        &self.all
    }

    /// The pads that conditions ask for a way between, see [`crate::Shapes::on_path`].
    pub fn ways(&self) -> Vec<(String, String)> {
        let mut all: Vec<_> = self.all.iter().filter_map(|r| r.condition.as_ref()).flat_map(Expr::ways).collect();
        all.sort();
        all.dedup();
        all
    }

    pub fn has(&self, kind: Kind) -> bool {
        !self.by_kind[kind as usize].is_empty()
    }

    /// Whether the user wrote a rule of this kind.
    pub fn has_custom(&self, kind: Kind) -> bool {
        self.by_kind[kind as usize].iter().any(|e| self.all[e.rule].is_custom())
    }

    /// Whether what rules say about something can depend on outlines.
    pub fn needs_shapes(&self, kind: Kind) -> bool {
        self.by_kind[kind as usize].iter().map(|e| &self.all[e.rule]).any(|r| {
            matches!(r.source, Source::Keepout(_)) || r.condition.as_ref().is_some_and(Expr::needs_shapes)
        })
    }


    /// Whether what rules say about two items depends on more than their nets.
    pub fn needs_items(&self, kind: Kind) -> bool {
        let mut rules = self.by_kind[kind as usize].iter().map(|e| &self.all[e.rule]);
        rules.any(|r| r.condition.as_ref().is_some_and(Expr::needs_items))
    }

    /// Whether what rules say about something can change when an item only moves.
    pub fn needs_place(&self, kind: Kind) -> bool {
        let mut rules = self.by_kind[kind as usize].iter().map(|e| &self.all[e.rule]);
        rules.any(|r| r.condition.as_ref().is_some_and(Expr::needs_place))
    }

    pub fn net_class(&self, net: NetId) -> &NetClass {
        self.known.nets.class(net)
    }

    /// The other net of a differential pair.
    pub fn coupled_net(&self, net: NetId) -> Option<NetId> {
        self.known.nets.pair(net)?.other_net
    }

    /// The two nets of a differential pair, the positive one first.
    pub fn pair(&self, net: NetId) -> Option<[NetId; 2]> {
        let pair = self.known.nets.pair(net)?;
        let other = pair.other_net?;
        Some(if pair.is_positive { [net, other] } else { [other, net] })
    }

    /// The net chain that a net is in: a signal that goes on behind a resistor, say.
    pub fn net_chain(&self, net: NetId) -> Option<&str> {
        self.known.nets.chain(net).map(|c| c.0)
    }

    /// How fast signals are on a net, if its class says so.
    pub fn tuning_profile(&self, net: NetId) -> Option<&TuningProfile> {
        let name = self.net_class(net).tuning_profile()?;
        self.settings.tuning_profiles.iter().rev().find(|p| p.name == name)
    }

    pub fn component_classes(&self, f: &Footprint) -> &[String] {
        self.known.classes_of(f)
    }

    /// Groups of pads, by number, that a footprint joins on purpose.
    pub fn net_ties(&self, f: &Footprint) -> &[Vec<String>] {
        self.known.locals.footprint(f).map_or(&[], |l| &l.net_ties)
    }

    /// The pads that a net tie joins on purpose, this one included. Other pads have none.
    pub fn tied_pads<'f>(&self, f: &'f Footprint, pad: &Pad) -> Vec<&'f Pad> {
        let groups = self.known.locals.footprint(f).map_or(&[][..], |l| &l.net_ties);
        let Some(own) = tie_of(groups, pad) else { return Vec::new() };
        f.pads.iter().filter(|p| tie_of(groups, p) == Some(own)).collect()
    }

    /// The nets that a pad or drawing of a net tie joins on purpose.
    pub fn joined_nets(&self, item: Item) -> &[NetId] {
        item.node().and_then(|n| self.net_ties.get(&n)).map_or(&[], Vec::as_slice)
    }

    /// The largest minimum that rules of a kind ask for. `None` if they ask for nothing.
    pub fn worst(&self, kind: Kind) -> Option<Nm> {
        let min = |e: &Entry| self.all[e.rule].constraints[e.constraint].range.min;
        self.by_kind[kind as usize].iter().filter_map(min).max().filter(|&m| m > 0)
    }

    /// All minimums that rules of a kind ask for, from small to large.
    pub fn minimums(&self, kind: Kind) -> Vec<Nm> {
        let min = |e: &Entry| self.all[e.rule].constraints[e.constraint].range.min;
        let mut all: Vec<Nm> = self.by_kind[kind as usize].iter().filter_map(min).collect();
        all.sort_unstable();
        all.dedup();
        all
    }

    /// The name that people gave a layer, else its own.
    pub fn layer_name(&self, layer: Layer) -> &str {
        self.known.layer_names.of(layer)
    }

    /// The largest distance that some rule, zone or pad asks for. Things further apart than this
    /// cannot be too close.
    pub fn worst_clearance(&self, board: &Board) -> Nm {
        let setup = &self.settings.setup;
        let general = [setup.clearance, setup.hole_clearance, setup.hole_to_hole, setup.edge_clearance];
        let kinds = [
            Kind::Clearance,
            Kind::PhysicalClearance,
            Kind::PhysicalHoleClearance,
            Kind::HoleClearance,
            Kind::EdgeClearance,
            Kind::HoleToHole,
        ];
        let ruled = kinds.iter().flat_map(|&k| &self.by_kind[k as usize]);
        let ruled = ruled.filter_map(|e| self.all[e.rule].constraints[e.constraint].range.min);
        let ruled = general.into_iter().chain(ruled).max().unwrap_or(0).min(LARGEST_CLEARANCE);
        let parts = &board.footprints;
        let zones = board.zones.iter().chain(parts.iter().flat_map(|f| &f.zones)).map(|z| z.clearance);
        let pads = parts.iter().flat_map(|f| {
            let of_all = self.known.locals.footprint(f).and_then(|l| l.clearance);
            f.pads.iter().filter_map(move |p| p.clearance.or(of_all))
        });
        zones.chain(pads).fold(ruled, Nm::max)
    }

    /// Gets ready to answer questions about the items of a board, which must be the one that the
    /// rules were made for.
    pub fn on<'a>(&'a self, board: &'a Board, shapes: &'a dyn Shapes) -> Checker<'a> {
        let own = board.zones.iter().map(|z| (z.node, Item::Zone(None, z)));
        let parts = board.footprints.iter();
        let parts = parts.flat_map(|f| f.zones.iter().map(move |z| (z.node, Item::Zone(Some(f), z))));
        let keepouts = own.chain(parts).filter(|(_, z)| is_keepout(*z)).collect();
        Checker { rules: self, board, shapes, keepouts, named: named_zones(board), sieve: Arc::default() }
    }
}

fn named_zones(board: &Board) -> Vec<Item<'_>> {
    let own = board.zones.iter().map(|z| Item::Zone(None, z));
    let parts = board.footprints.iter().flat_map(|f| f.zones.iter().map(move |z| Item::Zone(Some(f), z)));
    let mut named: Vec<Item<'_>> = own.chain(parts).filter(|z| !zone_name(z).is_empty()).collect();
    named.sort_by_key(zone_name);
    named
}

/// Tells what applies to items of one board.
#[derive(Clone)]
pub struct Checker<'a> {
    pub rules: &'a Rules,
    pub board: &'a Board,
    pub shapes: &'a dyn Shapes,
    keepouts: HashMap<NodeId, Item<'a>>,
    named: Vec<Item<'a>>,
    sieve: Arc<Sieve<Left>>,
}

impl<'a> Checker<'a> {
    /// What the rules of one kind say about an item, or about two of them. `layer` is where they
    /// meet, if that matters. `None` means that there is no rule.
    pub fn eval(
        &self,
        kind: Kind,
        a: Item<'a>,
        b: Option<Item<'a>>,
        layer: Option<Layer>,
    ) -> Option<Limit<'a>> {
        self.eval_part(kind, a, b, layer, Part::Copper)
    }

    /// Whether the hole of an item may be there.
    pub fn eval_hole(&self, a: Item<'a>, layer: Option<Layer>) -> Option<Limit<'a>> {
        self.eval_part(Kind::Disallow, a, None, layer, Part::Hole)
    }

    /// How a zone joins a pad on a layer.
    pub fn zone_connection(&self, f: &'a Footprint, pad: &'a Pad, zone: Item<'a>, layer: Layer) -> Limit<'a> {
        let item = Item::Pad(f, pad);
        let limit = self.eval(Kind::ZoneConnection, item, Some(zone), Some(layer));
        let mut limit = limit.unwrap_or_else(|| Limit::new(Kind::ZoneConnection));
        if limit.zone_connection == Some(ZoneConnection::ThermalForHoles) {
            let is_plated = pad.kind == PadKind::ThroughHole;
            let connection = if is_plated { ZoneConnection::Thermal } else { ZoneConnection::Solid };
            limit.zone_connection = Some(connection);
        }
        limit
    }

    /// The clearance that an item asks for on its own.
    pub fn own_clearance(&self, a: Item<'a>, layer: Layer) -> Option<Limit<'a>> {
        let is_bare_hole = matches!(a, Item::Pad(_, p) if p.kind == PadKind::Mechanical);
        let kind = if is_bare_hole { Kind::HoleClearance } else { Kind::Clearance };
        self.eval(kind, a, None, Some(layer))
    }

    /// The assertions that fail for an item, and the layer that it was tested on.
    pub fn failed_assertions(&self, a: Item<'a>) -> Vec<(&'a Rule, &'a Constraint, Option<Layer>)> {
        let item_layers = a.layers(self.board);
        let entries = self.rules.by_kind[Kind::Assertion as usize].iter();
        entries
            .filter_map(|e| {
                let rule = &self.rules.all[e.rule];
                let constraint = &rule.constraints[e.constraint];
                let mut layer = a.main_layer(self.board);
                if let Some(wanted) = rule.layers {
                    let common = item_layers & wanted;
                    if !item_layers.is_empty() && common.is_empty() {
                        return None;
                    }
                    if layer.is_some_and(|l| !wanted.contains(l)) && !common.is_empty() {
                        layer = Some((common & self.rules.known.layers).iter().next()?);
                    }
                }
                let cx = self.context(Kind::Assertion, a, None, layer, Part::Copper);
                let applies = rule.condition.as_ref().is_none_or(|c| cx.holds(c));
                let passes = constraint.test.as_ref().is_none_or(|t| cx.holds(t));
                (applies && !passes).then_some((rule, constraint, layer))
            })
            .collect()
    }

    /// Whether a condition holds for an item or a pair of them, in one order or the other.
    pub fn test(
        &self,
        condition: &'a Expr,
        kind: Kind,
        a: Item<'a>,
        b: Option<Item<'a>>,
        layer: Option<Layer>,
    ) -> bool {
        self.context(kind, a, b, layer, Part::Copper).holds(condition)
    }

    pub fn property(&self, property: Property, item: Item<'a>) -> PropertyValue {
        property.of(item, &self.context(Kind::Assertion, item, None, None, Part::Copper)).into()
    }

    fn context(&self, kind: Kind, a: Item<'a>, b: Option<Item<'a>>, layer: Option<Layer>, part: Part) -> Context<'_, 'a> {
        let Checker { board, shapes, rules, .. } = *self;
        Context { board, named: &self.named, known: &rules.known, shapes, kind, a, b, layer, part }
    }

    fn eval_part(
        &self,
        kind: Kind,
        a: Item<'a>,
        b: Option<Item<'a>>,
        layer: Option<Layer>,
        part: Part,
    ) -> Option<Limit<'a>> {
        let mut q = Question::new(self, self.context(kind, a, b, layer, part));
        if q.is_net_tie() {
            q.limit.from = "net tie".to_owned();
            q.limit.range.min = Some(0);
            return Some(q.limit);
        }
        if q.take_wishes() {
            return Some(q.limit);
        }
        if kind == Kind::Clearance && self.rules.plain_clearances && !q.off_copper.contains(&true) {
            q.take_class_clearance();
        } else {
            q.take_rules();
            if kind == Kind::PairGap && b.is_some() {
                // The two nets still need the clearance that other rules ask for.
                let clearance = self.eval(Kind::Clearance, a, b, layer)?;
                if q.limit.min() < clearance.min() {
                    q.limit.range.min = Some(clearance.min());
                    q.limit.min_rule = clearance.min_rule;
                }
                return Some(q.limit);
            }
        }
        if q.is_settled() {
            return Some(q.limit);
        }
        if q.take_footprint_rules() || q.take_defaults() {
            return Some(q.limit);
        }
        q.limit.rule.is_some().then_some(q.limit)
    }
}

/// One evaluation.
struct Question<'c, 'a> {
    checker: &'c Checker<'a>,
    cx: Context<'c, 'a>,
    /// The nets of the items, for those that conduct.
    nets: [Option<NetId>; 2],
    /// The numbers of the nets' classes.
    classes: [Option<u32>; 2],
    /// Whether an item is there but has nothing to do with copper.
    off_copper: [bool; 2],
    /// For questions about how a zone joins a pad and about the mask and paste of a pad.
    pad: Option<(&'a Footprint, &'a Pad)>,
    zone: Option<&'a Zone>,
    limit: Limit<'a>,
}

fn is_about_joints(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::ZoneConnection
            | Kind::ThermalGap
            | Kind::ThermalSpokeWidth
            | Kind::MaskExpansion
            | Kind::PasteMargin
            | Kind::PasteRatio
    )
}

fn is_keepout(item: Item<'_>) -> bool {
    let Item::Zone(_, z) = item else { return false };
    z.keepout.is_some_and(|k| k.tracks || k.vias || k.pads || k.copper || k.footprints)
}

fn thousandths(ratio: f64) -> Nm {
    round(ratio * 1000.0)
}

impl<'c, 'a> Question<'c, 'a> {
    fn new(checker: &'c Checker<'a>, cx: Context<'c, 'a>) -> Question<'c, 'a> {
        let items = [Some(cx.a), cx.b];
        let nets = items.map(|i| i.and_then(Item::net));
        let off_copper = |i: Item<'_>| !i.is_on_copper(cx.board) || is_keepout(i);
        let mut q = Question {
            checker,
            cx,
            nets,
            classes: nets.map(|n| n.map(|n| cx.known.nets.class_number_of(n))),
            off_copper: items.map(|i| i.is_some_and(off_copper)),
            pad: None,
            zone: None,
            limit: Limit::new(cx.kind),
        };
        if is_about_joints(cx.kind) {
            for item in items.into_iter().flatten() {
                match item {
                    Item::Pad(f, p) => q.pad = Some((f, p)),
                    Item::Zone(_, z) => q.zone = Some(z),
                    _ => {}
                }
            }
        }
        q
    }

    /// Whether a part of a net tie meets one of the nets that it joins.
    fn is_net_tie(&self) -> bool {
        if self.cx.kind != Kind::Clearance || self.off_copper.contains(&true) {
            return false;
        }
        let items = [Some(self.cx.a), self.cx.b];
        let owners = items.map(|i| i.and_then(Item::footprint));
        let same_owner = matches!(owners, [Some(f), Some(g)] if std::ptr::eq(f, g));
        if self.nets[0].is_some() == self.nets[1].is_some() && !same_owner {
            return false;
        }
        (0..2).any(|i| {
            let node = items[i].filter(|_| owners[i].is_some()).and_then(Item::node);
            let joined = node.and_then(|n| self.checker.rules.net_ties.get(&n));
            joined.zip(self.nets[1 - i]).is_some_and(|(joined, net)| joined.contains(&net))
        })
    }

    /// The minimum becomes one that no rule gave.
    fn set_min(&mut self, min: Nm, from: impl Into<String>) {
        self.limit.range.min = Some(min);
        self.name(from);
    }

    fn name(&mut self, from: impl Into<String>) {
        let l = &mut self.limit;
        l.from = from.into();
        (l.rule, l.min_rule, l.opt_rule, l.max_rule) = (None, None, None, None);
    }

    /// Wishes of pads and footprints, which win over all rules but not over the board's minimum.
    fn take_wishes(&mut self) -> bool {
        let setup = &self.checker.rules.settings.setup;
        let locals = &self.cx.known.locals;
        let joint = self.pad.map(|(_, p)| locals.joint(p, self.cx.layer)).unwrap_or_default();
        let margins = self.pad.map(|(f, p)| p.margins.or(f.margins));
        match self.cx.kind {
            Kind::Clearance | Kind::HoleClearance => {
                let mut best = (0, String::new());
                let items = [Some(self.cx.a), self.cx.b];
                let others_off_copper = [self.off_copper[1], self.off_copper[0]];
                for (i, (item, other_off_copper)) in items.into_iter().zip(others_off_copper).enumerate() {
                    let Some(Item::Pad(f, p)) = item.filter(|_| !other_off_copper) else { continue };
                    let of_footprint = || locals.footprint(f).and_then(|l| l.clearance);
                    let wish = p.clearance.map(|c| (c, "pad".to_owned()));
                    let wish = wish.or_else(|| Some((of_footprint()?, format!("footprint {}", f.reference()))));
                    // Imported boards have wishes below zero. Of the second item, such a wish is ignored.
                    if let Some(wish) = wish
                        && (i == 0 || wish.0 > best.0)
                    {
                        best = wish;
                    }
                }
                if best.0 == 0 {
                    return false;
                }
                let (floor, name) = if self.cx.kind == Kind::Clearance {
                    (setup.clearance, "board minimum")
                } else {
                    (setup.hole_clearance, "board minimum hole")
                };
                if best.0 < floor {
                    best = (floor, name.to_owned());
                }
                self.set_min(best.0, best.1);
                true
            }
            Kind::ZoneConnection => {
                self.limit.zone_connection = joint.connection;
                if joint.connection.is_some() {
                    self.name("pad");
                }
                joint.connection.is_some()
            }
            Kind::ThermalGap | Kind::ThermalSpokeWidth => {
                let is_gap = self.cx.kind == Kind::ThermalGap;
                let wish = if is_gap { joint.gap } else { joint.spoke };
                let Some(mut wish) = wish.filter(|&w| w > 0) else { return false };
                if let Some(z) = self.zone.filter(|_| !is_gap) {
                    wish = wish.max(z.min_thickness);
                }
                self.set_min(wish, "pad");
                true
            }
            Kind::MaskExpansion => {
                let wish = match (margins, self.cx.a) {
                    (Some(m), _) => m.mask,
                    (None, Item::Shape(_, s)) => s.mask_margin,
                    (None, Item::Track(t)) => t.mask_margin,
                    _ => None,
                };
                self.take_opt(wish)
            }
            Kind::PasteMargin => self.take_opt(margins.and_then(|m| m.paste)),
            Kind::PasteRatio => self.take_opt(margins.and_then(|m| m.paste_ratio).map(thousandths)),
            _ => false,
        }
    }

    fn take_opt(&mut self, wish: Option<Nm>) -> bool {
        if wish.is_some() {
            self.limit.range.opt = wish;
        }
        wish.is_some()
    }

    fn take_class_clearance(&mut self) {
        let rules = self.checker.rules;
        for class in self.classes.into_iter().flatten() {
            let Some(rule) = rules.class_clearances.get(class as usize).copied().flatten() else { continue };
            let rule = &rules.all[rule];
            let min = rule.constraints[0].range.min;
            if min.unwrap_or(0) > self.limit.min() {
                self.limit.range.min = min;
                self.limit.is_implicit = true;
                (self.limit.rule, self.limit.min_rule) = (Some(rule), Some(rule));
            }
        }
    }

    fn take_rules(&mut self) {
        let rules = self.checker.rules;
        let all = &rules.by_kind[self.cx.kind as usize];
        if let Some(left) = self.sorts().filter(|_| all.len() >= MANY).and_then(|sorts| self.sift(sorts, all)) {
            for l in left.iter() {
                self.take_rule(l.entry, l.is_sure);
            }
            return;
        }
        for &e in all {
            self.take_rule(e, false);
        }
    }

    fn take_rule(&mut self, e: Entry, is_sure: bool) {
        if e.class.is_some_and(|c| !self.classes.contains(&Some(c))) {
            return;
        }
        let rule = &self.checker.rules.all[e.rule];
        let constraint = &rule.constraints[e.constraint];
        if self.applies(rule, constraint, is_sure) {
            self.apply(rule, constraint);
        }
    }

    fn sorts(&self) -> Option<Sorts> {
        let Context { kind, part, layer, a, b, known, board, .. } = self.cx;
        let sort = |item| Sort::of(item, kind, known, board);
        let b = match b {
            Some(b) => Some(sort(b)?),
            None => None,
        };
        Some(Sorts { kind, part, layer, a: sort(a)?, b })
    }

    /// The rules that may apply to items of these sorts, wherever they are.
    fn sift(&self, sorts: Sorts, all: &'a [Entry]) -> Option<Arc<[Left]>> {
        let checker = self.checker;
        let left = |&entry: &Entry| {
            let rule = &checker.rules.all[entry.rule];
            let is_there = |of: LayerSet| !(of & sorts.a.layers()).is_empty();
            let is_out = entry.class.is_some_and(|c| !self.classes.contains(&Some(c)))
                || rule.layers.is_some_and(|l| sorts.layer.is_some_and(|on| !l.contains(on)));
            if is_out {
                return None;
            }
            if let Source::Keepout(node) = &rule.source {
                let zone = checker.keepouts.get(node)?;
                let is_met = sorts.kind != Kind::Disallow
                    || rule.constraints[entry.constraint].disallow.meets(self.what_a_is())
                        && is_there(zone.layers(checker.board));
                return is_met.then_some(Left { entry, is_sure: false });
            }
            let holds = rule.condition.as_ref().map_or(Some(true), |c| self.cx.surely_holds(c));
            (holds != Some(false)).then_some(Left { entry, is_sure: holds == Some(true) })
        };
        checker.sieve.get(sorts, || all.iter().filter_map(left).collect())
    }

    /// `is_sure` if the condition is known to hold.
    fn applies(&self, rule: &'a Rule, constraint: &Constraint, is_sure: bool) -> bool {
        let cx = &self.cx;
        let keepout = match &rule.source {
            // It may be on a part of the board that is not looked at.
            Source::Keepout(node) => match self.checker.keepouts.get(node) {
                None => return false,
                found => found,
            },
            _ => None,
        };
        match cx.kind {
            Kind::Clearance if self.off_copper.contains(&true) => return false,
            Kind::HoleToHole if !cx.a.has_hole() || !cx.b.is_some_and(Item::has_hole) => return false,
            Kind::Disallow => {
                let is_own = |z: &Item<'_>| z.footprint().is_some_and(|f| Item::Footprint(f).is(cx.a));
                if !constraint.disallow.meets(self.what_a_is())
                    || keepout.is_some_and(is_own)
                    || rule.layers.is_some_and(|l| (l & self.reach()).is_empty())
                {
                    return false;
                }
            }
            _ => {}
        }
        if let Some(layers) = rule.layers
            && (cx.layer.is_some_and(|l| !layers.contains(l)) || (layers & cx.known.layers).is_empty())
        {
            return false;
        }
        match keepout {
            Some(zone) => cx.in_area(cx.a, *zone, true),
            None => is_sure || rule.condition.as_ref().is_none_or(|c| cx.holds(c)),
        }
    }

    fn what_a_is(&self) -> Disallow {
        if self.cx.part == Part::Hole {
            return Disallow::HOLES;
        }
        match self.cx.a {
            Item::Via(v) => match v.kind {
                ViaKind::Through => Disallow::THROUGH_VIAS,
                ViaKind::Blind => Disallow::BLIND_VIAS,
                ViaKind::Buried => Disallow::BURIED_VIAS,
                ViaKind::Micro => Disallow::MICRO_VIAS,
            },
            Item::Track(_) => Disallow::TRACKS,
            Item::Zone(..) if self.cx.is_teardrop(self.cx.a) => Disallow::TRACKS,
            Item::Zone(..) => Disallow::ZONES,
            Item::Pad(..) => Disallow::PADS,
            Item::Footprint(_) => Disallow::FOOTPRINTS,
            Item::Shape(..) | Item::Barcode(..) => Disallow::GRAPHICS,
            Item::Text(..) | Item::TextBox(..) | Item::Table(..) => Disallow::TEXTS,
            Item::Other(_, "drill_chart" | "stackup_table", _) => Disallow::TEXTS,
            _ => Disallow::NONE,
        }
    }

    /// The layers where the item can be forbidden. A footprint fills the sides of its courtyards.
    fn reach(&self) -> LayerSet {
        let mut layers = self.cx.a.layers(self.cx.board);
        if let Item::Footprint(f) = self.cx.a {
            for side in [Layer::F_CU, Layer::B_CU] {
                if self.cx.shapes.has_courtyard(f, side) {
                    layers = layers | crate::context::side(side);
                }
            }
        }
        layers
    }

    fn apply(&mut self, rule: &'a Rule, constraint: &'a Constraint) {
        let l = &mut self.limit;
        if let Some(min) = constraint.range.min {
            l.range.min = Some(min);
            l.min_rule = Some(rule);
            l.is_implicit = !rule.is_custom();
        }
        if let Some(opt) = constraint.range.opt {
            l.range.opt = Some(opt);
            l.opt_rule = Some(rule);
        }
        if let Some(max) = constraint.range.max {
            l.range.max = Some(max);
            l.max_rule = Some(rule);
        }
        if constraint.kind.is_distance() && l.min() > LARGEST_CLEARANCE {
            l.range.min = Some(LARGEST_CLEARANCE);
        }
        l.disallow = constraint.disallow;
        l.zone_connection = constraint.zone_connection;
        l.options = constraint.options;
        l.rule = Some(rule);
        l.constraint = Some(constraint);
    }

    /// Whether a rule that the user wrote has the last word.
    fn is_settled(&self) -> bool {
        self.limit.rule.is_some_and(Rule::is_custom)
    }

    /// Rules for a footprint also hold for its pads.
    fn take_footprint_rules(&mut self) -> bool {
        let Some((f, _)) = self.pad.filter(|_| is_about_joints(self.cx.kind)) else { return false };
        if matches!(self.cx.b, Some(Item::Pad(..))) {
            self.cx.b = Some(Item::Footprint(f));
        } else {
            self.cx.a = Item::Footprint(f);
        }
        self.take_rules();
        if self.is_settled() {
            return true;
        }
        let setup = &self.checker.rules.settings.setup;
        let default = match self.cx.kind {
            Kind::MaskExpansion => setup.mask_expansion,
            Kind::PasteMargin => setup.paste_margin,
            Kind::PasteRatio => thousandths(setup.paste_ratio),
            _ => return false,
        };
        self.name("board setup");
        self.limit.range.opt = Some(default);
        true
    }

    /// What applies if there is no custom rule.
    fn take_defaults(&mut self) -> bool {
        let locals = &self.cx.known.locals;
        match self.cx.kind {
            Kind::Clearance => {
                for (item, net) in [Some(self.cx.a), self.cx.b].into_iter().zip(self.nets) {
                    let wish = match item.filter(|_| net.is_some()) {
                        Some(Item::Pad(_, p)) => p.clearance.map(|c| (c, "pad")),
                        Some(Item::Zone(_, z)) => Some((z.clearance, "zone")),
                        _ => None,
                    };
                    if let Some((clearance, from)) = wish
                        && clearance > self.limit.min()
                    {
                        self.set_min(clearance, from);
                    }
                }
                let floor = self.checker.rules.settings.setup.clearance;
                if !self.off_copper.contains(&true) && self.limit.min() < floor {
                    self.set_min(floor, "board minimum");
                }
                return true;
            }
            Kind::ZoneConnection => {
                let own = self.pad.and_then(|(f, _)| locals.footprint(f)?.connection);
                let of_zone = self.zone.map(|z| locals.zone(z.node).connection);
                if own.or(of_zone).is_some() {
                    self.limit.zone_connection = own.or(of_zone);
                    self.name(if own.is_some() { "footprint" } else { "zone" });
                    return true;
                }
            }
            Kind::ThermalGap | Kind::ThermalSpokeWidth => {
                if let Some(z) = self.zone {
                    let z = locals.zone(z.node);
                    let is_gap = self.cx.kind == Kind::ThermalGap;
                    self.set_min(if is_gap { z.gap } else { z.spoke }, "zone");
                    return true;
                }
            }
            _ => {}
        }
        false
    }
}

/// Gives footprints the component classes that the project asks for.
fn assign_component_classes(board: &Board, settings: &Settings, known: &mut Known, shapes: &dyn Shapes) {
    let given = settings.class_assignments.iter();
    let mut wanted: Vec<_> = given.map(|a| (a.class.clone(), a.condition.clone())).collect();
    if settings.sheet_classes {
        let sheets = board.footprints.iter().filter_map(|f| known.locals.footprint(f));
        let sheets: BTreeSet<&str> = sheets.map(|l| l.sheet.as_str()).collect();
        for sheet in sheets.into_iter().filter(|s| !matches!(*s, "" | "/")) {
            let sheet = sheet.replace(['"', '\''], "");
            let condition = format!("A.memberOfSheet('{sheet}')");
            wanted.push((sheet, condition));
        }
    }
    let parse = |(class, condition): (String, String)| {
        Expr::parse(&condition, Units::Wanted).map(|c| (class, c))
    };
    // KiCad uses none if one of them is wrong.
    let Ok(wanted) = wanted.into_iter().map(parse).collect::<Result<Vec<_>, _>>() else { return };
    let mut added = Vec::new();
    let named = named_zones(board);
    for f in &board.footprints {
        let cx = Context {
            board,
            named: &named,
            known,
            shapes,
            kind: Kind::Assertion,
            a: Item::Footprint(f),
            b: None,
            layer: Some(f.side),
            part: Part::Copper,
        };
        let fits = wanted.iter().filter(|(_, condition)| cx.holds(condition));
        let classes: Vec<String> = fits.map(|(class, _)| class.clone()).collect();
        if !classes.is_empty() {
            added.push((f.node, classes));
        }
    }
    for (node, classes) in added {
        let all = known.classes.entry(node).or_default();
        all.extend(classes);
        all.sort();
        all.dedup();
    }
}

/// The group of joined pads that a pad is in: the last one that names it.
fn tie_of(groups: &[Vec<String>], pad: &Pad) -> Option<usize> {
    groups.iter().rposition(|g| g.contains(&pad.number))
}

/// Finds which nets each pad and drawing of a net tie joins.
fn net_ties(board: &Board, known: &Known, shapes: &dyn Shapes) -> HashMap<NodeId, Vec<NetId>> {
    let mut ties: HashMap<NodeId, Vec<NetId>> = HashMap::new();
    for f in &board.footprints {
        let Some(local) = known.locals.footprint(f).filter(|l| !l.net_ties.is_empty()) else { continue };
        let group = |p: &Pad| tie_of(&local.net_ties, p);
        for (i, pad) in f.pads.iter().enumerate() {
            let Some(own) = group(pad) else { continue };
            let others = f.pads.iter().enumerate().filter(|&(j, p)| j != i && group(p) == Some(own));
            let mut nets: Vec<NetId> = others.map(|(_, p)| p.net).collect();
            if nets.is_empty() {
                continue;
            }
            nets.push(pad.net);
            nets.sort();
            nets.dedup();
            for shape in &f.shapes {
                let copper = shape.layers & known.layers & LayerSet::ALL_COPPER;
                let (pad, shape) = (Item::Pad(f, pad), Item::Shape(Some(f), shape));
                if copper.iter().any(|l| shapes.touch(pad, shape, l)) {
                    ties.entry(shape.node().expect("a shape")).or_default().extend(&nets);
                }
            }
            ties.insert(pad.node, nets);
        }
    }
    ties
}

/// Replaces text variables in a rule file.
fn fill_in(text: &str, board: &Board) -> String {
    if !has_variable(text) {
        return text.to_owned();
    }
    // Conditions use the same notation for component classes.
    let lookup = |name: &str, _: u32| {
        if starts_ignoring_case(name, "CLASS:").is_some() {
            return None;
        }
        variable(board, name)
    };
    text.split_inclusive('\n').map(|line| expand(line, 0, &lookup)).collect()
}

fn variable(board: &Board, name: &str) -> Option<String> {
    if let Some((owner, field)) = name.split_once(':') {
        let mut all = board.footprints.iter();
        let f = all.find(|f| f.reference().eq_ignore_ascii_case(owner));
        let mut fields = f.into_iter().flat_map(|f| &f.texts);
        let same = |n: &str| n.eq_ignore_ascii_case(field);
        let value = fields.find(|t| t.field.as_deref().is_some_and(same)).map(|t| t.text.clone());
        return value.or_else(|| Some(format!("<Unresolved: {name}>")));
    }
    let find = |list: &[(String, String)]| list.iter().find(|(n, _)| n == name).map(|(_, v)| v.clone());
    match name {
        "FILENAME" => Some(board.path.file_name().unwrap_or_default().to_string_lossy().into_owned()),
        "FILEPATH" => Some(board.path.to_string_lossy().into_owned()),
        "VARIANT" | "VARIANT_DESC" => Some(String::new()),
        _ => find(&board.title_block)
            .or_else(|| matches!(name, "TITLE" | "ISSUE_DATE" | "REVISION" | "COMPANY").then(String::new))
            .or_else(|| board.project.variable(name).map(Cow::into_owned))
            .or_else(|| find(&board.properties)),
    }
}
