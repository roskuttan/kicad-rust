use super::schematic::page_file;
use crate::schematic::Schematic;
use crate::{Import, NetClass, Severity};
use ecad_geom::Nm;
use serde_json::{Map, Value, json};

/// The `.kicad_pro` file.
pub fn write(import: &Import, name: &str) -> String {
    let mm = |v: Nm| json!(v as f64 / 1e6);
    let m = &import.rules.minimum;
    let limits = [
        ("min_clearance", m.clearance),
        ("min_track_width", m.track_width),
        ("min_via_diameter", m.via_diameter),
        ("min_through_hole_diameter", m.hole),
        ("min_via_annular_width", m.annular_ring),
        ("min_hole_to_hole", m.hole_to_hole),
        ("min_hole_clearance", m.hole_clearance),
        ("min_copper_edge_clearance", m.edge_clearance),
        ("min_silk_clearance", m.silk_clearance),
        ("min_microvia_diameter", m.microvia_diameter),
        ("min_microvia_drill", m.microvia_hole),
    ];
    let mut limits: Map<String, Value> =
        limits.iter().filter_map(|(k, v)| Some(((*k).to_owned(), mm((*v)?)))).collect();
    // Nothing in the design asks for these, so they must not call it wrong.
    for k in ["min_text_height", "min_text_thickness", "min_connection"] {
        limits.insert(k.to_owned(), json!(0.0));
    }
    limits.insert("min_resolved_spokes".to_owned(), json!(1));
    if import.rules.flat_lengths {
        limits.insert("use_height_for_length_calcs".to_owned(), json!(false));
    }

    let class = |c: &NetClass, priority: usize| {
        let mut json = json!({ "name": c.name, "priority": priority });
        let sizes = [
            ("clearance", c.clearance),
            ("track_width", c.track_width),
            ("via_diameter", c.via_diameter),
            ("via_drill", c.via_hole),
            ("microvia_diameter", c.microvia_diameter),
            ("microvia_drill", c.microvia_hole),
            ("diff_pair_width", c.pair_width),
            ("diff_pair_gap", c.pair_gap),
        ];
        for (k, v) in sizes {
            if let Some(v) = v {
                json[k] = mm(v);
            }
        }
        json
    };
    let usual = NetClass {
        name: "Default".to_owned(),
        clearance: Some(200_000),
        track_width: Some(200_000),
        via_diameter: Some(600_000),
        via_hole: Some(300_000),
        microvia_diameter: Some(300_000),
        microvia_hole: Some(100_000),
        pair_width: Some(200_000),
        pair_gap: Some(250_000),
        nets: Vec::new(),
    };
    let (first, others) = match import.rules.classes.split_first() {
        Some((first, others)) => (first.over(&usual), others),
        None => (usual, &[][..]),
    };
    let mut classes = vec![class(&first, i32::MAX as usize)];
    classes[0]["name"] = json!("Default");
    classes.extend(others.iter().enumerate().map(|(i, c)| class(c, i)));
    // Those only marks in the schematic name have nothing to say yet, but must be there.
    for name in marked_classes(import) {
        if !classes.iter().any(|c| c["name"] == json!(name)) {
            classes.push(class(&NetClass { name, ..NetClass::default() }, classes.len() - 1));
        }
    }
    let patterns: Vec<Value> = others
        .iter()
        .flat_map(|c| c.nets.iter().map(|n| json!({ "netclass": c.name, "pattern": exactly(n) })))
        .collect();
    let variables: Map<String, Value> =
        import.variables.iter().map(|(k, v)| (k.clone(), json!(v))).collect();

    let severities = |all: &[(String, Severity)]| -> Map<String, Value> {
        all.iter().map(|(k, v)| (k.clone(), json!(v.word()))).collect()
    };
    let mut project = json!({
        "board": { "design_settings": { "rule_severities": severities(&import.severities), "rules": limits, "meta": { "version": 2 } } },
        "meta": { "filename": format!("{name}.kicad_pro"), "version": 3 },
        "net_settings": {
            "classes": classes,
            "meta": { "version": 5 },
            "netclass_patterns": patterns,
        },
        "text_variables": variables,
    });
    if !import.rules.part_classes.is_empty() {
        let assignment = |(class, parts): &(String, Vec<String>)| {
            json!({
                "component_class": class,
                "conditions": { "REFERENCE": { "primary": parts.join(",") } },
                "conditions_operator": "ANY",
            })
        };
        let all: Vec<Value> = import.rules.part_classes.iter().map(assignment).collect();
        project["component_class_settings"] = json!({
            "assignments": all,
            "meta": { "version": 0 },
            "sheet_component_classes": { "enabled": false },
        });
    }
    if let Some(s) = &import.schematic {
        project["schematic"] = schematic(s, name);
        project["erc"] = json!({
            "meta": { "version": 0 },
            "rule_severities": severities(&import.schematic_severities),
        });
    }
    serde_json::to_string_pretty(&project).expect("JSON values can be written") + "\n"
}

/// The net classes that marks on wires name.
fn marked_classes(import: &Import) -> Vec<String> {
    let flags = import.schematic.iter().flat_map(|s| &s.pages).flat_map(|p| &p.flags);
    let names = flags.flat_map(|f| &f.fields).filter(|f| f.name == "Netclass");
    names.map(|f| f.value.clone()).filter(|n| !n.is_empty() && !n.contains("${")).collect()
}

fn schematic(s: &Schematic, name: &str) -> Value {
    let mut out = json!({ "meta": { "version": 1 } });
    if s.tops.len() > 1 {
        let top = |i: &usize| {
            let (page, file) = (&s.pages[*i], page_file(s, *i, name));
            json!({ "filename": file, "name": page.name, "uuid": page.id() })
        };
        out["top_level_sheets"] = s.tops.iter().map(top).collect();
    }
    if !s.aliases.is_empty() {
        let all: Map<String, Value> =
            s.aliases.iter().map(|(name, members)| (name.clone(), json!(members))).collect();
        out["bus_aliases"] = Value::Object(all);
    }
    if !s.variants.is_empty() {
        out["variants"] = s.variants.iter().map(|v| json!({ "name": v })).collect();
    }
    if s.frame.is_some() {
        out["page_layout_descr_file"] = json!(super::FRAME);
    }
    out
}

/// A net's name as a pattern that matches nothing else.
fn exactly(net: &str) -> String {
    // KiCad tries patterns as text, with wildcards and as regular expressions.
    if !net.contains(['*', '?', '[', ']', '+', '(', ')', '|', '^', '$', '\\', '{', '}', '.']) {
        return net.to_owned();
    }
    let mut out = String::from("^");
    for c in net.chars() {
        if !c.is_alphanumeric() && !"_/-~#% ".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out + "$"
}

impl NetClass {
    /// This class with what it leaves open from another one.
    fn over(&self, o: &NetClass) -> NetClass {
        NetClass {
            name: self.name.clone(),
            clearance: self.clearance.or(o.clearance),
            track_width: self.track_width.or(o.track_width),
            via_diameter: self.via_diameter.or(o.via_diameter),
            via_hole: self.via_hole.or(o.via_hole),
            microvia_diameter: self.microvia_diameter.or(o.microvia_diameter),
            microvia_hole: self.microvia_hole.or(o.microvia_hole),
            pair_width: self.pair_width.or(o.pair_width),
            pair_gap: self.pair_gap.or(o.pair_gap),
            nets: self.nets.clone(),
        }
    }
}
