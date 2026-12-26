//! Compares two boards made of the same file, such as our import and KiCad's: `against OURS KICADS…`,
//! in pairs. Says how many pads, vias, tracks and labels are the same, and shows some that are not.

use ecad_board::{Board, Layer, PadShape, Text};
use ecad_geom::{Pt, pt};
use std::collections::BTreeMap;

const NEAR: i64 = 2_000;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    for pair in args.chunks_exact(2) {
        let open = |path: &str| {
            let text = std::fs::read_to_string(path).expect("the file can be read");
            Board::parse(text).expect("the file is a board")
        };
        compare(&pair[0], &open(&pair[0]), &open(&pair[1]));
    }
}

fn reference(texts: &[Text]) -> &str {
    let t = texts.iter().find(|t| t.field.as_deref() == Some("Reference"));
    t.map_or("", |t| t.text.as_str())
}

/// Everything with a place, by a name that is the same in both, and what it is like there.
fn things(b: &Board, kind: &str) -> BTreeMap<String, Vec<(Pt, String)>> {
    let mut out: BTreeMap<String, Vec<(Pt, String)>> = BTreeMap::new();
    let mut add = |key: String, at: Pt, about: String| {
        out.entry(key).or_default().push((at, about));
    };
    let um = |v: i32| (f64::from(v) / 1000.0).round();
    let net = |n: ecad_board::NetId| b.nets.get(n.0 as usize).cloned().unwrap_or_default();
    match kind {
        "pads" => {
            for f in &b.footprints {
                for p in f.pads.iter().filter(|p| !p.number.is_empty()) {
                    let size = |l| {
                        let c = p.stack.on(l);
                        let turned = (p.angle.0 / 90.0).round() as i64 % 2 != 0;
                        let (x, y) = if turned { (c.size.y, c.size.x) } else { (c.size.x, c.size.y) };
                        match c.shape {
                            PadShape::Custom { .. } => "custom".into(),
                            _ => format!("{}x{}", um(x), um(y)),
                        }
                    };
                    let on = |l| if p.layers.contains(l) { size(l) } else { "-".into() };
                    let drill = p.drill.map_or(0.0, |d| um(d.size.x.max(d.size.y)));
                    let about = format!(
                        "{} {} drill {drill} net {}",
                        on(Layer::F_CU),
                        on(Layer::B_CU),
                        net(p.net)
                    );
                    let at = p.position;
                    add(format!("{}.{}", reference(&f.texts), p.number), at, about);
                }
            }
        }
        "vias" => {
            for v in &b.vias {
                add(net(v.net), v.position, format!("drill {}", um(v.drill)));
            }
        }
        "tracks" => {
            for t in &b.tracks {
                let mid = pt((t.start.x / 2) + (t.end.x / 2), (t.start.y / 2) + (t.end.y / 2));
                let arc = if t.mid.is_some() { " arc" } else { "" };
                let about = format!("{} width {}{arc}", t.layer.name(), um(t.width));
                add(net(t.net), t.mid.unwrap_or(mid), about);
            }
        }
        _ => {
            for f in &b.footprints {
                for t in f.texts.iter().filter(|t| t.visible) {
                    let Some(field) = &t.field else { continue };
                    let about = format!(
                        "{} {}x{} {} {:?} {:?}{} {}",
                        t.layer.name(),
                        um(t.size.x),
                        um(t.size.y),
                        t.angle.0.rem_euclid(360.0),
                        t.h_align,
                        t.v_align,
                        if t.mirror { " mirror" } else { "" },
                        t.text,
                    );
                    let at = t.position;
                    add(format!("{} {field}", reference(&f.texts)), at, about);
                }
            }
        }
    }
    out
}

fn compare(name: &str, ours: &Board, other: &Board) {
    let short = name.rsplit('/').next().unwrap_or(name);
    // KiCad moves boards to the middle of the page.
    let (a, b) = (things(ours, "pads"), things(other, "pads"));
    let mut moves: BTreeMap<(i64, i64), usize> = BTreeMap::new();
    for (key, places) in &a {
        if let (Some(p), Some(q)) = (places.first(), b.get(key).and_then(|v| v.first())) {
            let d = |a: i32, b: i32| (i64::from(a) - i64::from(b)) / 1000;
            *moves.entry((d(p.0.x, q.0.x), d(p.0.y, q.0.y))).or_default() += 1;
        }
    }
    let by = moves.iter().max_by_key(|m| m.1).map_or((0, 0), |m| *m.0);
    println!("{short}: moved by {:?} um", by);
    for kind in ["pads", "vias", "tracks", "labels"] {
        let (a, b) = (things(ours, kind), things(other, kind));
        let (mut same, mut odd) = (0, Vec::new());
        let mut left = b.clone();
        for (key, places) in &a {
            for (at, about) in places {
                let there = left.entry(key.clone()).or_default();
                let far = |q: Pt| {
                    let x = i64::from(at.x) - i64::from(q.x) - by.0 * 1000;
                    let y = i64::from(at.y) - i64::from(q.y) - by.1 * 1000;
                    x.abs().max(y.abs())
                };
                let near = (0..there.len()).min_by_key(|i| (far(there[*i].0), there[*i].1 != *about));
                let Some(i) = near else {
                    odd.push(format!("only ours: {key} {about}"));
                    continue;
                };
                let (q, theirs) = there.remove(i);
                let away = far(q);
                if away <= NEAR && theirs == *about {
                    same += 1;
                } else {
                    odd.push(format!("{key}: {about} | {theirs} | {} um away", away));
                }
            }
        }
        let rest = left.iter().flat_map(|(k, v)| v.iter().map(move |t| (k, t)));
        let rest: Vec<String> = rest.map(|(k, t)| format!("only theirs: {k} {}", t.1)).collect();
        println!("  {kind}: {same} same, {} not, {} only theirs", odd.len(), rest.len());
        let step = (odd.len() / 5).max(1);
        odd.iter().step_by(step).take(6).for_each(|l| println!("    {l}"));
        rest.iter().step_by((rest.len() / 2).max(1)).take(3).for_each(|l| println!("    {l}"));
    }
}
