//! Puts a plan into the files of a KiCad project.

use crate::{Class, Plan};
use ecad_board::NetId;
use ecad_geom::Nm;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fmt::Write;
use std::io;
use std::path::Path;

/// Our part of the rules file.
const BEGIN: &str = "# Fast signals: written by ecad, made anew each time. Rules after it win.";
const END: &str = "# End of fast signals.";
/// How KiCad 11 calls its formats. Files with older ones are brought up to date first, as KiCad does.
const NET_SETTINGS: i64 = 5;
const TUNING_PROFILES: i64 = 2;
const PROFILES: &str = "tuning_profiles_impedance_geometric";
/// How much wider than its best size a track may be. The impedance is 3 % lower then.
const WIDER: f64 = 1.1;
/// The largest gap of a pair, in millimetres: any. Its lines come from pins that are further apart,
/// and without a number of ours, KiCad takes that of the profile, which is the best gap itself.
const WIDEST_GAP: f64 = 100.0;
/// In a project file, times are in attoseconds.
const PICOSECOND: f64 = 1e6;

/// Whether a class has a name that only a plan gives.
pub(crate) fn is_ours(class: &str) -> bool {
    let name = class.strip_suffix(" pair").unwrap_or(class);
    let ohms = name.strip_suffix(" ohm").and_then(|n| n.rsplit_once(' '));
    let is_line = ohms.is_some_and(|(_, ohms)| ohms.parse::<u32>().is_ok());
    let kinds = ["DDR", "LPDDR", "SDRAM", "octal memory"];
    is_line || kinds.iter().any(|k| class.starts_with(k)) && (class.contains(" byte ") || class.contains(" commands") || class.ends_with(" lines"))
}

fn mm(nm: Nm) -> f64 {
    f64::from(nm) / 1e6
}

/// The list there, made if there is none.
fn list<'a>(json: &'a mut Value, key: &str) -> &'a mut Vec<Value> {
    if !json.is_object() {
        *json = json!({});
    }
    let list = &mut json[key];
    if !list.is_array() {
        *list = json!([]);
    }
    list.as_array_mut().expect("just made")
}

/// Puts net classes and what nets are in them into the content of a `.kicad_pro` file, in place of those
/// that `is_ours` knows by their names.
pub fn set_classes(json: &mut Value, is_ours: &dyn Fn(&str) -> bool, new: Vec<Value>, new_patterns: Vec<Value>) {
    if !json.is_object() {
        *json = json!({});
    }
    let nets = &mut json["net_settings"];
    bring_up_to_date(nets);
    let classes = list(nets, "classes");
    classes.retain(|c| !c["name"].as_str().is_some_and(is_ours));
    let last = classes.iter().filter_map(|c| c["priority"].as_i64()).filter(|&p| p < i64::from(i32::MAX)).max();
    let first = last.map_or(0, |p| p + 1);
    classes.extend(new.into_iter().zip(first..).map(|(mut class, priority)| {
        class["priority"] = priority.into();
        class
    }));
    let patterns = list(nets, "netclass_patterns");
    patterns.retain(|p| !p["netclass"].as_str().is_some_and(is_ours));
    patterns.extend(new_patterns);
}

/// The new content of a `.kicad_dru` file with these rules between two lines that mark them, in place of
/// those that were there. `None` if there is nothing to write and no file.
pub fn set_block(old: Option<&str>, [begin, end]: [&str; 2], rules: &str) -> Option<String> {
    let mut rest = old.unwrap_or_default().to_owned();
    if let Some(start) = rest.find(begin) {
        let after = rest[start..].find(end).map_or(rest.len(), |e| start + e + end.len());
        rest.replace_range(start..after, "");
    }
    if rules.is_empty() {
        return old.map(|_| rest);
    }
    // Later rules win, so ours come first.
    let version = "(version 1)";
    let (head, tail) = match rest.find(version) {
        Some(at) => (rest[..at].to_owned() + version, rest[at + version.len()..].trim_start().to_owned()),
        None => (version.to_owned(), rest.trim_start().to_owned()),
    };
    let mut out = format!("{head}\n\n{begin}\n{rules}{end}\n");
    if !tail.is_empty() {
        let _ = write!(out, "\n{tail}");
    }
    Some(out)
}

/// All that we write into the files of a project.
#[derive(Default)]
pub(crate) struct Ours {
    classes: Vec<Value>,
    patterns: Vec<Value>,
    profiles: Vec<Value>,
    /// The smallest track and gap that the board has to allow, in millimetres.
    smallest: [Option<f64>; 2],
    /// Without the lines around them.
    rules: String,
}

/// Where a project has the smallest track and gap.
const LEAST: [&str; 2] = ["min_track_width", "min_clearance"];

impl Ours {
    pub(crate) fn of(plan: &Plan) -> Ours {
        let mut classes = Vec::new();
        let sized = plan.classes.iter().filter_map(|c| Some((c, c.usual()?)));
        for (class, fit) in sized {
            let mut entry = json!({
                "name": class.name,
                "tuning_profile": class.name,
                "track_width": mm(fit.width),
            });
            if let Some(gap) = fit.gap {
                entry["diff_pair_width"] = mm(fit.width).into();
                entry["diff_pair_gap"] = mm(gap).into();
            }
            if let Some(clearance) = class.clearance {
                entry["clearance"] = mm(clearance).into();
            }
            classes.push(entry);
        }
        classes.extend(plan.groups.iter().map(|g| json!({ "name": g.name, "tuning_profile": "" })));
        let nets = plan.classes.iter().map(|c| (&c.name, &c.nets));
        let nets = nets.chain(plan.groups.iter().map(|g| (&g.name, &g.nets)));
        let pattern = |class: &String, n: &NetId| json!({ "netclass": class, "pattern": plan.name(*n) });
        Ours {
            classes,
            patterns: nets.flat_map(|(class, all)| all.iter().map(move |n| pattern(class, n))).collect(),
            profiles: plan.classes.iter().map(|c| plan.profile(c)).collect(),
            smallest: plan.smallest.map_or([None; 2], |s| [s.width, s.gap].map(|v| Some(mm(v)))),
            rules: plan.rules(),
        }
    }

    /// What is ours in these settings and rules.
    pub(crate) fn read(settings: &Value, rules: &str) -> Ours {
        let all = |list: &Value, key: &str| -> Vec<Value> {
            let all = list.as_array().into_iter().flatten();
            all.filter(|v| v[key].as_str().is_some_and(is_ours)).cloned().collect()
        };
        let least = &settings["board"]["design_settings"]["rules"];
        let nets = &settings["net_settings"];
        let start = rules.find(BEGIN).map(|s| s + BEGIN.len());
        let own = start.and_then(|s| Some(&rules[s..s + rules[s..].find(END)?]));
        Ours {
            classes: all(&nets["classes"], "name"),
            patterns: all(&nets["netclass_patterns"], "netclass"),
            profiles: all(&settings["tuning_profiles"][PROFILES], "profile_name"),
            smallest: LEAST.map(|key| least[key].as_f64()),
            rules: own.unwrap_or_default().trim_start().to_owned(),
        }
    }

    /// Changes the content of a `.kicad_pro` file. What an earlier plan wrote there goes.
    pub(crate) fn change_settings(self, json: &mut Value) {
        set_classes(json, &is_ours, self.classes, self.patterns);

        let profiles = &mut json["tuning_profiles"];
        list(profiles, PROFILES);
        let version = profiles["meta"]["version"].as_i64().unwrap_or(0);
        for p in list(profiles, PROFILES) {
            // KiCad does not open a project that lacks any of them.
            for (since, key, value) in [
                (1, "frequency", json!(1e9)),
                (1, "model_solder_mask", json!(false)),
                (2, "net_chain_bridge_prop_delay", json!(0)),
            ] {
                if version < since {
                    p[key] = value;
                }
            }
        }
        profiles["meta"] = json!({ "version": version.max(TUNING_PROFILES) });
        let profiles = list(profiles, PROFILES);
        profiles.retain(|p| !p["profile_name"].as_str().is_some_and(is_ours));
        profiles.extend(self.profiles);

        for (key, size) in LEAST.into_iter().zip(self.smallest) {
            let Some(size) = size else { continue };
            let rules = &mut json["board"]["design_settings"]["rules"];
            if rules[key].as_f64().is_none_or(|v| v > size) {
                rules[key] = size.into();
            }
        }
    }

    /// The new content of a `.kicad_dru` file. `None` if there is nothing to write and no file.
    pub(crate) fn change_rules(&self, old: Option<&str>) -> Option<String> {
        set_block(old, [BEGIN, END], &self.rules)
    }

    /// Writes it to the project and the rules next to a board.
    pub(crate) fn store(self, board: &Path) -> io::Result<()> {
        let file = board.with_extension("kicad_dru");
        let old = match std::fs::read_to_string(&file) {
            Ok(text) => Some(text),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e),
        };
        let new = self.change_rules(old.as_deref()).filter(|new| Some(new) != old.as_ref());
        ecad_project::change_file(board, |json| self.change_settings(json))?;
        new.map_or(Ok(()), |new| std::fs::write(file, new))
    }
}

impl Plan {
    fn name(&self, net: NetId) -> &str {
        &self.names[net.0 as usize]
    }

    fn profile(&self, class: &Class) -> Value {
        // A layer without a size still needs a delay, or lengths in picoseconds would be wrong there.
        let fits = || class.lines.iter().filter_map(|l| l.fit.as_ref());
        let usual = fits().map(|f| f.delay).sum::<f64>() / fits().count().max(1) as f64;
        let entry = |l: &crate::Line| {
            let fit = l.fit.as_ref();
            json!({
                "signal_layer": l.layer.name(),
                "top_reference_layer": fit.and_then(|f| f.over).filter(|o| is_before(*o, l.layer)).map_or(String::new(), |o| o.name().to_string()),
                "bottom_reference_layer": fit.and_then(|f| f.over).filter(|o| !is_before(*o, l.layer)).map_or(String::new(), |o| o.name().to_string()),
                "width": fit.map_or(0, |f| f.width),
                "diff_pair_gap": fit.and_then(|f| f.gap).unwrap_or(0),
                "delay": (fit.map_or(usual, |f| f.delay) * PICOSECOND).round() as i64,
            })
        };
        json!({
            "profile_name": class.name,
            "type": i32::from(class.is_pair),
            "target_impedance": class.wanted.ohms,
            "frequency": 1e9,
            "model_solder_mask": true,
            "enable_time_domain_tuning": true,
            "layer_entries": class.lines.iter().map(entry).collect::<Vec<Value>>(),
            "via_prop_delay": (self.via_delay * PICOSECOND).round() as i64,
            "via_overrides": [],
            "net_chain_bridge_prop_delay": 0,
        })
    }

    fn rules(&self) -> String {
        let mut out = String::new();
        let mut rule = |name: &str, condition: &str, rest: &str| {
            let _ = write!(out, "(rule \"{name}\"\n  (condition \"{condition}\")\n  {rest})\n");
        };
        for class in &self.classes {
            let is = format!("A.hasNetclass('{}')", class.name);
            for layer in class.bad_layers() {
                let name = layer.name();
                rule(
                    &format!("{} not on {name}", class.name),
                    &format!("{is} && A.Layer == '{name}'"),
                    "(constraint disallow track)",
                );
            }
            // A profile alone asks for exactly this size, so that a track could not get narrower
            // where it leaves the pins of a chip.
            let mut sizes: BTreeMap<(Nm, Option<Nm>), Vec<String>> = BTreeMap::new();
            for (layer, fit) in class.lines.iter().filter_map(|l| Some((l.layer, l.fit.as_ref()?))) {
                sizes.entry((fit.width, fit.gap)).or_default().push(format!("A.Layer == '{}'", layer.name()));
            }
            for ((width, gap), layers) in sizes {
                let size = |kind: &str, least: Nm, best: Nm, most: f64| {
                    let least = mm(least.min(best));
                    format!("(constraint {kind} (min {least}mm) (opt {}mm) (max {most}mm))", mm(best))
                };
                let widest = (mm(width) * WIDER * 1e3).round() / 1e3;
                let gap = gap.map(|g| format!("\n  {}", size("diff_pair_gap", self.least.gap, g, WIDEST_GAP)));
                rule(
                    &format!("{} {} mm", class.name, mm(width)),
                    &format!("{is} && ({})", layers.join(" || ")),
                    &(size("track_width", self.least.width, width, widest) + &gap.unwrap_or_default()),
                );
            }
            let is_grouped = |n: &NetId| self.groups.iter().any(|g| g.nets.contains(n));
            if class.is_pair && !class.nets.iter().all(is_grouped) {
                let skew = class.bus.needs().skew;
                rule(
                    &format!("{} equally long", class.name),
                    &is,
                    &format!("(constraint skew (within_diff_pairs) (max {skew}ps))"),
                );
            }
        }
        for g in &self.groups {
            let is = format!("A.hasNetclass('{}')", g.name);
            let limit = format!("(constraint skew (max {}ps))", g.most);
            if g.ways.is_empty() {
                rule(&format!("{} equally long", g.name), &is, &limit);
            }
            for (from, to) in &g.ways {
                let way = format!("{is} && A.fromTo('{from}-*','{to}-*')");
                rule(&format!("{} equally long to {to}", g.name), &way, &limit);
            }
        }
        out
    }
}

fn is_before(a: ecad_board::Layer, b: ecad_board::Layer) -> bool {
    a.copper_depth() < b.copper_depth()
}

/// Net settings of KiCad 6 to 10 as KiCad 11 has them.
fn bring_up_to_date(nets: &mut Value) {
    let version = nets["meta"]["version"].as_i64();
    let is_new = !nets["classes"].is_array();
    let version = if is_new { NET_SETTINGS } else { version.unwrap_or(NET_SETTINGS) };
    let mut patterns = Vec::new();
    let mut priority = 0;
    for class in list(nets, "classes") {
        let name = class["name"].as_str().unwrap_or_default().to_owned();
        if version < 3 {
            let own = class["nets"].as_array_mut().map(std::mem::take).unwrap_or_default();
            for net in own.iter().filter_map(Value::as_str) {
                let net = if version < 1 { ecad_sexpr::markup::modern_overbars(net) } else { net.to_owned() };
                patterns.push(json!({ "netclass": name, "pattern": net }));
            }
        }
        if version < 4 {
            let is_default = name == ecad_rules::DEFAULT;
            class["priority"] = if is_default { json!(i32::MAX) } else { json!(priority) };
            priority += i32::from(!is_default);
        }
        if version < 5 {
            class["tuning_profile"] = json!("");
        }
    }
    list(nets, "netclass_patterns").extend(patterns);
    nets["meta"]["version"] = version.max(NET_SETTINGS).into();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_its_own_classes() {
        for own in ["DDR4 45 ohm", "USB 2.0 90 ohm pair", "DDR5 U1 byte 3 of channel A", "LPDDR4 commands of channel B", "octal memory U3 byte 0"] {
            assert!(is_ours(own), "{own}");
        }
        for other in ["Default", "DDR4_BYTE0", "90ohm", "zse_50r", "bus commands", "40Ohm-se_DQ", "USB ohm"] {
            assert!(!is_ours(other), "{other}");
        }
    }

    #[test]
    fn old_net_settings_become_new_ones() {
        let mut old = json!({ "classes": [
            { "name": "Default", "nets": ["GND"] }, { "name": "fast", "nets": ["/A"] }, { "name": "slow" }
        ], "meta": { "version": 2 } });
        bring_up_to_date(&mut old);
        assert_eq!(old["meta"]["version"], 5);
        let priorities: Vec<i64> = old["classes"].as_array().unwrap().iter().map(|c| c["priority"].as_i64().unwrap()).collect();
        assert_eq!(priorities, [i64::from(i32::MAX), 0, 1]);
        assert_eq!(old["netclass_patterns"][1], json!({ "netclass": "fast", "pattern": "/A" }));
    }

    #[test]
    fn keeps_the_rules_of_others() {
        let group = crate::Group { name: "DDR4 U2 byte 0".into(), nets: vec![], most: 2.0, ways: vec![], why: String::new() };
        let plan = Plan { groups: vec![group], ..Plan::default() };
        let old = "# mine\n(version 1)\n(rule mine (constraint clearance (min 0.3mm)))\n";
        let (plan, none) = (Ours::of(&plan), Ours::default());
        let once = plan.change_rules(Some(old)).unwrap();
        assert!(once.starts_with("# mine\n(version 1)\n") && once.ends_with("(min 0.3mm)))\n"), "{once}");
        assert!(once.contains("(max 2ps)"), "{once}");
        assert_eq!(plan.change_rules(Some(&once)).unwrap(), once);
        let gone = none.change_rules(Some(&once)).unwrap();
        assert!(!gone.contains("ecad") && gone.contains("(rule mine"), "{gone}");
        assert_eq!(none.change_rules(None), None);
        assert!(plan.change_rules(None).unwrap().starts_with("(version 1)"));
        assert_eq!(Ours::read(&Value::Null, &once).change_rules(Some(old)).unwrap(), once);
    }
}
