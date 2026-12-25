//! Net classes: sizes and looks that many nets share. Port of KiCad's `NET_SETTINGS`.

use crate::bus;
use ecad_geom::{Color, LineStyle, Nm};
use ecad_sexpr::markup::escape_net_name;
use regex::Regex;
use serde_json::Value;
use std::collections::BTreeSet;

pub const DEFAULT: &str = "Default";

/// What is not given comes from the classes with less priority, and at last from the default.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NetClass {
    pub name: String,
    /// Lower numbers win.
    pub priority: i64,
    pub clearance: Option<Nm>,
    pub track_width: Option<Nm>,
    pub via_diameter: Option<Nm>,
    pub via_drill: Option<Nm>,
    pub microvia_diameter: Option<Nm>,
    pub microvia_drill: Option<Nm>,
    pub pair_width: Option<Nm>,
    pub pair_gap: Option<Nm>,
    pub pair_via_gap: Option<Nm>,
    pub tuning_profile: Option<String>,
    pub board_color: Option<Color>,
    pub wire_width: Option<Nm>,
    pub bus_width: Option<Nm>,
    pub wire_style: Option<LineStyle>,
    pub wire_color: Option<Color>,
}

/// All classes of a project, and which nets belong to them.
#[derive(Debug, Clone)]
pub struct NetClasses {
    pub default: NetClass,
    pub all: Vec<NetClass>,
    pub patterns: Vec<Pattern>,
}

/// The nets with a fitting name belong to a class.
#[derive(Debug, Clone)]
pub struct Pattern {
    pub text: String,
    pub class: String,
    /// Not set if only the very same name fits.
    wildcard: Option<Regex>,
    regex: Option<Regex>,
}

impl Pattern {
    pub fn new(text: &str, class: &str) -> Pattern {
        let is_plain = !text.contains(['*', '?', '^', '$', '[', '(', '|', '+', '\\'])
            && !text.starts_with('/');
        let whole = |t: &str| Regex::new(&format!("^(?:{t})$")).ok();
        let regex = match text.strip_prefix('/') {
            _ if is_plain => None,
            _ if text.starts_with('^') && text.ends_with('$') => Regex::new(text).ok(),
            Some(t) => whole(t.strip_suffix('/').unwrap_or(t)),
            None => None,
        };
        let wildcard = text
            .contains(['*', '?'])
            .then(|| whole(&regex::escape(text).replace("\\*", ".*").replace("\\?", ".")));
        Pattern {
            text: text.to_owned(),
            class: class.to_owned(),
            wildcard: wildcard.flatten(),
            regex,
        }
    }

    pub fn fits(&self, net: &str) -> bool {
        let fits = |r: &Option<Regex>| r.as_ref().is_some_and(|r| r.is_match(net));
        self.text == net || fits(&self.wildcard) || fits(&self.regex)
    }
}

impl Default for NetClasses {
    fn default() -> NetClasses {
        let default = NetClass {
            name: DEFAULT.to_owned(),
            priority: i32::MAX as i64,
            clearance: Some(200_000),
            track_width: Some(200_000),
            via_diameter: Some(600_000),
            via_drill: Some(300_000),
            microvia_diameter: Some(300_000),
            microvia_drill: Some(100_000),
            pair_width: Some(200_000),
            pair_gap: Some(250_000),
            pair_via_gap: Some(250_000),
            wire_width: Some(152_400),
            bus_width: Some(304_800),
            wire_style: Some(LineStyle::Solid),
            ..NetClass::default()
        };
        NetClasses { default, all: Vec::new(), patterns: Vec::new() }
    }
}

impl NetClass {
    fn read(json: &Value) -> Option<NetClass> {
        let mm = |name: &str| json[name].as_f64().map(|v| (v * 1e6).round() as Nm);
        let mils = |name: &str| json[name].as_f64().map(|v| (v * 254.0).round() as Nm * 100);
        let color = |name: &str| color(json[name].as_str()?);
        Some(NetClass {
            name: json["name"].as_str()?.to_owned(),
            priority: json["priority"].as_i64().unwrap_or(-1),
            clearance: mm("clearance"),
            track_width: mm("track_width"),
            via_diameter: mm("via_diameter"),
            via_drill: mm("via_drill"),
            microvia_diameter: mm("microvia_diameter"),
            microvia_drill: mm("microvia_drill"),
            pair_width: mm("diff_pair_width"),
            pair_gap: mm("diff_pair_gap"),
            pair_via_gap: mm("diff_pair_via_gap"),
            tuning_profile: json["tuning_profile"]
                .as_str()
                .filter(|t| !t.is_empty())
                .map(Into::into),
            board_color: color("pcb_color"),
            wire_width: mils("wire_width"),
            bus_width: mils("bus_width"),
            wire_style: json["line_style"].as_i64().and_then(|s| {
                Some(match s {
                    0 => LineStyle::Solid,
                    1 => LineStyle::Dash,
                    2 => LineStyle::Dot,
                    3 => LineStyle::DashDot,
                    4 => LineStyle::DashDotDot,
                    _ => return None,
                })
            }),
            wire_color: color("schematic_color"),
        })
    }

    /// Takes what is not set here from `other`.
    fn fill_from(&mut self, other: &NetClass) {
        macro_rules! fill {
            ($($field:ident)*) => { $(if self.$field.is_none() { self.$field = other.$field.clone(); })* };
        }
        fill!(clearance track_width via_diameter via_drill microvia_diameter microvia_drill
            pair_width pair_gap pair_via_gap tuning_profile board_color
            wire_width bus_width wire_style wire_color);
    }
}

/// `rgb(1, 2, 3)`, `rgba(1, 2, 3, 0.5)` or `#010203`. Nothing if it cannot be seen.
fn color(text: &str) -> Option<Color> {
    if let Some(hex) = text.strip_prefix('#') {
        let part = |i: usize| u8::from_str_radix(hex.get(2 * i..2 * i + 2)?, 16).ok();
        let c = [part(0)?, part(1)?, part(2)?, part(3).unwrap_or(255)];
        return (c[3] > 0).then_some(Color(c));
    }
    let inside = text.split_once('(')?.1.strip_suffix(')')?;
    let mut parts = inside.split(',').map(|p| p.trim().parse::<f64>().ok());
    let mut next = || Some(parts.next()??.clamp(0.0, 255.0) as u8);
    let (r, g, b) = (next()?, next()?, next()?);
    let a = parts.next().flatten().map_or(255, |a| (a * 255.0).round() as u8);
    (a > 0).then_some(Color([r, g, b, a]))
}

impl NetClasses {
    /// From the `net_settings` of a project file.
    pub(crate) fn read(json: &Value) -> NetClasses {
        let mut s = NetClasses::default();
        let version = json["meta"]["version"].as_i64().unwrap_or(0);
        let mut patterns = Vec::new();
        for (i, c) in json["classes"].as_array().into_iter().flatten().enumerate() {
            let Some(mut class) = NetClass::read(c) else { continue };
            // Before KiCad 9 the order in the file decided.
            if version < 4 {
                class.priority = i as i64;
            }
            // Before KiCad 7 a class had a list of its nets.
            for net in c["nets"].as_array().into_iter().flatten().filter(|_| version < 3) {
                patterns.push((net.as_str().unwrap_or_default().to_owned(), class.name.clone()));
            }
            if class.name == DEFAULT {
                class.priority = s.default.priority;
                class.fill_from(&s.default);
                s.default = class;
            } else {
                s.all.push(class);
            }
        }
        for p in json["netclass_patterns"].as_array().into_iter().flatten() {
            if let (Some(pattern), Some(class)) = (p["pattern"].as_str(), p["netclass"].as_str()) {
                patterns.push((pattern.to_owned(), class.to_owned()));
            }
        }
        for (pattern, class) in patterns {
            let mut add = |text: &str| s.patterns.push(Pattern::new(text, &class));
            match bus_members(&pattern) {
                Some(members) => members.iter().for_each(|m| add(m)),
                None => add(&pattern),
            }
        }
        s
    }

    /// The names of the classes that a net belongs to by its name.
    pub fn by_name(&self, net: &str) -> BTreeSet<&str> {
        self.patterns.iter().filter(|p| p.fits(net)).map(|p| p.class.as_str()).collect()
    }

    /// All values that apply to a net that belongs to `names`.
    pub fn combine<'a>(&self, names: impl IntoIterator<Item = &'a str>) -> NetClass {
        let mut found: Vec<NetClass> = Vec::new();
        for name in names {
            if name == DEFAULT {
                found.push(self.default.clone());
            } else if let Some(c) = self.all.iter().find(|c| c.name == name) {
                found.push(c.clone());
            } else {
                // A class that only a schematic names has no values of its own.
                let priority = self.default.priority - 1;
                found.push(NetClass { name: name.to_owned(), priority, ..NetClass::default() });
            }
        }
        found.sort_by(|a, b| (a.priority, &a.name).cmp(&(b.priority, &b.name)));
        let mut found = found.into_iter();
        let Some(mut class) = found.next() else { return self.default.clone() };
        for other in found {
            class.name = format!("{},{}", class.name, other.name);
            class.fill_from(&other);
        }
        class.fill_from(&self.default);
        class
    }
}

/// The names of the nets that a name such as `D[0..7]` or `USB{DP DM}` stands for.
fn bus_members(name: &str) -> Option<Vec<String>> {
    if let Some(all) = bus::vector(name) {
        return Some(all.iter().map(|m| escape_net_name(m)).collect());
    }
    let (prefix, members) = bus::group(name)?;
    let dot = if prefix.is_empty() { "" } else { "." };
    let mut all = Vec::new();
    for m in members {
        for m in bus_members(&m).unwrap_or(vec![m]) {
            all.push(format!("{prefix}{dot}{m}"));
        }
    }
    Some(all)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn patterns_fit_whole_names() {
        assert!(Pattern::new("/USB_*", "x").fits("/USB_DP"));
        assert!(!Pattern::new("USB_*", "x").fits("/USB_DP"));
        assert!(Pattern::new("^/A[0-9]+$", "x").fits("/A12"));
        assert!(!Pattern::new("GND", "x").fits("GNDA"));
        assert!(Pattern::new("D?", "x").fits("D1"));
    }

    #[test]
    fn classes_add_up() {
        let s = NetClasses::read(&json!({
            "meta": {"version": 4},
            "classes": [
                {"name": "Default", "wire_width": 8, "clearance": 0.1},
                {"name": "Fast", "priority": 1, "track_width": 0.3, "schematic_color": "rgb(10, 20, 30)"},
                {"name": "Power", "priority": 0, "track_width": 1.0},
            ],
            "netclass_patterns": [
                {"pattern": "D[0..2]", "netclass": "Fast"},
                {"pattern": "D1", "netclass": "Power"},
            ],
        }));
        assert_eq!(s.by_name("D2").into_iter().collect::<Vec<_>>(), ["Fast"]);
        let both = s.combine(s.by_name("D1"));
        assert_eq!(both.name, "Power,Fast");
        assert_eq!(both.track_width, Some(1_000_000));
        assert_eq!(both.wire_color, Some(Color([10, 20, 30, 255])));
        assert_eq!((both.wire_width, both.clearance), (Some(203_200), Some(100_000)));
        assert_eq!(s.combine(s.by_name("X")).name, "Default");
    }
}
