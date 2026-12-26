//! The gaps between the circuits of a board as rules, in the way that KiCad writes them.

use crate::{Carries, Circuits, Kind, Need, SOURCE};
use ecad_board::{Beside, Board, NetId};
use ecad_geom::{MM, Nm};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::fmt::Write;

/// All names of ours begin like this.
pub(crate) const OWN: &str = "isolation ";
const MAINS: &str = "isolation mains";
const LINES: &str = "isolation mains wires";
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
}

fn is_in(item: char, class: &str) -> String {
    format!("{item}.hasNetclass('{class}')")
}

/// What has to stay apart on a board with these circuits. Nothing if nothing is isolated or on the mains.
pub fn gaps(circuits: &Circuits) -> Gaps {
    let mut out = Gaps::default();
    let mains = circuits.mains();
    let volts = mains.unwrap_or(crate::circuits::USUAL);
    let mut add = |name: String, kind: Kind, volts: f64, condition: String| {
        out.gaps.push(Gap { name, need: Need::new(kind, volts), condition });
    };
    let kind = if circuits.is_told { Kind::Told } else { Kind::Unknown };
    // The circuits at the parts that isolate, and all on the mains.
    let mut apart: BTreeSet<usize> = circuits.barriers.iter().flat_map(|b| circuits.ends(b)).flatten().collect();
    apart.extend((0..circuits.all.len()).filter(|&i| matches!(circuits.all[i].carries, Carries::Mains { .. })));
    let class = |i: usize| format!("{OWN}circuit {}", i + 1);
    let apart: Vec<usize> = apart.into_iter().collect();
    // Later rules win, so the widest gaps come last.
    for (n, &i) in apart.iter().enumerate() {
        let others: Vec<String> = apart[n + 1..].iter().map(|&j| is_in('B', &class(j))).collect();
        if let Some(volts) = circuits.between.filter(|_| !others.is_empty()) {
            let condition = format!("{} && ({})", is_in('A', &class(i)), others.join(" || "));
            add(format!("{} to others", class(i)), kind, volts, condition);
        }
    }
    if mains.is_some() {
        let condition = format!("{} && {} && A.NetName != B.NetName", is_in('A', LINES), is_in('B', LINES));
        add(LINES.to_owned(), Kind::Lines, volts, condition);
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
        out.classes.push((LINES.to_owned(), circuits.lines.clone()));
        out.classes.push((EARTH.to_owned(), of(&|c| *c == Carries::Earth)));
    }
    out.classes.retain(|c| !c.1.is_empty());
    out
}

fn mm(nm: Nm) -> f64 {
    f64::from(nm) / f64::from(MM)
}

impl Gaps {
    pub fn is_empty(&self) -> bool {
        self.gaps.is_empty()
    }

    /// The rules. For a check, the way through the air may be shorter than that along the surface, as a slot
    /// between them helps only the second. Otherwise all copper keeps the longer one.
    fn rules(&self, is_check: bool) -> String {
        let mut out = String::new();
        for g in &self.gaps {
            let air = if is_check { g.need.clearance } else { g.need.creepage };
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
        out
    }

    fn change(&self, board: &Board, settings: &mut Value) {
        let classes = self.classes.iter().map(|c| json!({ "name": c.0, "tuning_profile": "" })).collect();
        let nets = |(class, nets): &(String, BTreeSet<NetId>)| {
            let one = |n: &NetId| json!({ "netclass": class, "pattern": board.nets[n.0 as usize] });
            nets.iter().map(one).collect::<Vec<Value>>()
        };
        let patterns = self.classes.iter().flat_map(nets).collect();
        ecad_classes::set_classes(settings, &|name| name.starts_with(OWN), classes, patterns);
    }

    /// Lets a board go by these gaps alone, to see where they are missing.
    pub(crate) fn alone(&self, board: &mut Board) {
        let mut settings = match &board.beside.settings {
            Some(text) => serde_json::from_str(text).unwrap_or_default(),
            None if board.path.as_os_str().is_empty() => Value::Null,
            None => ecad_project::settings_beside(&board.path).unwrap_or_default(),
        };
        self.change(board, &mut settings);
        // What someone decided to ignore elsewhere counts here.
        settings["board"]["design_settings"]["rule_severities"] = json!({});
        settings["board"]["design_settings"]["drc_exclusions"] = json!([]);
        let marks = [&*format!("# Mains and isolation, {SOURCE}."), "# End of mains and isolation."];
        let rules = ecad_classes::set_block(None, marks, &self.rules(true));
        board.beside = Beside { settings: Some(settings.to_string().into()), rules: rules.map(Into::into) };
    }
}
