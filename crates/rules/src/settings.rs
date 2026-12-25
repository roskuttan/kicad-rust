//! What the `.kicad_pro` file next to a board says about its rules.

use crate::netclass::{NetClass, NetClasses, Size};
use ecad_board::{Board, Layer};
use ecad_geom::{Nm, parse_mm};
use ecad_sexpr::markup::modern_overbars;
use ecad_sexpr::{Kind, NodeId};
use serde_json::Value;
use std::collections::HashMap;

/// The board setup dialog's minimums and limits.
#[derive(Clone, PartialEq, Debug)]
pub struct Setup {
    pub clearance: Nm,
    pub connection_width: Nm,
    pub track_width: Nm,
    pub annular_width: Nm,
    pub via_diameter: Nm,
    pub hole_size: Nm,
    pub microvia_diameter: Nm,
    pub microvia_drill: Nm,
    /// Negative in very old boards, where the edge line's width decides.
    pub edge_clearance: Nm,
    pub hole_clearance: Nm,
    pub hole_to_hole: Nm,
    pub silk_clearance: Nm,
    pub thermal_spokes: i32,
    pub text_height: Nm,
    pub silk_line_width: Nm,
    pub groove_width: Nm,
    /// How far a polygon may be from the curve that it stands for.
    pub max_error: Nm,
    pub mask_to_copper: Nm,
    pub mask_expansion: Nm,
    pub mask_web: Nm,
    pub paste_margin: Nm,
    pub paste_ratio: f64,
    pub mask_bridges_in_footprints: bool,
    pub zone_external_fillets: bool,
    /// Whether a via's height counts in the length of a net.
    pub via_height_in_length: bool,
}

impl Default for Setup {
    fn default() -> Self {
        Setup {
            clearance: 0,
            connection_width: 0,
            track_width: 200_000,
            annular_width: 100_000,
            via_diameter: 500_000,
            hole_size: 300_000,
            microvia_diameter: 200_000,
            microvia_drill: 100_000,
            edge_clearance: 500_000,
            hole_clearance: 250_000,
            hole_to_hole: 250_000,
            silk_clearance: 0,
            thermal_spokes: 2,
            text_height: 800_000,
            silk_line_width: 80_000,
            groove_width: 0,
            max_error: 5_000,
            mask_to_copper: 0,
            mask_expansion: 0,
            mask_web: 0,
            paste_margin: 0,
            paste_ratio: 0.0,
            mask_bridges_in_footprints: false,
            zone_external_fillets: false,
            via_height_in_length: true,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Severity {
    /// Not set: the kind of violation decides.
    Undefined,
    Ignore,
    Warning,
    Error,
    Exclusion,
}

impl Severity {
    fn from_name(name: &str) -> Severity {
        match name {
            "warning" => Severity::Warning,
            "ignore" => Severity::Ignore,
            _ => Severity::Error,
        }
    }
}

/// Violations that are only warnings unless the project says otherwise.
const WARNINGS: &[&str] = &[
    "holes_co_located",
    "hole_to_hole",
    "track_dangling",
    "via_dangling",
    "copper_outside_board",
    "microvia_crosses_core",
    "microvia_spans_dielectrics",
    "microvia_stack_not_filled",
    "copper_sliver",
    "isolated_copper",
    "padstack",
    "footprint_scaled_with_pads",
    "missing_footprint",
    "duplicate_footprints",
    "extra_footprint",
    "net_conflict",
    "footprint_symbol_mismatch",
    "footprint_symbol_field_mismatch",
    "silk_overlap",
    "silk_over_copper",
    "silk_edge_clearance",
    "text_height",
    "line_width",
    "lib_footprint_issues",
    "lib_footprint_mismatch",
    "connection_width",
    "mirrored_text_on_front_layer",
    "nonmirrored_text_on_back_layer",
    "missing_tuning_profile",
];

const IGNORED: &[&str] = &[
    "missing_courtyard",
    "footprint_filters_mismatch",
    "footprint_type_mismatch",
    "tuning_profile_track_geometries",
    "track_not_centered_on_via",
];

/// Track sizes that give a wanted impedance, layer by layer.
#[derive(Clone, PartialEq, Debug)]
pub struct TuningProfile {
    pub name: String,
    pub differential: bool,
    pub layers: Vec<TuningLayer>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct TuningLayer {
    pub layer: Option<Layer>,
    pub width: Nm,
    pub gap: Nm,
}

/// Gives a component class to the footprints that a condition holds for.
#[derive(Clone, PartialEq, Debug)]
pub struct ClassAssignment {
    pub class: String,
    /// Empty if it holds for all.
    pub condition: String,
}

/// The parts of a project that design rules depend on.
#[derive(Clone, Debug, Default)]
pub struct Settings {
    pub setup: Setup,
    pub net_classes: NetClasses,
    severities: HashMap<String, Severity>,
    pub class_assignments: Vec<ClassAssignment>,
    /// Each sheet gives its footprints a component class with its name.
    pub sheet_classes: bool,
    pub tuning_profiles: Vec<TuningProfile>,
    /// The sizes that the person has set up to choose from: copper and hole.
    pub via_sizes: Vec<(Nm, Nm)>,
}

impl Settings {
    /// Reads the project beside a board's file. Without one, or if it is broken, defaults apply.
    /// What the board itself says is taken into account as well.
    pub fn of(board: &Board) -> Settings {
        if board.path.as_os_str().is_empty() {
            return Settings::new(board, &Value::Null);
        }
        let json = std::fs::read(board.path.with_extension("kicad_pro")).ok();
        let json = json.and_then(|b| serde_json::from_slice(&b).ok());
        let old = || std::fs::read(board.path.with_extension("pro")).ok();
        let json = json.or_else(|| old().map(|b| from_old_project(&String::from_utf8_lossy(&b))));
        Settings::new(board, &json.unwrap_or(Value::Null))
    }

    pub fn new(board: &Board, json: &Value) -> Settings {
        let mut p = Settings::default();
        let mut old = OldBoard::default();
        old.read(board, &mut p.setup);
        if !old.has_setup {
            let design = &json["board"]["design_settings"];
            p.take_setup(design);
            // The first is not a size, but stands for the one of the net class.
            let sizes = design["via_dimensions"].as_array().into_iter().flatten();
            let sizes = sizes.filter_map(|v| Some((nm(v["diameter"].as_f64()?), nm(v["drill"].as_f64()?))));
            p.via_sizes = sizes.filter(|&(size, hole)| hole > 0 && size > hole).collect();
        }
        p.take_net_classes(&json["net_settings"]);
        if old.has_classes {
            p.net_classes.default = old.classes.default.clone();
            p.net_classes.classes = old.classes.classes.clone();
            p.net_classes.clear_patterns();
            for (net, class) in &old.nets {
                p.net_classes.assign(net, class);
            }
        }
        p.take_component_classes(&json["component_class_settings"]);
        p.take_tuning_profiles(&json["tuning_profiles"]);
        p
    }

    /// How much a kind of violation matters, by the name it has in reports.
    pub fn severity(&self, key: &str) -> Severity {
        self.severities.get(key).copied().unwrap_or_else(|| {
            if WARNINGS.contains(&key) {
                Severity::Warning
            } else if IGNORED.contains(&key) {
                Severity::Ignore
            } else {
                Severity::Error
            }
        })
    }

    fn take_setup(&mut self, json: &Value) {
        let version = json["meta"]["version"].as_i64().unwrap_or(i64::MAX);
        let rules = &json["rules"];
        let s = &mut self.setup;
        let d = Setup::default();
        // A value out of range counts as not set.
        let size = |to: &mut Nm, key: &str, default: Nm, min: f64, max: f64| {
            if let Some(mm) = rules[key].as_f64() {
                let v = nm(mm);
                *to = if v < nm(min) || v > nm(max) { default } else { v };
            }
        };
        size(&mut s.clearance, "min_clearance", d.clearance, 0.0, 25.0);
        size(&mut s.connection_width, "min_connection", d.connection_width, 0.0, 100.0);
        size(&mut s.track_width, "min_track_width", d.track_width, 0.0, 25.0);
        size(&mut s.annular_width, "min_via_annular_width", 500_000, 0.0, 25.0);
        size(&mut s.via_diameter, "min_via_diameter", d.via_diameter, 0.0, 25.0);
        size(&mut s.hole_size, "min_through_hole_diameter", d.hole_size, 0.0, 25.0);
        size(&mut s.microvia_diameter, "min_microvia_diameter", d.microvia_diameter, 0.0, 10.0);
        size(&mut s.microvia_drill, "min_microvia_drill", d.microvia_drill, 0.0, 10.0);
        size(&mut s.hole_to_hole, "min_hole_to_hole", d.hole_to_hole, 0.0, 10.0);
        size(&mut s.hole_clearance, "min_hole_clearance", d.hole_clearance, 0.0, 100.0);
        size(&mut s.silk_clearance, "min_silk_clearance", d.silk_clearance, -10.0, 100.0);
        size(&mut s.groove_width, "min_groove_width", d.groove_width, 0.0, 25.0);
        size(&mut s.text_height, "min_text_height", d.text_height, 0.0, 100.0);
        if version < 4 {
            size(&mut s.silk_line_width, "min_text_thickness", d.silk_line_width, 0.0, 25.0);
        }
        size(&mut s.silk_line_width, "min_silk_line_width", d.silk_line_width, 0.0, 25.0);
        size(&mut s.edge_clearance, "min_copper_edge_clearance", d.edge_clearance, -0.01, 25.0);
        size(&mut s.max_error, "max_error", d.max_error, 0.0001, 1.0);
        size(&mut s.mask_to_copper, "solder_mask_to_copper_clearance", d.mask_to_copper, 0.0, 25.0);
        if version < 2 {
            // Rounded towards zero, unlike the others.
            let old = |key: &str| rules[key].as_f64().map(|mm| (mm * 1e6) as Nm);
            s.mask_expansion = old("solder_mask_clearance").unwrap_or(s.mask_expansion);
            s.mask_web = old("solder_mask_min_width").unwrap_or(s.mask_web);
            s.paste_margin = old("solder_paste_clearance").unwrap_or(s.paste_margin);
            s.paste_ratio = rules["solder_paste_margin_ratio"].as_f64().unwrap_or(s.paste_ratio);
        }
        if let Some(n) = rules["min_resolved_spokes"].as_i64() {
            s.thermal_spokes = if (0..=99).contains(&n) { n as i32 } else { d.thermal_spokes };
        }
        if let Some(b) = rules["use_height_for_length_calcs"].as_bool() {
            s.via_height_in_length = b;
        }
        if let Some(b) = json["zones_allow_external_fillets"].as_bool() {
            s.zone_external_fillets = b;
        }

        let given = &json["rule_severities"];
        let renamed = [("text_thickness", "line_width"), ("hole_near_hole", "hole_to_hole")];
        for (old, new) in renamed {
            if let Some(v) = given[old].as_str() {
                self.severities.insert(new.to_owned(), Severity::from_name(v));
            }
        }
        for (key, v) in given.as_object().into_iter().flatten() {
            if let Some(v) = v.as_str() {
                self.severities.insert(key.clone(), Severity::from_name(v));
            }
        }
        let flags = [
            ("legacy_no_courtyard_defined", "missing_courtyard"),
            ("legacy_courtyards_overlap", "courtyards_overlap"),
        ];
        for (old, new) in flags {
            if let Some(on) = given[old].as_bool() {
                let severity = if on { Severity::Error } else { Severity::Ignore };
                self.severities.insert(new.to_owned(), severity);
            }
        }
    }

    fn take_net_classes(&mut self, json: &Value) {
        let version = json["meta"]["version"].as_i64().unwrap_or(i64::MAX);
        let nets = &mut self.net_classes;
        let mut next_priority = 0;
        for entry in items(&json["classes"]) {
            let Some(name) = entry["name"].as_str() else { continue };
            let is_default = name == crate::netclass::DEFAULT;
            let mut class = if is_default { NetClass::default_class() } else { NetClass::new(name) };
            if version < 4 {
                class.priority = if is_default { i32::MAX } else { next_priority };
                next_priority += i32::from(!is_default);
            } else if let Some(p) = entry["priority"].as_f64() {
                class.priority = p as i32;
            }
            if version >= 5 {
                class.set_tuning_profile(entry["tuning_profile"].as_str().unwrap_or_default());
            }
            for size in Size::ALL {
                if let Some(v) = entry[size.key()].as_f64() {
                    class.set(size, ecad_geom::round(v * f64::from(size.unit())));
                }
            }
            nets.insert(class);
        }
        if version < 3 {
            for entry in items(&json["classes"]) {
                let Some(name) = entry["name"].as_str() else { continue };
                for net in items(&entry["nets"]).filter_map(Value::as_str) {
                    let net = if version < 1 { modern_overbars(net) } else { net.to_owned() };
                    nets.assign(&net, name);
                }
            }
        }
        for entry in items(&json["netclass_patterns"]) {
            if let (Some(p), Some(c)) = (entry["pattern"].as_str(), entry["netclass"].as_str()) {
                nets.assign(p, c);
            }
        }
        for (net, classes) in json["netclass_assignments"].as_object().into_iter().flatten() {
            let names: Vec<&str> = match classes {
                Value::String(one) if !one.is_empty() => vec![one],
                all => items(all).filter_map(Value::as_str).collect(),
            };
            let given = nets.assignments.entry(net.clone()).or_default();
            given.extend(names.into_iter().map(str::to_owned));
        }
        let names = |v: &Value| {
            let all = v.as_object().into_iter().flatten();
            all.map(|(k, v)| (k.clone(), text(v))).filter(|(_, v)| !v.is_empty()).collect()
        };
        nets.chain_classes = names(&json["net_chain_classes"]);
        nets.chain_net_classes = names(&json["net_chain_netclasses"]);
    }

    fn take_component_classes(&mut self, json: &Value) {
        self.sheet_classes = json["sheet_component_classes"]["enabled"].as_bool().unwrap_or(false);
        for entry in items(&json["assignments"]) {
            let class = text(&entry["component_class"]);
            if class.is_empty() {
                // One bad entry makes KiCad drop them all.
                self.class_assignments.clear();
                self.sheet_classes = false;
                return;
            }
            let join = if entry["conditions_operator"] == "ALL" { " && " } else { " || " };
            let conditions = entry["conditions"].as_object().into_iter().flatten();
            let all: Vec<String> = conditions.filter_map(|(kind, v)| class_condition(kind, v)).collect();
            self.class_assignments.push(ClassAssignment { class, condition: all.join(join) });
        }
    }

    fn take_tuning_profiles(&mut self, json: &Value) {
        for entry in items(&json["tuning_profiles_impedance_geometric"]) {
            let Some(name) = entry["profile_name"].as_str() else { continue };
            let size = |v: &Value| v.as_f64().unwrap_or(0.0) as Nm;
            let layer = |l: &Value| TuningLayer {
                layer: l["signal_layer"].as_str().and_then(Layer::from_name),
                width: size(&l["width"]),
                gap: size(&l["diff_pair_gap"]),
            };
            self.tuning_profiles.push(TuningProfile {
                name: name.to_owned(),
                differential: entry["type"].as_i64() == Some(1),
                layers: items(&entry["layer_entries"]).map(layer).collect(),
            });
        }
    }
}

fn items(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}

fn text(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_owned()
}

fn nm(mm: f64) -> Nm {
    ecad_geom::round(mm / 1e-6)
}

/// One line of the component class table as a rule condition. `None` if it asks for nothing.
fn class_condition(kind: &str, v: &Value) -> Option<String> {
    let first = v["primary"].as_str().unwrap_or_default().trim();
    let second = v["secondary"].as_str().unwrap_or_default().trim();
    if first.is_empty() {
        return None;
    }
    // A second condition of the same kind has a number behind its name.
    Some(match kind.split('-').next().unwrap_or(kind) {
        "FOOTPRINT" => format!("( A.Library_Link == '{first}' )"),
        "SIDE" if first == "Any" => return None,
        "SIDE" => format!("( A.Layer == '{}' )", if first == "Front" { "F.Cu" } else { "B.Cu" }),
        "ROTATION" => {
            first.parse::<i32>().ok()?;
            format!("( A.Orientation == {first} deg )")
        }
        "FOOTPRINT_FIELD" if second.is_empty() => return None,
        "FOOTPRINT_FIELD" => format!("( A.getField('{first}') == '{second}' )"),
        "CUSTOM" => format!("( {first} )"),
        "SHEET_NAME" => format!("( A.memberOfSheet('{first}') )"),
        _ => {
            let any = first.split(',').map(|r| format!("A.Reference == '{}'", r.trim()));
            format!("( {} )", any.collect::<Vec<_>>().join(" || "))
        }
    })
}


/// The rules in a project of KiCad 5, the way newer ones hold them.
fn from_old_project(text: &str) -> Value {
    const SIZES: [(&str, &str); 9] = [
        ("MinClearance", "min_clearance"),
        ("MinTrackWidth", "min_track_width"),
        ("MinViaDiameter", "min_via_diameter"),
        ("MinViaDrill", "min_through_hole_diameter"),
        ("MinThroughDrill", "min_through_hole_diameter"),
        ("MinMicroViaDiameter", "min_microvia_diameter"),
        ("MinMicroViaDrill", "min_microvia_drill"),
        ("MinHoleToHole", "min_hole_to_hole"),
        ("CopperEdgeClearance", "min_copper_edge_clearance"),
    ];
    const FLAGS: [(&str, &str); 2] = [
        ("RequireCourtyardDefinitions", "legacy_no_courtyard_defined"),
        ("ProhibitOverlappingCourtyards", "legacy_courtyards_overlap"),
    ];
    let lines = text.lines().map(str::trim).skip_while(|&l| l != "[pcbnew]").skip(1);
    let entries = lines.take_while(|l| !l.starts_with('[')).filter_map(|l| l.split_once('='));
    let entries: HashMap<&str, &str> = entries.collect();
    let mut json = serde_json::json!({ "rules": {}, "rule_severities": {}, "zones_allow_external_fillets": true });
    for (old, new) in SIZES {
        if let Some(mm) = entries.get(old).and_then(|v| v.parse::<f64>().ok()) {
            json["rules"][new] = mm.into();
        }
    }
    for (old, new) in FLAGS {
        if let Some(v) = entries.get(old) {
            json["rule_severities"][new] = (*v != "0").into();
        }
    }
    serde_json::json!({ "board": { "design_settings": json } })
}

/// Rules that boards themselves held before KiCad 6 gave them to the project.
#[derive(Default)]
struct OldBoard {
    has_setup: bool,
    has_classes: bool,
    classes: NetClasses,
    nets: Vec<(String, String)>,
}

impl OldBoard {
    fn read(&mut self, board: &Board, setup: &mut Setup) {
        let doc = &board.doc;
        let size = |n: NodeId| doc.arg(n, 0).and_then(|a| parse_mm(&doc.text(a)));
        let mut default = NetClass::default_class();
        default.priority = i32::MAX;
        if let Some(node) = doc.find(doc.root(), "setup") {
            for n in doc.args(node) {
                let head = doc.head(n).unwrap_or_default();
                let to = match head {
                    // These are still in the board.
                    "stackup" | "aux_axis_origin" | "grid_origin" | "visible_elements" | "tenting"
                    | "covering" | "plugging" | "capping" | "filling" | "pcbplotparams"
                    | "filled_areas_thickness" | "zone_defaults" | "drill_symbol_profile"
                    | "last_trace_width" => continue,
                    "pad_to_mask_clearance" => {
                        setup.mask_expansion = size(n).unwrap_or(0);
                        continue;
                    }
                    "solder_mask_min_width" => {
                        setup.mask_web = size(n).unwrap_or(0);
                        continue;
                    }
                    "pad_to_paste_clearance" => {
                        setup.paste_margin = size(n).unwrap_or(0);
                        continue;
                    }
                    "pad_to_paste_clearance_ratio" => {
                        let ratio = doc.arg(n, 0).and_then(|a| doc.text(a).parse().ok());
                        setup.paste_ratio = ratio.unwrap_or(0.0);
                        continue;
                    }
                    "allow_soldermask_bridges_in_footprints" => {
                        let word = doc.arg(n, 0).map(|a| doc.text(a));
                        setup.mask_bridges_in_footprints = word.as_deref() == Some("yes");
                        continue;
                    }
                    "clearance_min" => &mut setup.clearance,
                    "trace_min" => &mut setup.track_width,
                    "via_min_annulus" => &mut setup.annular_width,
                    "via_min_size" => &mut setup.via_diameter,
                    "through_hole_min" | "via_min_drill" => &mut setup.hole_size,
                    "hole_to_hole_min" => &mut setup.hole_to_hole,
                    "uvia_min_size" => &mut setup.microvia_diameter,
                    "uvia_min_drill" => &mut setup.microvia_drill,
                    "max_error" => &mut setup.max_error,
                    "defaults" => {
                        self.has_setup = true;
                        let edge = doc.find(n, "edge_clearance").and_then(size);
                        setup.edge_clearance = edge.unwrap_or(setup.edge_clearance);
                        continue;
                    }
                    _ => {
                        self.has_setup = true;
                        let class_size = match head {
                            "trace_clearance" => Size::Clearance,
                            "via_size" => Size::ViaDiameter,
                            "via_drill" => Size::ViaDrill,
                            "uvia_size" => Size::MicroviaDiameter,
                            "uvia_drill" => Size::MicroviaDrill,
                            _ => continue,
                        };
                        if let Some(v) = size(n) {
                            default.set(class_size, v);
                        }
                        continue;
                    }
                };
                self.has_setup = true;
                *to = size(n).unwrap_or(*to);
            }
        }
        self.classes.default = default.into();
        for n in doc.find_all(doc.root(), "net_class") {
            self.has_classes = true;
            let name = doc.arg(n, 0).map(|a| doc.text(a).into_owned()).unwrap_or_default();
            let mut class = NetClass::with_defaults(&name);
            for part in doc.args(n) {
                let class_size = match doc.head(part).unwrap_or_default() {
                    "clearance" => Size::Clearance,
                    "trace_width" => Size::TrackWidth,
                    "via_dia" => Size::ViaDiameter,
                    "via_drill" => Size::ViaDrill,
                    "uvia_dia" => Size::MicroviaDiameter,
                    "uvia_drill" => Size::MicroviaDrill,
                    "diff_pair_width" => Size::PairWidth,
                    "diff_pair_gap" => Size::PairGap,
                    "add_net" => {
                        let Some(net) = doc.arg(part, 0) else { continue };
                        let net = doc.text(net);
                        let old = board.version < 20210606;
                        let net = if old { modern_overbars(&net) } else { net.into_owned() };
                        self.nets.push((net, name.clone()));
                        continue;
                    }
                    _ => continue,
                };
                if let Some(v) = size(part) {
                    class.set(class_size, v);
                }
            }
            self.classes.insert(class);
        }
    }
}

/// The nets of the board's net chains, with the name of the chain.
pub(crate) fn net_chains(board: &Board) -> HashMap<String, String> {
    let doc = &board.doc;
    let mut chains = HashMap::new();
    let all = doc.find_all(doc.root(), "net_chains").flat_map(|n| doc.find_all(n, "net_chain"));
    for chain in all {
        let word = |n: NodeId| doc.arg(n, 0).map(|a| doc.text(a).into_owned());
        let name = doc.find(chain, "name").and_then(word).unwrap_or_default();
        for m in doc.find(chain, "members").into_iter().flat_map(|m| doc.args(m)) {
            let net = if doc.head(m) == Some("member") { doc.find(m, "net") } else { Some(m) };
            let Some(arg) = net.and_then(|n| doc.arg(n, 0)) else { continue };
            let is_code = doc.kind(arg) == Kind::Atom;
            let text = doc.text(arg).into_owned();
            let net = match text.parse::<usize>() {
                Ok(code) if is_code => board.nets.get(code).cloned().unwrap_or_default(),
                _ => text,
            };
            chains.insert(net, name.clone());
        }
    }
    chains
}


