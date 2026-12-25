//! Takes the supporting parts out of finished designs and counts how many come back right.
//!
//! `measure FOLDER [-- FILE.kicad_sch...]`: `FOLDER` holds one folder for each project. Every
//! project is judged with what was learnt from the others only. With files after `--`, those are
//! judged with everything in the folder.

use ecad_helper::around::Far;
use ecad_helper::suggest::{FACTS, Facts, Sort, Weights, is_large, weigh};
use ecad_helper::table::Table;
use ecad_helper::view::{Kind, View};
use ecad_roles::NetKind;
use ecad_schematic::{Design, Nets};
use rayon::prelude::*;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

const PARTS: usize = 8;

pub struct Project {
    pub path: PathBuf,
    pub views: Vec<View>,
    /// The names that KiCad gave its parts, which stay when a project is copied.
    ids: HashSet<u64>,
}

fn hash(t: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::hash::DefaultHasher::new();
    t.hash(&mut h);
    h.finish()
}

fn files(at: &Path, out: &mut Vec<PathBuf>) {
    let Ok(dir) = std::fs::read_dir(at) else { return };
    for e in dir.flatten() {
        let Ok(kind) = e.file_type() else { continue };
        let path = e.path();
        if kind.is_dir() && e.file_name() != ".git" {
            files(&path, out);
        } else if kind.is_file() && path.extension().is_some_and(|e| e == "kicad_sch") {
            out.push(path);
        }
    }
}

/// The schematics that no other one uses as a sheet.
fn roots(all: &[PathBuf]) -> Vec<PathBuf> {
    let mut used: HashSet<PathBuf> = HashSet::new();
    for f in all {
        let Ok(text) = std::fs::read_to_string(f) else { continue };
        for key in ["\"Sheetfile\" \"", "\"Sheet file\" \""] {
            for part in text.split(key).skip(1) {
                let name = part.split('"').next().unwrap_or("");
                let place = f.with_file_name("").join(name);
                used.insert(place.canonicalize().unwrap_or(place));
            }
        }
    }
    all.iter().filter(|f| !f.canonicalize().is_ok_and(|f| used.contains(&f))).cloned().collect()
}

fn view(f: &Path) -> Option<View> {
    // Files from anywhere: a broken one must not stop the count.
    std::panic::catch_unwind(|| {
        let design = Design::load(f).ok()?;
        Some(View::of(&design, &Nets::new(&design)))
    })
    .ok()?
}

/// Only what its owner put under an open licence is learnt from.
fn is_open(path: &Path) -> bool {
    let Ok(dir) = std::fs::read_dir(path) else { return false };
    let text: String = dir
        .flatten()
        .filter(|e| {
            let name = e.file_name().to_string_lossy().to_uppercase();
            ["LICENSE", "LICENCE", "COPYING"].iter().any(|l| name.starts_with(l))
                && e.file_type().is_ok_and(|t| t.is_file())
        })
        .filter_map(|e| std::fs::read(e.path()).ok())
        .map(|b| String::from_utf8_lossy(&b).to_uppercase())
        .collect();
    let open = [
        "CERN",
        "PERMISSION IS HEREBY GRANTED, FREE",
        "GENERAL PUBLIC LICENSE",
        "APACHE LICENSE",
        "SOLDERPAD",
        "REDISTRIBUTION AND USE",
        "CREATIVE COMMONS",
        "UNLICENSE",
        "PUBLIC DOMAIN",
        "MOZILLA PUBLIC",
        "MIT LICENSE",
    ];
    open.iter().any(|o| text.contains(o))
        && !text.contains("NONCOMMERCIAL")
        && !text.contains("NODERIV")
}

fn project(path: &Path) -> Option<Project> {
    if std::env::var_os("ALL").is_none() && !is_open(path) {
        return None;
    }
    let mut all = Vec::new();
    files(path, &mut all);
    all.sort();
    let mut ids = HashSet::new();
    for f in &all {
        let Ok(text) = std::fs::read_to_string(f) else { continue };
        ids.extend(
            text.split("(uuid ")
                .skip(1)
                .filter_map(|t| t.split(')').next())
                .map(|t| hash(t.trim_matches('"'))),
        );
    }
    let views: Vec<View> =
        roots(&all).iter().filter_map(|f| view(f)).filter(|v| !v.chips.is_empty()).collect();
    (!views.is_empty()).then(|| Project { path: path.to_owned(), views, ids })
}

fn learn(projects: &[&Project]) -> Table {
    let mut table = Table::default();
    projects.iter().for_each(|p| table.learn(&p.views));
    table
}

/// Suggestions with their facts and whether they were right.
type Lessons = [Vec<(Facts, bool)>; Sort::ALL.len()];

/// Finds the weights that make right suggestions likely and wrong ones unlikely (logistic
/// regression by Newton's method, held back a little).
fn fit(lessons: &[(Facts, bool)]) -> Facts {
    let mut w: Facts = [0.0; FACTS];
    for _ in 0..12 {
        let mut slope = w.map(|w| -w);
        let mut bend = [[0.0; FACTS]; FACTS];
        (0..FACTS).for_each(|i| bend[i][i] = 1.0);
        for (x, right) in lessons {
            let p = weigh(x, &w);
            for i in 0..FACTS {
                slope[i] += x[i] * (f64::from(*right) - p);
                (0..FACTS).for_each(|k| bend[i][k] += x[i] * x[k] * p * (1.0 - p));
            }
        }
        // Solve bend * step = slope.
        for i in 0..FACTS {
            for r in i + 1..FACTS {
                let f = bend[r][i] / bend[i][i];
                (i..FACTS).for_each(|k| bend[r][k] -= f * bend[i][k]);
                slope[r] -= f * slope[i];
            }
        }
        for i in (0..FACTS).rev() {
            let rest: f64 = (i + 1..FACTS).map(|k| bend[i][k] * slope[k]).sum();
            slope[i] = (slope[i] - rest) / bend[i][i];
        }
        (0..FACTS).for_each(|i| w[i] += slope[i].clamp(-3.0, 3.0));
    }
    w
}

/// What a part is about: its kind, the net it is on, and what it goes to.
type Place = (Kind, usize, usize);

#[derive(Default)]
struct Score {
    /// By kind of place: how many there were, and for each step of sureness how many were
    /// offered, right, with a value to compare, and with the right value.
    there: BTreeMap<&'static str, usize>,
    steps: BTreeMap<(&'static str, usize), [usize; 4]>,
    missed: BTreeMap<String, usize>,
    wrong: BTreeMap<String, usize>,
}

/// Which net a suggestion goes to: 0 ground, 1 supply, 2 a signal, else a net of the chip + 3.
fn far(view: &View, chip: usize, pin: usize, near: usize, far: &Far) -> usize {
    match far {
        Far::Ground => 0,
        Far::Supply => 1,
        Far::Signal => 2,
        Far::Pin(name) => {
            let mate = view.mate(chip, pin, name).map(|p| &view.chips[chip].pins[p]);
            let mate = mate
                .filter(|p| p.net.is_some_and(|n| n != near && view.kinds[n] == NetKind::Signal));
            mate.and_then(|p| p.net).map_or(2, |n| n + 3)
        }
    }
}

fn group(kind: Kind, near: NetKind, far: usize) -> &'static str {
    match (kind, near, far) {
        (Kind::Capacitor, NetKind::Supply, _) => "capacitors on supplies",
        (Kind::Resistor, _, 0 | 1) => "pull resistors",
        (Kind::Resistor, ..) => "resistors in signals",
        (Kind::Capacitor, ..) => "other capacitors",
        (Kind::Crystal, ..) => "crystals",
        _ => "coils, beads, diodes",
    }
}

const STEPS: [f64; 6] = [0.8, 0.65, 0.5, 0.35, 0.25, 0.15];

fn judge(
    table: &Table,
    view: &View,
    asked: &View,
    weights: &Weights,
    score: &mut Score,
    lessons: &mut Lessons,
) {
    // What is there. A part between two pins of a chip counts once.
    let mut real: HashMap<Place, Vec<(Option<f64>, bool)>> = HashMap::new();
    let mut done = HashSet::new();
    for c in 0..view.chips.len() {
        for h in view.hangs(c) {
            let near = view.chips[c].pins[h.pin].net.unwrap_or(0);
            if !done.insert((h.support, near)) {
                continue;
            }
            let to = far(view, c, h.pin, near, &h.far);
            if to >= 3 && to - 3 < near && done.contains(&(h.support, to - 3)) {
                continue;
            }
            let s = &view.supports[h.support];
            real.entry((s.kind, near, to)).or_default().push((s.value, false));
            *score.there.entry(group(s.kind, NetKind::Signal, to)).or_default() += 1;
        }
    }
    for s in view.supplies().iter().flatten() {
        for k in &s.capacitors {
            real.entry((Kind::Capacitor, s.net, 0))
                .or_default()
                .push((view.supports[*k].value, false));
            *score.there.entry(group(Kind::Capacitor, NetKind::Supply, 0)).or_default() += 1;
        }
    }
    let mut all = table.suggest(asked, weights, 0.0);
    all.sort_by(|a, b| b.sure.total_cmp(&a.sure));
    // Two chips on one net must not both bring a pull-up for it.
    let mut offered: HashSet<Place> = HashSet::new();
    for s in all {
        let sort = s.sort(asked) as usize;
        let near = view.chips[s.chip].pins[s.pin].net;
        // A pin that nobody uses gets a number of its own.
        let near = near.unwrap_or(1_000_000 + s.chip * 10_000 + s.pin);
        let kind = view.kinds.get(near).copied().unwrap_or(NetKind::Signal);
        let to = far(view, s.chip, s.pin, near, &s.far);
        let place =
            if to >= 3 && to - 3 < near { (s.kind, to - 3, near + 3) } else { (s.kind, near, to) };
        if kind == NetKind::Signal && !offered.insert(place) {
            continue;
        }
        let other = (s.kind, to.saturating_sub(3), near + 3);
        let there = [(s.kind, near, to), other].into_iter().find(|p| real.contains_key(p));
        let found = there.and_then(|p| real.get_mut(&p)).and_then(|all| {
            let size = |v: &(Option<f64>, bool)| is_large(v.0) == is_large(s.value);
            let on_supply = kind == NetKind::Supply;
            all.iter_mut().find(|v| !v.1 && (!on_supply || size(v)))
        });
        lessons[sort].push((s.facts, found.is_some()));
        let g = group(s.kind, kind, to);
        let Some(step) = STEPS.iter().position(|t| s.sure >= *t) else { continue };
        let sum = score.steps.entry((g, step)).or_default();
        sum[0] += 1;
        let chip = &view.chips[s.chip];
        if let Some(v) = found {
            v.1 = true;
            sum[1] += 1;
            if let (Some(a), Some(b)) = (v.0, s.value) {
                sum[2] += 1;
                sum[3] += usize::from((a / b).ln().abs() < 2.05f64.ln());
            }
        } else if step < 3 {
            let text = format!("{g}: {:?} {} {:?}", s.kind, chip.pins[s.pin].name, s.far);
            *score.wrong.entry(text).or_default() += 1;
        }
    }
    for ((kind, near, to), all) in &real {
        let n = all.iter().filter(|v| !v.1).count();
        if n > 0 {
            let on = view.chips.iter().flat_map(|c| &c.pins).find(|p| p.net == Some(*near));
            let to = ["ground", "supply", "signal", "pin"][(*to).min(3)];
            let text = format!("{kind:?} {} to {to}", on.map_or("", |p| &p.name));
            *score.missed.entry(text).or_default() += n;
        }
    }
}

fn print(score: &Score) {
    println!(
        "{:26} {:>6}  {}",
        "",
        "there",
        STEPS.map(|s| format!("{:>16}", format!("sure {s}"))).concat()
    );
    println!("{:26} {:>6}  {}", "", "", "  back right val".repeat(STEPS.len()));
    let mut totals = [[0; 4]; STEPS.len()];
    let line = |name: &str, there: usize, sums: [[usize; 4]; STEPS.len()]| {
        let mut run = [0; 4];
        let mut text = String::new();
        for s in sums {
            (0..4).for_each(|i| run[i] += s[i]);
            let of = |a: usize, b: usize| 100 * a / b.max(1);
            text += &format!(
                "  {:>3}% {:>4}% {:>2}%",
                of(run[1], there),
                of(run[1], run[0]),
                of(run[3], run[2])
            );
        }
        println!("{name:26} {there:>6}  {text}");
    };
    for (g, there) in &score.there {
        let sums: [[usize; 4]; STEPS.len()] =
            std::array::from_fn(|i| score.steps.get(&(*g, i)).copied().unwrap_or_default());
        (0..STEPS.len()).for_each(|i| (0..4).for_each(|k| totals[i][k] += sums[i][k]));
        line(g, *there, sums);
    }
    line("all", score.there.values().sum(), totals);
    for (name, list) in [("missed", &score.missed), ("wrong", &score.wrong)] {
        let mut list: Vec<_> = list.iter().collect();
        list.sort_by_key(|l| std::cmp::Reverse(l.1));
        println!("\nmost often {name}:");
        let most = std::env::var("MOST").ok().and_then(|m| m.parse().ok()).unwrap_or(25);
        list.iter().take(most).for_each(|(t, n)| println!("{n:5}  {t}"));
    }
}

fn main() {
    std::panic::set_hook(Box::new(|_| {}));
    let args: Vec<String> = std::env::args().skip(1).collect();
    let split = args.iter().position(|a| a == "--").unwrap_or(args.len());
    let mut paths: Vec<PathBuf> =
        std::fs::read_dir(&args[0]).unwrap().flatten().map(|e| e.path()).collect();
    paths.sort();
    let mut all: Vec<Project> = paths.par_iter().filter_map(|p| project(p)).collect();
    let tests: Vec<PathBuf> = args.iter().skip(split + 1).map(PathBuf::from).collect();
    let mut test_ids: HashSet<u64> = HashSet::new();
    for f in &tests {
        let mut near = Vec::new();
        files(&f.with_file_name(""), &mut near);
        for f in near {
            let Ok(text) = std::fs::read_to_string(f) else { continue };
            test_ids.extend(
                text.split("(uuid ")
                    .skip(1)
                    .filter_map(|t| t.split(')').next())
                    .map(|t| hash(t.trim_matches('"'))),
            );
        }
    }
    // Copies of one project would give each other away.
    let before = all.len();
    let mut kept: Vec<Project> = Vec::new();
    for p in all.drain(..) {
        let same = |ids: &HashSet<u64>| {
            p.ids.iter().filter(|i| ids.contains(i)).count() * 20 > p.ids.len()
        };
        if !same(&test_ids) && !kept.iter().any(|k| same(&k.ids)) {
            kept.push(p);
        }
    }
    println!("{before} projects, {} without copies", kept.len());
    // Once to see which facts matter, then again with the weights.
    let tables: Vec<Table> = (0..PARTS)
        .into_par_iter()
        .map(|part| {
            learn(
                &kept
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| i % PARTS != part)
                    .map(|p| p.1)
                    .collect::<Vec<_>>(),
            )
        })
        .collect();
    let mut weights: Weights = [[0.0; FACTS]; Sort::ALL.len()];
    for round in 0..3 {
        let mut score = Score::default();
        let mut bare = Score::default();
        let mut lessons = Lessons::default();
        for (i, p) in kept.iter().enumerate() {
            // One board of each project: others are often versions of it.
            if let Some(v) = p.views.iter().max_by_key(|v| v.supports.len()) {
                judge(&tables[i % PARTS], v, v, &weights, &mut score, &mut lessons);
                judge(&tables[i % PARTS], v, &v.bare(), &weights, &mut bare, &mut lessons);
            }
        }
        if round == 2 {
            println!("\nwires in place, supporting parts taken out:");
            print(&score);
            println!("\nchips just placed, nothing connected:");
            print(&bare);
        } else {
            let new: Vec<Facts> = lessons.par_iter().map(|l| fit(l)).collect();
            weights.copy_from_slice(&new);
        }
    }
    if !tests.is_empty() {
        // As it is shipped.
        let table = ecad_helper::text::write(&learn(&kept.iter().collect::<Vec<_>>()), &weights);
        let (table, weights) = ecad_helper::text::read(&table).unwrap();
        let mut score = Score::default();
        let mut bare = Score::default();
        for (f, v) in tests.iter().filter_map(|f| Some((f, view(f)?))) {
            if std::env::var_os("EACH").is_some() {
                let mut one = Score::default();
                judge(&table, &v, &v, &weights, &mut one, &mut Lessons::default());
                println!("\n{}", f.display());
                print(&one);
            }
            judge(&table, &v, &v, &weights, &mut score, &mut Lessons::default());
            judge(&table, &v, &v.bare(), &weights, &mut bare, &mut Lessons::default());
        }
        println!("\n{} other designs, wires in place, supporting parts taken out:", tests.len());
        print(&score);
        println!("\nother designs, chips just placed, nothing connected:");
        print(&bare);
    }
    if let Some(out) = std::env::var_os("OUT") {
        let table = learn(&kept.iter().collect::<Vec<_>>());
        std::fs::write(&out, ecad_helper::text::write(&table, &weights)).unwrap();
        // Where it comes from, for giving credit.
        let names = kept
            .iter()
            .map(|p| p.path.file_name().unwrap_or_default().to_string_lossy().into_owned());
        std::fs::write(
            Path::new(&out).with_extension("sources"),
            names.collect::<Vec<_>>().join("\n"),
        )
        .unwrap();
    }
}
