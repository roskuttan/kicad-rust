//! Design rules.

use super::net_name;
use crate::document::Document;
use ecad_geom::Nm;
use ecad_import::board::Board;
use ecad_import::rules::Minimum;
use ecad_import::{Level, NetClass, Report, Rules};
use serde_json::{Map, Value};

fn length(rule: &Map<String, Value>, names: &[&str]) -> Option<Nm> {
    let value = names.iter().find_map(|n| rule.get(*n))?;
    let number = value.as_f64().or_else(|| crate::record::number(value.as_str()?))?;
    Some(crate::record::length(number)).filter(|v| *v > 0)
}

fn class(name: &str, rule: &Map<String, Value>) -> NetClass {
    NetClass {
        name: name.to_owned(),
        clearance: length(rule, &["clearance"]),
        track_width: length(rule, &["trackWidth"]),
        via_diameter: length(rule, &["viaHoleDiameter"]),
        via_hole: length(rule, &["viaHoleD", "viaHoleDrill"]),
        ..NetClass::default()
    }
}

/// The default rule is for all nets, and others are for the nets that name them.
pub fn rules(d: &Document, board: &Board, report: &mut Report) -> Rules {
    let mut out = Rules::default();
    classes(d, &mut out, report);
    // It looks at nothing but the copper.
    out.minimum = Minimum {
        clearance: Some(0),
        track_width: Some(0),
        hole_to_hole: Some(0),
        hole_clearance: Some(0),
        edge_clearance: Some(0),
        ..Minimum::default()
    };
    out.minimum.allow_present(board);
    out
}

fn classes(d: &Document, out: &mut Rules, report: &mut Report) {
    let Some(Value::Object(all)) = d.content.get("DRCRULE") else { return };
    if let Some(Value::Object(rule)) = all.get("Default") {
        out.classes.push(class("Default", rule));
    }
    for (name, rule) in all.iter().filter(|(n, _)| *n != "Default") {
        let Value::Object(rule) = rule else { continue };
        if !rule.contains_key("trackWidth") {
            continue;
        }
        let mut one = class(name, rule);
        let own = rule.get("nets").and_then(Value::as_array).into_iter().flatten();
        one.nets = own.filter_map(Value::as_str).map(net_name).collect();
        // Nets can also name their rule.
        let nets = all.get("nets").and_then(Value::as_object).into_iter().flatten();
        let named = nets.filter(|(_, rule)| rule.as_str() == Some(name));
        one.nets.extend(named.map(|(net, _)| net_name(net)));
        if one.nets.is_empty() {
            let text = "Design rules that name no nets. They are here as net classes, which nets can be put into";
            report.item(Level::Changed, text, name.as_str());
        }
        out.classes.push(one);
    }
}
