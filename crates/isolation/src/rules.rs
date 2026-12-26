//! The gaps between the circuits of a board as rules, in the way that KiCad writes them.

use crate::circuits::apart;
use crate::{Carries, Circuits, Kind, Need};
use ecad_board::{Beside, Board, Footprint, LayerSet, NetId};
use ecad_geom::{MM, Nm};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::io;
use std::path::Path;

/// All names of ours begin like this.
pub(crate) const OWN: &str = "isolation ";
/// The lines around our part of the rules file.
const MARKS: [&str; 2] = ["# Mains and isolation, by IEC 60664-1: written by ecad, made anew each time. Rules after it win.", "# End of mains and isolation."];
const ROUNDED: Nm = MM / 100;
const MAINS: &str = "isolation mains";
const EARTH: &str = "isolation earth";

/// A gap that has to be kept.
#[derive(Clone, PartialEq, Debug)]
pub struct Gap {
    /// The name of its rule.
    pub name: String,
    pub need: Need,
    condition: String,
}

/// The gaps of a board and the classes of nets that they are about.
#[derive(Clone, Default, Debug)]
pub struct Gaps {
    pub gaps: Vec<Gap>,
    classes: Vec<(String, BTreeSet<NetId>)>,
    closer: Vec<Closer>,
    /// Parts on the mains with pins that nothing hangs on, and how near those are to it.
    free: Vec<(String, Nm)>,
}

fn is_in(item: char, class: &str) -> String {
    format!("{item}.hasNetclass('{class}')")
}

/// What has to stay apart on a board with these circuits. Nothing if nothing is isolated or on the mains.
pub fn gaps(board: &Board, circuits: &Circuits) -> Gaps {
    let mut out = Gaps::default();
    let mains = circuits.mains();
    let volts = mains.unwrap_or(crate::circuits::USUAL);
    let mut add = |name: String, kind: Kind, volts: f64, condition: String| {
        out.gaps.push(Gap { name, need: Need::new(kind, volts), condition });
    };
    let kind = if circuits.is_told { Kind::Told } else { Kind::Unknown };
    let wire = |i: usize| format!("{MAINS} wire {}", i + 1);
    let class = |i: usize| format!("{OWN}circuit {}", i + 1);
    let apart: Vec<usize> = circuits.apart().into_iter().collect();
    // Later rules win, so the widest gaps come last.
    for (n, &i) in apart.iter().enumerate() {
        let others: Vec<String> = apart[n + 1..].iter().map(|&j| is_in('B', &class(j))).collect();
        if let Some(volts) = circuits.between.filter(|_| !others.is_empty()) {
            let condition = format!("{} && ({})", is_in('A', &class(i)), others.join(" || "));
            add(format!("{} to others", class(i)), kind, volts, condition);
        }
    }
    if mains.is_some() {
        for (i, _) in circuits.wires.iter().enumerate().skip(1) {
            let others: Vec<String> = (0..i).map(|j| is_in('B', &wire(j))).collect();
            add(format!("{} to others", wire(i)), Kind::Lines, volts, format!("{} && ({})", is_in('A', &wire(i)), others.join(" || ")));
        }
        add(format!("{MAINS} to earth"), Kind::Basic, volts, format!("{} && {}", is_in('A', MAINS), is_in('B', EARTH)));
        let condition = format!("{} && !{} && !{}", is_in('A', MAINS), is_in('B', MAINS), is_in('B', EARTH));
        add(format!("{MAINS} to others"), Kind::Reinforced, volts, condition);
    }
    let of = |is: &dyn Fn(&Carries) -> bool| -> BTreeSet<NetId> {
        circuits.all.iter().filter(|c| is(&c.carries)).flat_map(|c| c.nets.iter().copied()).collect()
    };
    out.classes.extend(apart.iter().map(|&i| (class(i), circuits.all[i].nets.clone())));
    if mains.is_some() {
        out.classes.push((MAINS.to_owned(), of(&|c| matches!(c, Carries::Mains { .. }))));
        out.classes.extend(circuits.wires.iter().enumerate().map(|(i, nets)| (wire(i), nets.clone())));
        out.classes.push((EARTH.to_owned(), of(&|c| *c == Carries::Earth)));
    }
    out.classes.retain(|c| !c.1.is_empty());
    let own = &out;
    let closer = board.footprints.iter().flat_map(|f| own.closer(f, circuits)).collect();
    out.closer = closer;
    let far: Vec<bool> = out.closer.iter().map(|c| {
        let f = board.footprints.iter().find(|f| f.reference() == c.reference);
        f.is_some_and(|f| crate::pins::is_far_around(board, f, &out))
    }).collect();
    for (i, _) in far.iter().enumerate().filter(|f| *f.1) {
        out.closer[i].around = out.gaps[out.closer[i].gap].need.creepage;
    }
    out.free = board.footprints.iter().filter_map(|f| free_pins(f, circuits)).collect();
    out
}

/// The free pins of a part on the mains, if they are nearer to it than others may be. As they lead nowhere,
/// they may be, unless they are among those of the isolated side.
fn free_pins(f: &Footprint, circuits: &Circuits) -> Option<(String, Nm)> {
    let need = Need::new(Kind::Reinforced, circuits.mains()?).creepage;
    let side = |i: &u32| circuits.barriers.iter().find(|b| b.reference == f.reference()).and_then(|b| b.sides.iter().position(|s| s.contains(i)));
    let is_copper = |i: &u32| !(f.pads[*i as usize].layers & LayerSet::ALL_COPPER).is_empty();
    let pads = |of: &dyn Fn(NetId) -> bool| (0..f.pads.len() as u32).filter(|i| of(f.pads[*i as usize].net) && is_copper(i)).collect::<Vec<u32>>();
    let mains = pads(&|n| circuits.is_mains(n));
    let free = pads(&|n| n == NetId::NONE);
    if mains.is_empty() || free.is_empty() || f.pads.len() < 3 {
        return None;
    }
    let is_across = |i: &u32| side(i).is_some_and(|s| mains.iter().any(|m| side(m).is_some_and(|m| m != s)));
    let (across, beside): (Vec<u32>, Vec<u32>) = free.into_iter().partition(is_across);
    if !across.is_empty() && apart(f, &[mains.clone(), across]) < need || beside.is_empty() {
        return None;
    }
    let own = apart(f, &[mains, beside]) / 1_000 * 1_000;
    (own < need && !f.reference().contains(['\'', '"'])).then(|| (f.reference().to_owned(), own))
}

/// A part whose own pads are closer than the gap between them. Nothing can change that on the board, so near
/// the part its own gap counts for the rules. [`crate::lacks`] tells it.
#[derive(Clone, PartialEq, Debug)]
struct Closer {
    reference: String,
    /// In the list of gaps.
    gap: usize,
    own: Nm,
    /// The same along the surface, around the slots that it has.
    around: Nm,
}

fn mm(nm: Nm) -> f64 {
    f64::from(nm) / f64::from(MM)
}

impl Gaps {
    pub fn is_empty(&self) -> bool {
        self.gaps.is_empty()
    }

    fn closer(&self, f: &Footprint, circuits: &Circuits) -> Vec<Closer> {
        let classes = |n: NetId| self.classes.iter().filter(|c| c.1.contains(&n)).map(|c| c.0.as_str()).collect::<Vec<&str>>();
        let mut pads: Vec<(u32, NetId)> = (0..).zip(f.pads.iter().map(|p| p.net)).collect();
        pads.retain(|p| !classes(p.1).is_empty());
        let mut least: BTreeMap<Kind, (Nm, NetId, NetId)> = BTreeMap::new();
        for (k, &(i, a)) in pads.iter().enumerate() {
            for &(j, b) in &pads[k + 1..] {
                let Some(need) = circuits.need(a, b) else { continue };
                let own = apart(f, &[vec![i], vec![j]]);
                if own < need.creepage {
                    let old = least.entry(need.kind).or_insert((own, a, b));
                    if own < old.0 {
                        *old = (own, a, b);
                    }
                }
            }
        }
        let gap = |kind: Kind, a: NetId, b: NetId| {
            let is_it = |g: &Gap| g.need.kind == kind && (kind > Kind::Lines || [a, b].iter().any(|n| classes(*n).iter().any(|c| g.name == format!("{c} to others"))));
            // Of two wires, the rule of the later one names the other; of two circuits, that of the first.
            if kind == Kind::Lines { self.gaps.iter().rposition(is_it) } else { self.gaps.iter().position(is_it) }
        };
        let all = least.into_iter().filter_map(|(kind, (own, a, b))| Some(Closer { reference: f.reference().to_owned(), gap: gap(kind, a, b)?, own, around: own }));
        let own = all.collect::<Vec<Closer>>();
        // Rounded down, as it is written in micrometres.
        own.into_iter().map(|c| Closer { own: c.own / 1_000 * 1_000, around: c.own / 1_000 * 1_000, ..c }).filter(|c| !c.reference.contains(['\'', '"'])).collect()
    }

    /// The rules. For a check, the way through the air may be shorter than that along the surface, as a slot
    /// between them helps only the second. Otherwise all copper keeps the longer one.
    fn rules(&self, is_check: bool) -> String {
        let mut out = String::new();
        for g in &self.gaps {
            // Coordinates are rounded, so that a gap of exactly this size can end up a little smaller.
            let air = if is_check { g.need.clearance } else { g.need.creepage + ROUNDED };
            let _ = write!(
                out,
                "# {}\n(rule \"{}\"\n  (condition \"{}\")\n  (constraint clearance (min {}mm))\n  (constraint creepage (min {}mm)))\n",
                g.need.why(),
                g.name,
                g.condition,
                mm(air),
                mm(g.need.creepage),
            );
        }
        let others = self.gaps.iter().find(|g| g.need.kind == Kind::Reinforced);
        for ((r, own), g) in self.free.iter().filter_map(|f| Some((f, others?))) {
            let _ = write!(
                out,
                "# Pins of {r} that lead nowhere\n(rule \"{} at free pins of {r}\"\n  (condition \"{} && B.NetName == '' && B.memberOfFootprint('{r}')\")\n  (constraint clearance (min {own}mm))\n  (constraint creepage (min {own}mm)))\n",
                g.name,
                g.condition,
                own = mm(*own),
            );
        }
        for c in self.closer.iter().filter(|_| !is_check) {
            let (g, r) = (&self.gaps[c.gap], &c.reference);
            let _ = write!(
                out,
                "# The pads of {r} itself are no further apart\n(rule \"{} at {r}\"\n  (condition \"({}) && A.memberOfFootprint('{r}') && B.memberOfFootprint('{r}')\")\n  (constraint clearance (min {own}mm))\n  (constraint creepage (min {around}mm)))\n",
                g.name,
                g.condition,
                own = mm(c.own),
                around = mm(c.around),
            );
        }
        out
    }

    fn change(&self, board: &Board, settings: &mut Value) {
        let classes = self.classes.iter().map(|c| json!({ "name": c.0, "tuning_profile": "" })).collect();
        let nets = |(class, nets): &(String, BTreeSet<NetId>)| {
            let one = |n: &NetId| json!({ "netclass": class, "pattern": board.nets[n.0 as usize] });
            nets.iter().map(one).collect::<Vec<Value>>()
        };
        let patterns = self.classes.iter().flat_map(nets).collect();
        ecad_classes::set_classes(settings, &is_ours, classes, patterns);
    }

    /// Lets a board go by these gaps without writing any file, until [`keep`] writes them. Rules of the
    /// project go before them.
    pub fn try_on(&self, board: &mut Board) {
        let old = match &board.beside.rules {
            Some(text) => Some(text.to_string()),
            None if board.path.as_os_str().is_empty() => None,
            None => std::fs::read_to_string(board.path.with_extension("kicad_dru")).ok(),
        };
        let mut settings = settings(board);
        self.change(board, &mut settings);
        let rules = ecad_classes::set_block(old.as_deref(), MARKS, &self.rules(false)).or(old);
        board.beside = Beside { settings: Some(settings.to_string().into()), rules: rules.map(Into::into) };
    }

    /// Lets a board go by these gaps alone, to see where they are missing.
    /// The names of the nets come from `of`.
    pub(crate) fn alone(&self, of: &Board, mut board: Board) -> Board {
        let mut settings = settings(of);
        self.change(of, &mut settings);
        // What someone decided to ignore elsewhere counts here.
        settings["board"]["design_settings"]["rule_severities"] = json!({});
        settings["board"]["design_settings"]["drc_exclusions"] = json!([]);
        let rules = ecad_classes::set_block(None, MARKS, &self.rules(true));
        board.beside = Beside { settings: Some(settings.to_string().into()), rules: rules.map(Into::into) };
        board
    }
}

/// The settings that a board goes by.
fn settings(board: &Board) -> Value {
    match &board.beside.settings {
        Some(text) => serde_json::from_str(text).unwrap_or_default(),
        None if board.path.as_os_str().is_empty() => Value::Null,
        None => ecad_project::settings_beside(&board.path).unwrap_or_default(),
    }
}

fn is_ours(class: &str) -> bool {
    class.starts_with(OWN)
}

/// Writes the gaps that a board tried on to the files next to it, which are to be those of `path`. To be
/// called when the board itself is saved, before [`ecad_classes::keep`], which forgets what was tried on.
pub fn keep(board: &Board, path: &Path) -> io::Result<()> {
    let Some(settings) = &board.beside.settings else { return Ok(()) };
    let settings: Value = serde_json::from_str(settings).unwrap_or_default();
    let own = |list: &str, key: &str| -> Vec<Value> {
        let all = settings["net_settings"][list].as_array().into_iter().flatten();
        all.filter(|v| v[key].as_str().is_some_and(is_ours)).cloned().collect()
    };
    let text = board.beside.rules.as_deref().unwrap_or_default();
    let start = text.find(MARKS[0]).map(|s| s + MARKS[0].len());
    let rules = start.and_then(|s| Some(&text[s..s + text[s..].find(MARKS[1])?])).unwrap_or_default().trim_start();
    let file = path.with_extension("kicad_dru");
    let old = match std::fs::read_to_string(&file) {
        Ok(text) => Some(text),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    let (classes, patterns) = (own("classes", "name"), own("netclass_patterns", "netclass"));
    if rules.is_empty() && classes.is_empty() && !old.as_ref().is_some_and(|o| o.contains(MARKS[0])) {
        return Ok(());
    }
    ecad_project::change_file(path, |json| ecad_classes::set_classes(json, &is_ours, classes, patterns))?;
    let new = ecad_classes::set_block(old.as_deref(), MARKS, rules).filter(|new| Some(new) != old.as_ref());
    new.map_or(Ok(()), |new| std::fs::write(file, new))
}
