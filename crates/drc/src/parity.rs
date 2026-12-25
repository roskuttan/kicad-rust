//! Whether the board has what its schematic asks for: the same parts, with the same settings and
//! fields, and each pad on the net of its pin.

use crate::Kind;
use crate::report::Report;
use crate::site::Site;
use ecad_board::{Footprint, Pad, PadKind, Text};
use ecad_finding::Finding;
use ecad_geom::Pt;
use ecad_rules::{Item, matches_ignoring_case};
use ecad_scene::shown;
use ecad_schematic::{Component, ComponentVariant, Terminal};
use ecad_sexpr::NodeId;
use std::collections::{HashMap, HashSet};

/// Nets without a name of their own start with one of these.
const UNNAMED: [&str; 2] = ["Net-(", "unconnected-("];

pub(crate) fn parity(site: &Site) -> Vec<Finding<Kind>> {
    let Some(components) = site.components else { return Vec::new() };
    let mut report = Report::new(site);
    duplicates(&mut report);
    let mut by_name: HashMap<&str, Vec<&Footprint>> = HashMap::new();
    for f in &site.board.footprints {
        by_name.entry(f.reference()).or_default().push(f);
    }
    for c in components {
        let c = Wanted { c, varied: c.variants.iter().find(|v| v.name.eq_ignore_ascii_case(site.board.variant())) };
        // Another footprint in a variant can be a second one of the same name.
        let all = by_name.get(&*c.c.reference).map_or(&[][..], Vec::as_slice);
        let Some(f) = all.iter().find(|f| f.lib_id == c.footprint()).or(all.first()) else {
            let message = format!("Missing footprint {} ({})", c.c.reference, c.value());
            told(&mut report, Kind::MissingFootprint, Pt::default(), message, &[]);
            continue;
        };
        attributes(&mut report, &c, f);
        fields(&mut report, &c, f);
        nets(&mut report, &c, f);
    }
    let known: HashSet<&str> = components.iter().map(|c| c.reference.as_str()).collect();
    for f in site.board.footprints.iter().filter(|f| !f.has_attribute("board_only")) {
        if !known.contains(f.reference()) {
            report.add(Kind::ExtraFootprint, None, "", f.transform.translate, None, &[Item::Footprint(f)]);
        }
    }
    report.found
}

fn told<'a, 'r>(
    report: &'r mut Report<'_, 'a>,
    kind: Kind,
    at: Pt,
    message: String,
    items: &[Item<'a>],
) -> Option<&'r mut Finding<Kind>> {
    let finding = report.add(kind, None, "", at, None, items)?;
    finding.message = message;
    Some(finding)
}

/// Several footprints with one name.
fn duplicates(report: &mut Report) {
    let mut first: HashMap<String, &Footprint> = HashMap::new();
    for f in &report.site.board.footprints {
        let known = *first.entry(f.reference().to_lowercase()).or_insert(f);
        if known.node != f.node && !f.has_attribute("board_only") {
            let items = [Item::Footprint(f), Item::Footprint(known)];
            report.add(Kind::DuplicateFootprints, None, "", f.transform.translate, None, &items);
        }
    }
}

/// A component as it is in the variant that is chosen for the board.
struct Wanted<'a> {
    c: &'a Component,
    varied: Option<&'a ComponentVariant>,
}

impl<'a> Wanted<'a> {
    fn varied(&self, name: &str) -> Option<&'a str> {
        let field = self.varied?.fields.iter().find(|(n, _)| n == name)?;
        Some(&field.1)
    }

    fn value(&self) -> &'a str {
        self.varied("Value").unwrap_or(&self.c.value).trim()
    }

    fn footprint(&self) -> &'a str {
        self.varied("Footprint").map(str::trim).filter(|id| !id.is_empty()).unwrap_or(self.c.footprint.trim())
    }

    /// What is written about a part besides its name, value and footprint.
    fn fields(&self) -> Vec<(&'a str, &'a str)> {
        const OTHERS: [&str; 4] = ["Reference", "Value", "Footprint", "Component Class"];
        let own = self.c.fields.iter();
        let own = own.map(|(name, value)| (name.as_str(), self.varied(name).unwrap_or(value)));
        let mut all: Vec<_> = own.collect();
        for (name, value) in self.varied.into_iter().flat_map(|v| &v.fields) {
            if !all.iter().any(|(n, _)| n == name) {
                all.push((name, value));
            }
        }
        all.retain(|(name, _)| !OTHERS.contains(name));
        for name in ALWAYS_THERE {
            if !all.iter().any(|(n, _)| *n == name) {
                all.push((name, ""));
            }
        }
        // The schematic drops the space around the texts of fields that every part has.
        for (_, value) in all.iter_mut().filter(|(name, _)| ALWAYS_THERE.contains(name)) {
            *value = value.trim();
        }
        all
    }

    /// The pin of a pad. Units that share a pin can each give it a net, then one with a name counts.
    fn terminal(&self, number: &str) -> Option<&'a Terminal> {
        let mut all = self.c.terminals.iter().filter(|t| t.number == number);
        let has_name = |t: &&Terminal| !t.net.is_empty() && !UNNAMED.iter().any(|u| t.net.starts_with(u));
        all.clone().find(has_name).or_else(|| all.next())
    }
}

/// The value, the footprint, and whether the part is fitted and where it is listed.
fn attributes<'a>(report: &mut Report<'_, 'a>, c: &Wanted, f: &'a Footprint) {
    let (at, item) = (f.transform.translate, [Item::Footprint(f)]);
    let (name, wanted) = (&f.lib_id, c.footprint());
    let field = f.texts.iter().find(|t| t.field.as_deref() == Some("Value"));
    let value = field.map_or(String::new(), |t| text(report.site, f, t));
    if value != c.value() {
        let message = format!("Value ({value}) doesn't match symbol value ({})", c.value());
        told(report, Kind::FootprintSymbolMismatch, at, message, &item);
    }
    if name != wanted {
        let message = format!("{name} doesn't match footprint given by symbol ({wanted})");
        told(report, Kind::FootprintSymbolMismatch, at, message, &item);
    }
    let fits = |filter: &String| {
        let own = if filter.contains(':') { name } else { name.rsplit(':').next().unwrap_or(name) };
        matches_ignoring_case(filter, own)
    };
    if !c.c.filters.is_empty() && !c.c.filters.iter().any(fits) {
        let filters = c.c.filters.join(" ");
        let message = format!("{name} doesn't match symbol's footprint filters ({filters})");
        told(report, Kind::FootprintFiltersMismatch, at, message, &item);
    }
    let v = c.varied;
    let is_out = |own: Option<bool>, usual: bool| !own.unwrap_or(usual);
    let settings = [
        ("dnp", "Do not populate", v.and_then(|v| v.dnp).unwrap_or(c.c.dnp)),
        ("exclude_from_bom", "Exclude from bill of materials", is_out(v.and_then(|v| v.in_bom), c.c.in_bom)),
        ("exclude_from_sim", "Exclude from simulation", is_out(v.and_then(|v| v.in_simulation), c.c.in_simulation)),
        (
            "exclude_from_pos_files",
            "Exclude from position files",
            is_out(v.and_then(|v| v.in_position_files), c.c.in_position_files),
        ),
    ];
    for (word, title, is_on) in settings {
        if f.has_attribute(word) != is_on {
            report.add(Kind::FootprintSymbolMismatch, None, "", at, None, &item).into_iter().for_each(|f| {
                f.message += &format!(": '{title}' settings differ");
            });
        }
    }
}

/// A field of a footprint as people see it.
fn text(site: &Site, f: &Footprint, t: &Text) -> String {
    shown(&t.text, site.board, Some(f), &t.layer.name())
}

/// Fields that each part and each footprint has, also if the file leaves them out.
const ALWAYS_THERE: [&str; 2] = ["Datasheet", "Description"];

/// The first field that differs gives the message, as in KiCad, and all of them the details.
fn fields<'a>(report: &mut Report<'_, 'a>, c: &Wanted, f: &'a Footprint) {
    let of_board = |name: &str| f.texts.iter().find(|t| t.field.as_deref() == Some(name));
    // KiCad 6 and 7 have them without a place, and one under another name.
    let doc = &report.site.board.doc;
    let without_place = |name: &str| {
        let old = if name == "Description" { "ki_description" } else { name };
        let is_it = |n: &NodeId| doc.arg(*n, 0).is_some_and(|a| [name, old].contains(&&*doc.text(a)));
        doc.find_all(f.node, "property").find(is_it).and_then(|n| doc.arg(n, 1)).map(|v| doc.text(v).into_owned())
    };
    let mut differ = Vec::new();
    for (name, value) in c.fields() {
        let own = of_board(name).map(|t| text(report.site, f, t)).or_else(|| without_place(name));
        let Some(own) = own.or_else(|| ALWAYS_THERE.contains(&name).then(String::new)) else {
            differ.push(format!("Missing symbol field '{name}' in footprint"));
            continue;
        };
        // Older versions of KiCad write `~` for no datasheet.
        let is_blank = |value: &str| matches!(value, "" | "~");
        if own != value && !(name == "Datasheet" && is_blank(&own) && is_blank(value)) {
            differ.push(format!("Field '{name}' differs (PCB: '{own}', Schematic: '{value}')"));
        }
    }
    let Some(first) = differ.first().cloned() else { return };
    let at = f.transform.translate;
    if let Some(finding) = told(report, Kind::FootprintSymbolFieldMismatch, at, first, &[Item::Footprint(f)])
        && differ.len() > 1
    {
        finding.details = differ.into_iter().map(|d| d + ".").collect();
    }
}

/// Pads on another net than their pins, and those of only one of the two.
fn nets<'a>(report: &mut Report<'_, 'a>, c: &Wanted, f: &'a Footprint) {
    let at = f.transform.translate;
    let doc = &report.site.board.doc;
    let has_cross = |p: &Pad| {
        let kind = doc.find(p.node, "pintype").and_then(|n| doc.arg(n, 0));
        kind.is_some_and(|k| doc.text(k).contains("no_connect"))
    };
    for p in f.pads.iter().filter(|p| can_have_number(p)) {
        let net = report.site.net_name(p.net);
        let message = match c.terminal(&p.number).map(|t| &*t.net) {
            None | Some("") if net.is_empty() => continue,
            None => "No corresponding pin found in schematic".to_owned(),
            Some(wanted) if net.is_empty() => format!("Pad missing net given by schematic ({wanted})"),
            Some(wanted) => {
                let follows = |more: &str| net.strip_prefix(wanted).is_some_and(|rest| rest.starts_with(more));
                let is_open = net.starts_with("unconnected-") && follows("") || has_cross(p) && follows("_");
                if net == wanted || is_open {
                    continue;
                }
                format!("Pad net ({net}) doesn't match net given by schematic ({wanted})")
            }
        };
        told(report, Kind::NetConflict, at, message, &[Item::Pad(f, p)]);
    }
    for t in &c.c.terminals {
        if !f.pads.iter().any(|p| number(p) == t.number) {
            let is_open = t.net.starts_with("unconnected-");
            let pin = if is_open { t.number.clone() } else { format!("{} ({})", t.number, t.net) };
            let message = format!("No pad found for pin {pin} in schematic");
            told(report, Kind::NetConflict, at, message, &[Item::Footprint(f)]);
        }
    }
}

fn can_have_number(p: &Pad) -> bool {
    p.kind != PadKind::Mechanical && p.layers.iter().any(|l| l.is_copper())
}

/// What the file says is not a number if the pad can't have one.
fn number(p: &Pad) -> &str {
    if p.kind == PadKind::Mechanical { "" } else { &p.number }
}
