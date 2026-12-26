//! Makes the packages that KiCad's library team describes, and compares the pads with theirs.
//!
//! `ECAD_PACKAGE_DATA` is `data/package` of a checkout of
//! <https://gitlab.com/kicad/libraries/kicad-footprint-generator>.

use ecad_library::pack::built_in;
use ecad_package::{Area, Package, Pins, Size};
use ecad_sexpr::Doc;
use serde_yaml_ng::{Mapping, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

fn size_of(spec: &Mapping, name: &str) -> Option<Size> {
    let number = |v: &Value| match v {
        Value::Number(n) => n.as_f64(),
        _ => None,
    };
    let from =
        |min: Option<f64>, nominal: Option<f64>, max: Option<f64>, tolerance: Option<&Value>| {
            let middle = || Some((min.or(max)? + max.or(min)?) / 2.0);
            let nominal = nominal.or_else(middle)?;
            if let (Some(min), Some(max)) = (min, max) {
                return Some(Size::new(min, nominal, max));
            }
            let (less, more) = match tolerance {
                None => (0.0, 0.0),
                Some(Value::Sequence(s)) => {
                    let (a, b) = (number(s.first()?)?, number(s.get(1)?)?);
                    (a.min(b).abs(), if a * b < 0.0 { a.max(b) } else { b.abs() })
                }
                Some(t) => (number(t)?, number(t)?),
            };
            Some(Size::new(nominal - less, nominal, nominal + more))
        };
    let part = |end: &str| spec.get(format!("{name}{end}").as_str());
    let plain = |end: &str| part(end).and_then(number);
    if ["_min", "_max", "_tol"].iter().any(|e| part(e).is_some()) {
        return from(plain("_min"), plain(""), plain("_max"), part("_tol"));
    }
    match part("")? {
        Value::Mapping(m) => {
            let of = |n: &str| m.get(n).and_then(number);
            from(of("minimum"), of("nominal"), of("maximum"), m.get("tolerance"))
        }
        Value::Number(n) => Some(Size::exact(n.as_f64()?)),
        Value::String(s) => s.parse().ok(),
        _ => None,
    }
}

/// Everything in these files, with what they take from others filled in.
fn specs(folder: &Path) -> Vec<(String, Mapping)> {
    let mut out = Vec::new();
    let mut paths: Vec<_> = std::fs::read_dir(folder).unwrap().map(|f| f.unwrap().path()).collect();
    paths.sort();
    for path in paths.iter().filter(|p| !p.to_string_lossy().contains("cq_parameters")) {
        let text = std::fs::read_to_string(path).unwrap();
        let all = match serde_yaml_ng::from_str::<Mapping>(&text) {
            Ok(all) => all,
            Err(e) => {
                println!("cannot read {}: {e}", path.display());
                continue;
            }
        };
        let defaults = all.get("default_parameters").and_then(Value::as_mapping);
        let defaults = defaults.cloned().unwrap_or_default();
        for (name, spec) in &all {
            let (Some(name), Some(spec)) = (name.as_str(), spec.as_mapping()) else { continue };
            if name == "default_parameters" {
                continue;
            }
            let mut chain = vec![spec];
            while let Some(base) = chain[chain.len() - 1].get("inherit").and_then(|b| all.get(b)) {
                chain.push(base.as_mapping().unwrap());
            }
            let mut whole = defaults.clone();
            for spec in chain.into_iter().rev() {
                whole.extend(spec.clone());
            }
            out.push((name.to_owned(), whole));
        }
    }
    out
}

/// Changes by hand that no dimension of the package explains.
const BY_HAND: [&str; 17] = [
    "pad_overrides",
    "EP_size_x_overwrite",
    "pad_to_pad_min_x_overwrite",
    "pad_to_pad_min_y_overwrite",
    "pad_size_y_overwrite",
    "heel_reduction",
    "edge_heel_reduction",
    "pad_width",
    "ipc_density",
    "force_small_pitch_ipc_definition",
    "pin_count",
    "pitch_x",
    "lead_center_pos_x",
    "lead_center_to_center_x",
    "pad_numbers",
    "chamfer_edge_pins",
    "pin_numbering",
];

fn leads(spec: &Mapping, is_no_lead: bool) -> Option<Package> {
    let size = |name: &str| size_of(spec, name);
    let count = |name: &str| Some(spec.get(name)?.as_u64()? as u32);
    let text = |name: &str| spec.get(name).and_then(Value::as_str);
    let gaps = |name: &str| match spec.get(name) {
        Some(Value::Sequence(all)) => all.iter().filter_map(|v| Some(v.as_u64()? as u32)).collect(),
        one => one.and_then(Value::as_u64).map(|n| n as u32).into_iter().collect::<Vec<_>>(),
    };
    let (deleted, hidden) = (gaps("deleted_pins"), gaps("hidden_pins"));
    let pins = Pins {
        rows: count("num_pins_y")?,
        columns: count("num_pins_x")?,
        keeps_numbers: !hidden.is_empty(),
        gaps: if hidden.is_empty() { deleted } else { hidden },
    };
    let middle = size("EP_size_x").zip(size("EP_size_y")).map(|(x, y)| [x, y]);
    let name = text("device_type").unwrap_or("").to_owned();
    let body = [size("body_size_x")?, size("body_size_y")?];
    let pitch = spec.get("pitch")?.as_f64()?;
    let lead_width = size("lead_width")?;
    Some(if is_no_lead {
        let inset = size("lead_to_edge").unwrap_or_default();
        let of_side = |side: &str| match size("body_to_inside_lead_edge") {
            Some(inside) => Some(inside - inset),
            None => size(side).or(size("lead_len")),
        };
        let lead_length = [of_side("lead_len_H")?, of_side("lead_len_V")?];
        let is_turned = false;
        Package::NoLead {
            name,
            body,
            lead_length,
            lead_width,
            inset,
            pitch,
            pins,
            middle,
            is_turned,
        }
    } else {
        let across = size("overall_size_x").or(size("overall_size_y"))?;
        let down = size("overall_size_y").or(size("overall_size_x"))?;
        let is_flat = text("lead_type") == Some("flat_lead");
        let lead_length = size("lead_len")?;
        let span = [across, down];
        Package::GullWing {
            name,
            body,
            span,
            lead_length,
            lead_width,
            pitch,
            pins,
            middle,
            is_flat,
            first: None,
        }
    })
}

fn balls(spec: &Mapping) -> Option<Package> {
    let size = |name: &str| size_of(spec, name);
    let number = |name: &str| spec.get(name)?.as_f64();
    let pitch = number("pitch")
        .map(|p| [p, p])
        .or(number("pitch_x").zip(number("pitch_y")).map(|(x, y)| [x, y]))?;
    let skips = spec.get("pad_skips").and_then(Value::as_sequence);
    let without: Vec<String> =
        skips.into_iter().flatten().filter_map(|s| s.as_str().map(str::to_owned)).collect();
    Some(Package::Balls {
        name: spec.get("device_type").and_then(Value::as_str).unwrap_or("BGA").to_owned(),
        body: [size("body_size_x")?, size("body_size_y")?],
        ball: size("ball_diameter")?,
        pitch,
        columns: number("layout_x")? as u32,
        rows: number("layout_y")? as u32,
        without,
    })
}

/// Pads with a number in a file.
fn pads_of(text: String) -> Vec<(String, Area)> {
    let doc = Doc::parse(text).unwrap();
    let pads = doc.find_all(doc.root(), "pad").filter_map(|p| {
        let number = doc.text(doc.arg(p, 0)?).into_owned();
        let two = |name: &str| {
            let n = doc.find(p, name)?;
            let v = |i| doc.raw(doc.arg(n, i)?).parse::<f64>().ok();
            Some((v(0)?, v(1)?))
        };
        Some((number, Area { at: two("at")?, size: two("size")? }))
    });
    pads.filter(|(number, _)| !number.is_empty()).collect()
}

#[test]
#[ignore = "needs ECAD_PACKAGE_DATA"]
fn pads_are_those_of_kicad() {
    let folder = std::env::var("ECAD_PACKAGE_DATA").unwrap();
    let theirs: HashMap<&str, _> =
        built_in().footprints.iter().flat_map(|l| &l.parts).map(|p| (p.name.as_str(), p)).collect();
    let mut wrong = Vec::new();
    let (mut same, mut compared) = (0, 0);
    for kind in ["gullwing", "no_lead", "grid_array"] {
        let mut left: BTreeMap<String, usize> = BTreeMap::new();
        let mut leave = |why: &str| *left.entry(why.to_owned()).or_default() += 1;
        let before = (same, compared);
        for (id, spec) in specs(&Path::new(&folder).join(kind)) {
            if let Some(by_hand) = BY_HAND.iter().find(|n| spec.contains_key(**n)) {
                leave(by_hand);
                continue;
            }
            let is_inset = size_of(&spec, "lead_to_edge").is_some_and(|s| s.nominal > 0.0);
            if spec.get("ipc_class").and_then(Value::as_str) == Some("qfn_pull_back") && !is_inset {
                leave("another kind of contact than the dimensions say");
                continue;
            }
            let has = |names: &[&str]| names.iter().any(|n| spec.contains_key(*n));
            if kind == "grid_array"
                && has(&[
                    "pad_size",
                    "row_skips",
                    "row_names",
                    "staggered",
                    "layouts",
                    "secondary_layouts",
                    "offset_x",
                ])
            {
                leave("a layout by hand");
                continue;
            }
            let package =
                if kind == "grid_array" { balls(&spec) } else { leads(&spec, kind == "no_lead") };
            let Some(package) = package else {
                leave("dimensions are missing");
                continue;
            };
            let made = match package.footprint(Default::default()) {
                Ok(made) => made,
                Err(e) => {
                    wrong.push(format!("{id}: {e}"));
                    continue;
                }
            };
            let text = |n: &str| {
                spec.get(n).and_then(Value::as_str).map_or(String::new(), |t| format!("{t}_"))
            };
            let full = text("manufacturer") + &text("part_number") + &made.name;
            let named = [full, id.clone()];
            let Some(part) = named.iter().find_map(|n| theirs.get(n.as_str())) else {
                leave("not in the library under this name");
                continue;
            };
            compared += 1;
            let theirs = pads_of(built_in().text(part).unwrap());
            let near = |a: f64, b: f64| (a - b).abs() < 2e-4;
            // Some makers say how large the pads of their balls have to be.
            let is_given = has(&["pad_diameter"]);
            let is_same = |a: &Area, b: &Area| {
                near(a.at.0, b.at.0)
                    && near(a.at.1, b.at.1)
                    && (is_given || near(a.size.0, b.size.0) && near(a.size.1, b.size.1))
            };
            let bad = made
                .pads
                .iter()
                .find(|(n, a)| !theirs.iter().any(|(m, b)| n == m && is_same(a, b)));
            match bad {
                None if theirs.len() == made.pads.len() => same += 1,
                None => wrong.push(format!(
                    "{}: {} pads, not {}",
                    part.name,
                    made.pads.len(),
                    theirs.len()
                )),
                Some((n, a)) => {
                    let b = theirs.iter().find(|(m, _)| m == n).map(|(_, b)| b);
                    wrong.push(format!("{}: pad {n} {a:?}, not {b:?}", part.name));
                }
            }
            // What is written is what was counted.
            assert_eq!(pads_of(made.text).len(), made.pads.len());
        }
        println!(
            "{kind}: {} of {} the same; left out: {left:?}",
            same - before.0,
            compared - before.1
        );
    }
    println!("{}", wrong.join("\n"));
    println!("{same} of {compared} the same");
    assert!(same * 100 >= compared * 97);
}
