//! Compares what design rules say with what the real KiCad says.
//!
//! `ecad-compare --rules [--saved DIR] BOARD...` needs a KiCad with `crates/compare/kicad-probe.patch`.
//! Such a KiCad writes down its rules, and what they mean for a sample of items. The answers are
//! kept in `DIR`, and used again if they are there.
//!
//! `ECAD_PROBE_PAIRS` says how many pairs of items to ask about (2000), `ECAD_PROBE_PROPS` names a
//! file with the properties to ask for (all of them), and `ECAD_PROBE_EXPR` one with conditions,
//! each after the number of a constraint and a tab (`crates/compare/conditions.txt`).

use ecad_board::{Board, DimensionKind, Layer, LayerSet, NetId, ViaKind};
use ecad_rules::{
    Checker, Disallow, Expr, Item, Kind, Limit, Options, Property, PropertyValue, Range, Rule, Rules,
    Severity, Size, Source, Units, ZoneConnection,
};
use ecad_shape::{Places, Shape, item::Outlines};
use rayon::prelude::*;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::error::Error;
use std::rc::Rc;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

type Failure = Box<dyn Error + Send + Sync>;

#[derive(Default)]
struct Tally {
    same: usize,
    different: usize,
    samples: Vec<String>,
}

type Tallies = BTreeMap<String, Tally>;

const SAMPLES: usize = 4;
const CONDITIONS: &str = include_str!("../conditions.txt");

fn count(all: &mut Tallies, topic: impl Into<String>, ours: &str, theirs: &str, what: impl FnOnce() -> String) {
    let t = all.entry(topic.into()).or_default();
    if ours == theirs {
        t.same += 1;
        return;
    }
    t.different += 1;
    if t.samples.len() < SAMPLES {
        t.samples.push(format!("{}\n        ours  {ours}\n        KiCad {theirs}", what()));
    }
}

/// Every board below `path`.
pub fn find(path: &Path, out: &mut Vec<PathBuf>) {
    let Ok(dir) = std::fs::read_dir(path) else { return out.push(path.to_owned()) };
    let mut entries: Vec<_> = dir.flatten().map(|e| e.path()).collect();
    entries.sort();
    entries.iter().filter(|e| e.is_dir()).for_each(|e| find(e, out));
    out.extend(entries.into_iter().filter(|e| e.extension().is_some_and(|x| x == "kicad_pcb")));
}

pub fn run(files: &[PathBuf], saved: Option<&Path>) -> ExitCode {
    let results: Vec<_> = files.par_iter().with_max_len(1).map(|f| (f, compare(f, saved))).collect();
    let mut totals = Tallies::new();
    let mut good = 0;
    for (file, result) in &results {
        match result {
            Err(e) => println!("{}: {e}", file.display()),
            Ok(all) => {
                let wrong: usize = all.values().map(|t| t.different).sum();
                good += usize::from(wrong == 0);
                if wrong > 0 {
                    println!("{}: {wrong} answers differ", file.display());
                }
                for (topic, t) in all {
                    let total = totals.entry(topic.clone()).or_default();
                    total.same += t.same;
                    total.different += t.different;
                    if t.different > 0 {
                        println!("  {topic}: {} of {}", t.different, t.same + t.different);
                        t.samples.iter().for_each(|s| println!("    {s}"));
                    }
                }
            }
        }
    }
    println!("\n{:>9} {:>9}", "same", "different");
    for (topic, t) in &totals {
        println!("{:>9} {:>9}  {topic}", t.same, t.different);
    }
    println!("{good} of {} boards have the same answers", files.len());
    if good == files.len() { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

fn compare(file: &Path, saved: Option<&Path>) -> Result<Tallies, Failure> {
    let theirs = ask_kicad(file, saved)?;
    let board = Board::open(file)?;
    let text = String::from_utf8_lossy(&std::fs::read(file)?).into_owned();
    let rules = Rules::load(&board, &Places::new(&board));
    let places = Places::with_rules(&board, &rules);
    let mut c = Comparison::new(&board, &text, &rules, &places);
    theirs.lines().for_each(|l| c.take(l));
    c.finish();
    Ok(c.all)
}

fn ask_kicad(file: &Path, saved: Option<&Path>) -> Result<String, Failure> {
    let unique = file.to_string_lossy().bytes().fold(0u64, |h, b| h.wrapping_mul(31) + b as u64);
    let stem = file.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let answers = saved.map(|dir| dir.join(format!("{stem}-{unique:x}.txt")));
    if let Some(text) = answers.as_ref().and_then(|p| std::fs::read(p).ok()) {
        return Ok(String::from_utf8_lossy(&text).into_owned());
    }
    // KiCad may write next to the board, so it gets a copy.
    let work = std::env::temp_dir().join(format!("ecad-rules-{}-{unique:x}", std::process::id()));
    std::fs::create_dir_all(&work)?;
    for extension in ["kicad_pcb", "kicad_pro", "kicad_dru", "pro"] {
        let from = file.with_extension(extension);
        if from.exists() {
            std::fs::copy(&from, work.join(from.file_name().unwrap_or_default()))?;
        }
    }
    let out = work.join("answers.txt");
    let mut command = crate::kicad();
    command.args(["pcb", "drc", "-o"]).arg(work.join("report.rpt"));
    command.arg(work.join(file.file_name().unwrap_or_default())).env("ECAD_PROBE", &out);
    let conditions: String = CONDITIONS.lines().map(|l| format!("{}\t{l}\n", Kind::Clearance as u8)).collect();
    for (name, content) in [("ECAD_PROBE_PROPS", ""), ("ECAD_PROBE_EXPR", &conditions)] {
        if std::env::var_os(name).is_none() {
            let list = work.join(name);
            std::fs::write(&list, content)?;
            command.env(name, list);
        }
    }
    let output = command.output()?;
    let text = std::fs::read(&out);
    std::fs::remove_dir_all(&work)?;
    let text = String::from_utf8_lossy(&text.unwrap_or_default()).into_owned();
    if !text.ends_with("end\n") {
        let said = String::from_utf8_lossy(&output.stderr).into_owned();
        return Err(format!("KiCad gave no answers: {}", said.lines().last().unwrap_or("")).into());
    }
    if let Some(p) = answers {
        std::fs::create_dir_all(p.parent().unwrap_or(Path::new(".")))?;
        std::fs::write(p, &text)?;
    }
    Ok(text)
}

struct Comparison<'a> {
    board: &'a Board,
    /// What the file says.
    text: &'a str,
    rules: &'a Rules,
    check: Checker<'a>,
    by_id: HashMap<String, Item<'a>>,
    /// KiCad's numbering.
    items: Vec<Option<Item<'a>>>,
    rule: usize,
    /// Which of our rules it is.
    ours: Option<usize>,
    /// Those seen so far.
    classes: HashSet<usize>,
    constraint: usize,
    conditions: Vec<(Expr, Kind, String, String)>,
    all: Tallies,
    outlines: Outlines<'a>,
    shapes: HashMap<(usize, Layer), Rc<Shape>>,
}

impl<'a> Comparison<'a> {
    fn new(board: &'a Board, text: &'a str, rules: &'a Rules, places: &'a Places<'a>) -> Comparison<'a> {
        let mut by_id = HashMap::new();
        for item in Item::all(board) {
            if let Some(id) = item.id(board) {
                // KiCad's list keeps the first one with an id as well.
                by_id.entry(id.to_ascii_lowercase()).or_insert(item);
            }
        }
        Comparison {
            board,
            text,
            rules,
            check: rules.on(board, places),
            by_id,
            items: Vec::new(),
            rule: 0,
            ours: None,
            classes: HashSet::new(),
            constraint: 0,
            conditions: Vec::new(),
            all: Tallies::new(),
            outlines: Outlines::new(board, rules),
            shapes: HashMap::new(),
        }
    }

    fn take(&mut self, line: &str) {
        let f: Vec<&str> = line.split('\t').collect();
        match f[0] {
            "engine" => {
                let ours = self.rules.error.as_ref().map(ToString::to_string).unwrap_or_default();
                let is_good = |b: bool| if b { "good" } else { "broken" };
                let theirs = is_good(f[2].is_empty());
                count(&mut self.all, "rule file", is_good(ours.is_empty()), theirs, || format!("{ours} | {}", f[2]));
            }
            "setup" => {
                let ours = setup(self.rules);
                count(&mut self.all, "board setup", &ours, f[1], String::new);
            }
            "severity" => {
                let ours = severity(self.rules.settings.severity(f[1]));
                count(&mut self.all, "severities", ours, f[2], || f[1].to_owned());
            }
            "class" => {
                let classes = &self.rules.settings.net_classes;
                let class = if f[1] == "Default" { Some(&classes.default) } else { classes.classes.get(f[1]) };
                let ours = class.map_or("missing".to_owned(), |c| net_class(c));
                count(&mut self.all, "net classes", &ours, &f[2..].join("\t"), || f[1].to_owned());
            }
            "net" => {
                let name = unescape(f[1]);
                let Some(id) = self.board.nets.iter().position(|n| *n == name) else {
                    return;
                };
                let ours = net_class(self.rules.net_class(NetId(id as u32)));
                // Priorities of combined classes are of no use.
                let cut = |s: &str| s.split('\t').enumerate().filter(|(i, _)| *i != 1).map(|(_, s)| s.to_owned()).collect::<Vec<_>>().join("\t");
                count(&mut self.all, "classes of nets", &cut(&ours), &cut(&f[2..].join("\t")), || name.clone());
            }
            "rule" => {
                self.rule += 1;
                self.constraint = 0;
                let sorted: LayerSet = f[5]
                    .split(',')
                    .filter_map(|n| n.parse().ok())
                    .filter_map(Layer::from_index)
                    .collect();
                // We ask the keepout area itself instead of writing a condition.
                let condition = if f[6].starts_with("A.intersectsKeepout('") && f[2] == "1" { "" } else { f[6] };
                let theirs = [f[1], f[2], f[3], &layer_ids(sorted), condition].join("\t");
                let show = |r: &Rule| {
                    let all = r.layers.unwrap_or_else(|| (0..Layer::COUNT).filter_map(Layer::from_index).collect());
                    let implicit = u8::from(!r.is_custom());
                    let ids = layer_ids(all);
                    [&*escape(&r.name), &implicit.to_string(), severity(r.severity), &ids, &*escape(&r.condition_text)].join("\t")
                };
                // KiCad leaves open in which order equally strict net classes come.
                let all = self.rules.all();
                let is_class = |r: &Rule| matches!(r.source, Source::NetClass(_));
                let same = |&i: &usize| all.get(i).is_some_and(|r| show(r) == theirs);
                self.ours = Some(self.rule - 1).filter(same).or_else(|| {
                    (0..all.len()).find(|i| is_class(&all[*i]) && !self.classes.contains(i) && same(i))
                });
                self.classes.extend(self.ours);
                let ours = self.ours.or(Some(self.rule - 1)).and_then(|i| all.get(i)).map_or("missing".to_owned(), show);
                let topic = if f[2] == "1" { "implicit rules" } else { "custom rules" };
                count(&mut self.all, topic, &ours, &theirs, || format!("rule {}", self.rule));
            }
            "  con" => {
                let rule = self.rules.all().get(self.ours.unwrap_or(self.rule - 1));
                // KiCad's keepout areas forget all vias but those through the whole board. Ours do not.
                let is_keepout = rule.is_some_and(|r| matches!(r.source, Source::Keepout(_)));
                let other_vias = Disallow::VIAS.0 & !Disallow::THROUGH_VIAS.0;
                let forgotten = if is_keepout { other_vias } else { 0 };
                let ours = rule.and_then(|r| r.constraints.get(self.constraint)).map_or("missing".to_owned(), |c| {
                    let (layer, net) = c.return_path.clone().unwrap_or_default();
                    [
                        (c.kind as u8).to_string(),
                        range(c.range),
                        (c.disallow.0 & !forgotten).to_string(),
                        connection(c.zone_connection).to_string(),
                        options(c.options),
                        escape(&layer),
                        escape(&net),
                    ]
                    .join("\t")
                });
                self.constraint += 1;
                count(&mut self.all, "constraints", &ours, &f[1..8].join("\t"), || format!("rule {}: {}", self.rule, rule.map_or("", |r| &r.name)));
            }
            "item" => {
                let item = self.by_id.get(&f[2].to_ascii_lowercase()).copied();
                self.items.push(item);
                // KiCad makes up ids for things without one.
                if item.is_none() && !self.text.contains(f[2]) {
                    return;
                }
                let ours = if item.is_some() { "known" } else { "unknown" };
                count(&mut self.all, "items", ours, "known", || f[2..].join(" "));
            }
            "one" | "two" | "zc" => self.answer(&f),
            "prop" if f[2] != "noref" => {
                let Some(item) = self.items[f[2].parse::<usize>().unwrap_or(0)] else { return };
                // Nobody asks how large the missing text of a centre mark is, or what a dimension says.
                let is_mark = matches!(item, Item::Dimension(_, d) if d.kind == DimensionKind::Center);
                let is_measure = matches!(item, Item::Dimension(..)) && f[1] == "Value";
                // KiCad gives the position of a footprint's area as seen from the footprint.
                let is_inner = matches!(item, Item::Zone(Some(_), _)) && f[1].starts_with("Position");
                // These are read in another way.
                let is_special = ["Type", "NetName", "NetClass"].contains(&f[1]);
                let property = Property::from_name(f[1]);
                let is_unsupported = matches!(property, Some(Property::Unsupported(_)));
                if is_mark || is_measure || is_inner || is_special || is_unsupported || matches!(item, Item::Other(..)) {
                    return;
                }
                let ours = property.map(|p| match self.check.property(p, item) {
                    PropertyValue::Undefined => "undef".to_owned(),
                    PropertyValue::Null => "null".to_owned(),
                    PropertyValue::Number(n) => format!("n:{n}"),
                    PropertyValue::Text(t) => format!("s:{}", escape(&t)),
                });
                let ours = ours.unwrap_or("unknown".to_owned());
                let number = |s: &str| s.strip_prefix("n:").and_then(|n| n.parse::<f64>().ok());
                // Texts in footprints can be off by 1 nm, and the ends of an arc as well.
                let slack = match &*f[1].replace('_', " ") {
                    "Position X" | "Position Y" | "Radius" => 2.0,
                    "Angle" => 5e-3,
                    _ => 1e-9,
                };
                let is_near = number(&ours).zip(number(f[3])).is_some_and(|(a, b)| (a - b).abs() <= slack);
                // The board's own id is made up if the file has none.
                let is_made_up = f[1] == "Parent" && ours == "s:board" && !self.text.contains(&f[3][2..]);
                let theirs = if is_near || is_made_up { ours.clone() } else { f[3].to_owned() };
                count(&mut self.all, format!("property {}", f[1]), &ours, &theirs, || describe(self.board, item));
            }
            "expr" => {
                let kind = f[1].parse::<u8>().ok().and_then(|n| Kind::ALL.iter().copied().find(|k| *k as u8 == n));
                let ours = Expr::parse(&unescape(f[2]), Units::Wanted);
                let is_good = |b: bool| if b { "1" } else { "0" };
                // KiCad also reads the rest after an error, but does not use such a rule.
                let theirs = is_good(f[3] == "1" && f[4].is_empty());
                count(&mut self.all, "conditions read", is_good(ours.is_ok()), theirs, || {
                    format!("{}: {:?} | {}", f[2], ours.as_ref().err(), f[4])
                });
                if let (Ok(e), Some(kind), "1") = (ours, kind, f[3]) {
                    self.conditions.push((e, kind, f[2].to_owned(), f[5].to_owned()));
                }
            }
            "shape" => {
                let (Some(item), Some(layer)) = (self.item(f[1]), layer_of(f[2])) else { return };
                let shape = self.shape(f[1], layer);
                let empty = if f[4] == "0 0 0 0" { f[4] } else { "-" };
                let ours = if shape.is_empty() { empty.to_owned() } else { corners(shape.bounds()) };
                let topic = format!("shape of {}", kind_of(item));
                count(&mut self.all, topic, &ours, f[4], || format!("{} on {}", describe(self.board, item), layer.name()));
            }
            "hit" => {
                let (Some(a), Some(b)) = (self.item(f[1]), self.item(f[2])) else { return };
                let Some(layer) = layer_of(f[3]) else { return };
                let clearance = f[4].parse().unwrap_or(0);
                let hit = self.shape(f[1], layer).hit(&self.shape(f[2], layer), clearance);
                let ours = hit.map_or("0\t0\t0 0".to_owned(), |h| format!("1\t{}\t{} {}", h.distance, h.at.x, h.at.y));
                let topic = format!("{} to {}", kind_of(a), kind_of(b));
                let same_place = |s: &str| s.rsplit_once('\t').map(|(d, _)| d.to_owned()).unwrap_or_default();
                let what = || format!("{} / {} on {} below {clearance}", describe(self.board, a), describe(self.board, b), layer.name());
                let theirs = f[5..].join("\t");
                count(&mut self.all, format!("distance, {topic}"), &same_place(&ours), &same_place(&theirs), what);
                count(&mut self.all, "nearest point", &ours, &theirs, what);
            }
            "hole" => {
                let Some(item) = self.item(f[1]) else { return };
                let ours = ecad_shape::item::hole(item).map_or("none".to_owned(), |(s, width)| {
                    format!("{} {} {} {} {width}", s.a.x, s.a.y, s.b.x, s.b.y)
                });
                count(&mut self.all, "holes", &ours, f[2], || describe(self.board, item));
            }
            "court" => {
                let Some(item @ Item::Footprint(fp)) = self.item(f[1]) else { return };
                let Some(layer) = layer_of(f[2]) else { return };
                let area = ecad_shape::closed::courtyard(fp, layer).area;
                // KiCad adds the width of most lines to the box around a courtyard, not to its area.
                let mut widths: BTreeMap<i32, usize> = BTreeMap::new();
                fp.shapes.iter().filter(|s| s.layers.contains(layer)).for_each(|s| {
                    *widths.entry(s.width).or_default() += 1;
                });
                let width = widths.iter().rev().max_by_key(|w| w.1).map_or(0, |w| *w.0);
                let width = if width == 0 { 50_000 } else { width };
                let bounds = area.polygons.first().map_or("-".to_owned(), |first| {
                    let first = ecad_geom::Rect::of(first.outline.iter().copied()).grown(width);
                    corners(first.union(area.bounds()))
                });
                let ours = format!("{}\t{}\t{bounds}", area.polygons.len(), area.rings().map(Vec::len).sum::<usize>());
                count(&mut self.all, "courtyards", &ours, &f[3..].join("\t"), || describe(self.board, item));
            }
            _ => {}
        }
    }

    fn item(&self, number: &str) -> Option<Item<'a>> {
        self.items[number.parse::<usize>().unwrap_or(0)]
    }

    /// The shape of an item that exists.
    fn shape(&mut self, number: &str, layer: Layer) -> Rc<Shape> {
        let i = number.parse().unwrap_or(0);
        let outlines = &self.outlines;
        let new = || Rc::new(self.items[i].map_or(Shape::Group(Vec::new()), |item| outlines.shape(item, layer)));
        self.shapes.entry((i, layer)).or_insert_with(new).clone()
    }

    /// `one kind a layer ...` or `two kind a b layer ...`.
    fn answer(&mut self, f: &[&str]) {
        let number = |i: usize| f[i].parse::<usize>().unwrap_or(0);
        let is_pair = f[0] != "one";
        let Some(kind) = Kind::ALL.iter().copied().find(|k| *k as usize == number(1)) else { return };
        let Some(a) = self.items[number(2)] else { return };
        let b = if is_pair { self.items[number(3)] } else { None };
        if is_pair && b.is_none() {
            return;
        }
        let at = if is_pair { 4 } else { 3 };
        // KiCad's -1 is no layer.
        let layer = f[at].parse().ok().and_then(Layer::from_index);
        let limit = match (f[0], a, b) {
            ("zc", Item::Pad(p, pad), Some(zone)) => {
                Some(self.check.zone_connection(p, pad, zone, layer.unwrap_or(Layer::F_CU)))
            }
            _ => self.check.eval(kind, a, b, layer),
        };
        let is_keepout = limit.as_ref().and_then(|l| l.rule).is_some_and(|r| matches!(r.source, Source::Keepout(_)));
        if is_keepout && matches!(a, Item::Via(v) if v.kind != ViaKind::Through) {
            return;
        }
        let theirs = &f[at + 1..];
        // Areas that forbid vias forbid all of them. KiCad forgets some kinds.
        let limit = limit.map(|l| {
            let some_vias = Disallow::BLIND_VIAS.0 | Disallow::BURIED_VIAS.0 | Disallow::MICRO_VIAS.0;
            let left_out = if is_keepout { some_vias } else { 0 };
            Limit { disallow: Disallow(l.disallow.0 & !left_out), ..l }
        });
        let (ours, mut theirs) = match limit {
            None => ("nothing".to_owned(), if theirs[0] == "0" { "nothing".to_owned() } else { theirs.join("\t") }),
            Some(l) => (show(&l), theirs.join("\t")),
        };
        // Which of two equally strict net classes it is does not matter.
        let class = "\tnetclass '";
        if let (Some(i), Some(j)) = (ours.find(class), theirs.find(class))
            && ours[..i] == theirs[..j]
        {
            theirs.clone_from(&ours);
        }
        // The gap between tracks of a pair can come from the clearance.
        let is_gap = kind == Kind::PairGap;
        let by_shapes = |k| self.rules.needs_shapes(k);
        // Graphics of a net tie have the nets of what they touch.
        let is_tie = |i: Item| match i {
            Item::Shape(Some(f), _) => self.board.doc.find(f.node, "net_tie_pad_groups").is_some(),
            _ => false,
        };
        let is_touching = (is_gap || kind == Kind::Clearance) && (is_tie(a) || b.is_some_and(is_tie));
        let is_outer = by_shapes(kind) || is_gap && by_shapes(Kind::Clearance) || is_touching;
        let shapes = if is_outer { " (with outlines)" } else { "" };
        let topic = format!("{} {}{shapes}", f[0], kind.name());
        let board = self.board;
        count(&mut self.all, topic, &ours, &theirs, || {
            let b = b.map(|b| describe(board, b)).unwrap_or_default();
            format!("{} / {b} on {}", describe(board, a), layer.map_or("-".to_owned(), |l| l.name()))
        });
    }

    fn finish(&mut self) {
        let check = self.check.clone();
        let pairs = pairs(self.items.len(), self.conditions.first().map_or(0, |c| c.3.len()));
        for (e, kind, text, bits) in &self.conditions {
            let topic = if e.needs_shapes() { "conditions with outlines" } else { "conditions" };
            for (&(a, b), theirs) in pairs.iter().zip(bits.chars()) {
                let (Some(a), Some(b)) = (self.items[a], self.items[b]) else { continue };
                let ours = check.test(e, *kind, a, Some(b), Some(Layer::F_CU));
                count(&mut self.all, topic, if ours { "1" } else { "0" }, &theirs.to_string(), || {
                    format!("{text}: {} / {}", describe(self.board, a), describe(self.board, b))
                });
            }
        }
    }
}

fn describe(board: &Board, item: Item<'_>) -> String {
    let kind = format!("{item:?}");
    let kind = kind.split('(').next().unwrap_or_default();
    let id = item.node().and_then(|_| item.id(board).map(|i| i.into_owned()));
    format!("{kind} {}", id.unwrap_or_default())
}

/// The same sample as in the patch: all pairs, or as many as asked for from a fixed sequence.
fn pairs(items: usize, wanted: usize) -> Vec<(usize, usize)> {
    let all = || (0..items).flat_map(|a| (0..items).map(move |b| (a, b))).filter(|(a, b)| a != b);
    if items < 2 || items * (items - 1) == wanted {
        return all().collect();
    }
    let mix = |x: u64| {
        let x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((x ^ (x >> 31)) % items as u64) as usize
    };
    let picked = (0..).map(|i| (mix(2 * i), mix(2 * i + 1))).filter(|(a, b)| a != b);
    picked.take(wanted).collect()
}

fn escape(text: &str) -> String {
    text.replace('\\', "\\\\").replace('\n', "\\n").replace('\t', "\\t")
}

fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        out.push(match c {
            '\\' => match chars.next() {
                Some('n') => '\n',
                Some('t') => '\t',
                other => other.unwrap_or('\\'),
            },
            c => c,
        });
    }
    out
}

fn severity(s: Severity) -> &'static str {
    match s {
        Severity::Undefined => "1",
        Severity::Exclusion => "4",
        Severity::Warning => "16",
        Severity::Error => "32",
        Severity::Ignore => "64",
    }
}

fn connection(c: Option<ZoneConnection>) -> &'static str {
    match c {
        None => "-1",
        Some(ZoneConnection::None) => "0",
        Some(ZoneConnection::Thermal) => "1",
        Some(ZoneConnection::Solid) => "2",
        Some(ZoneConnection::ThermalForHoles) => "3",
    }
}

fn options(o: Options) -> String {
    let all = [(o.within_pairs, 'w'), (o.is_length, 's'), (o.is_time, 't')];
    all.map(|(on, c)| if on { c } else { '-' }).iter().collect()
}

fn or_dash(v: Option<i32>) -> String {
    v.map_or("-".to_owned(), |v| v.to_string())
}

fn range(r: Range) -> String {
    [r.min, r.opt, r.max].map(or_dash).join(":")
}

fn show(l: &Limit<'_>) -> String {
    [
        (l.kind as u8).to_string(),
        range(l.range),
        l.disallow.0.to_string(),
        connection(l.zone_connection).to_owned(),
        options(l.options),
        severity(l.severity()).to_owned(),
        escape(&l.title()),
    ]
    .join("\t")
}

fn net_class(c: &ecad_rules::NetClass) -> String {
    const SIZES: [Size; 9] = [
        Size::Clearance,
        Size::TrackWidth,
        Size::ViaDiameter,
        Size::ViaDrill,
        Size::MicroviaDiameter,
        Size::MicroviaDrill,
        Size::PairWidth,
        Size::PairGap,
        Size::PairViaGap,
    ];
    let sizes = SIZES.map(|s| or_dash(c.get(s))).join(" ");
    [&escape(&c.name), &c.priority.to_string(), &sizes, c.tuning_profile().unwrap_or_default()].join("\t")
}

/// KiCad's `*.Cu` also has copper layers above 62, which no board has.
fn layer_ids(layers: LayerSet) -> String {
    let mut ids: Vec<usize> = layers.iter().filter(|l| l.is_copper() || l.index() % 2 == 1).map(Layer::index).collect();
    ids.sort_unstable();
    ids.iter().map(|i| format!("{i},")).collect()
}

fn setup(rules: &Rules) -> String {
    let s = &rules.settings.setup;
    let flag = |b: bool| i32::from(b).to_string();
    [
        s.clearance.to_string(),
        s.connection_width.to_string(),
        s.track_width.to_string(),
        s.annular_width.to_string(),
        s.via_diameter.to_string(),
        s.hole_size.to_string(),
        s.microvia_diameter.to_string(),
        s.microvia_drill.to_string(),
        s.edge_clearance.to_string(),
        s.hole_clearance.to_string(),
        s.hole_to_hole.to_string(),
        s.silk_clearance.to_string(),
        s.thermal_spokes.to_string(),
        s.text_height.to_string(),
        s.silk_line_width.to_string(),
        s.groove_width.to_string(),
        s.max_error.to_string(),
        s.mask_to_copper.to_string(),
        flag(s.zone_external_fillets),
        flag(s.via_height_in_length),
        s.mask_expansion.to_string(),
        s.mask_web.to_string(),
        s.paste_margin.to_string(),
        s.paste_ratio.to_string(),
        flag(s.mask_bridges_in_footprints),
    ]
    .join(" ")
}

/// KiCad also asks about numbers that no layer has.
fn layer_of(number: &str) -> Option<Layer> {
    let i = number.parse().ok()?;
    Layer::from_index(i).filter(|l| l.is_copper() || i % 2 == 1)
}

fn corners(r: ecad_geom::Rect) -> String {
    format!("{} {} {} {}", r.min.x, r.min.y, r.max.x, r.max.y)
}

fn kind_of(item: Item<'_>) -> &'static str {
    match item {
        Item::Pad(..) => "pad",
        Item::Track(_) => "track",
        Item::Via(_) => "via",
        Item::Zone(..) => "zone",
        Item::Shape(..) => "drawing",
        Item::Text(..) => "text",
        Item::TextBox(..) => "text box",
        Item::Table(..) => "table",
        Item::Dimension(..) => "dimension",
        Item::Barcode(..) => "barcode",
        Item::Target(_) => "target",
        Item::Footprint(_) => "footprint",
        Item::Other(..) => "image or group",
        Item::Board => "board",
    }
}
