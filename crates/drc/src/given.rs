//! What people ask for in rules and settings that can't be, and conditions of theirs that fail.

use crate::Kind;
use crate::describe::place;
use crate::report::Report;
use crate::sheet::with_cells;
use crate::site::Site;
use ecad_board::{Layer, PadKind};
use ecad_finding::Finding;
use ecad_geom::Pt;
use ecad_rules::{self as rules, Item, Limit};
use std::collections::BTreeSet;

/// Copper on layers that the board does not have.
pub(crate) fn on_missing_layers(site: &Site) -> Vec<Finding<Kind>> {
    let items: Vec<Item> = Item::all(site.board).flat_map(with_cells).map(|i| i.0).collect();
    site.each(&items, |report, &item| {
        let is_missing = |l: &Layer| l.is_copper() && !site.copper.contains(*l);
        let layer = match item {
            // Holes go through all layers, and zones of footprints name inner layers in general.
            Item::Pad(_, p) if matches!(p.kind, PadKind::ThroughHole | PadKind::Mechanical) => None,
            Item::Footprint(_) | Item::Zone(..) | Item::Other(..) | Item::Board => None,
            Item::Pad(..) => item.main_layer(site.board).filter(is_missing),
            Item::Via(v) => [v.top, v.bottom].into_iter().find(is_missing),
            _ => item.layers(site.board).iter().find(is_missing),
        };
        if let Some(layer) = layer {
            let detail = format!("(layer {})", site.rules.layer_name(layer));
            report.add(Kind::ItemOnDisabledLayer, None, &detail, place(item), None, &[item]);
        }
    })
}

/// Rules that only say what has to be true.
pub(crate) fn assertions(site: &Site) -> Vec<Finding<Kind>> {
    if !site.rules.has(rules::Kind::Assertion) {
        return Vec::new();
    }
    let items: Vec<Item> = Item::all(site.board).flat_map(with_cells).map(|i| i.0).collect();
    site.each(&items, |report, &item| {
        if matches!(item, Item::Other(..) | Item::Board) {
            return;
        }
        for (rule, _, layer) in site.check.failed_assertions(item) {
            let limit = Limit::of(rules::Kind::Assertion, rule);
            let detail = format!("({})", limit.title());
            report.add(Kind::AssertionFailure, Some(&limit), &detail, place(item), layer, &[item]);
        }
    })
}

/// Net classes that ask for a tuning profile that the project does not have, and those with a name
/// that rules can't contain.
pub(crate) fn net_classes(site: &Site) -> Vec<Finding<Kind>> {
    let (mut report, settings) = (Report::new(site), &site.rules.settings);
    let classes = &settings.net_classes;
    for (name, class) in &classes.classes {
        let Some(profile) = class.tuning_profile() else { continue };
        if !settings.tuning_profiles.iter().any(|p| p.name == profile) {
            let detail = format!("(Net Class: {name}, Tuning Profile: {profile})");
            report.add(Kind::MissingTuningProfile, None, &detail, Pt::default(), None, &[]);
        }
    }
    let assigned = classes.assignments.values().flatten().map(String::as_str);
    let named = classes.classes.values().map(|c| &c.name[..]).chain([&classes.default.name[..]]);
    // The backslash would swallow the quote after the name.
    let bad: BTreeSet<&str> = named.chain(assigned).filter(|n| n.ends_with('\\')).collect();
    for name in bad {
        if let Some(f) = report.add(Kind::GenericWarning, None, "", Pt::default(), None, &[]) {
            f.message =
                format!("Net class '{name}' cannot be used in rules; its clearance and width are not checked");
        }
    }
    report.found
}
