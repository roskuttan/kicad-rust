//! Compares what the design rule check finds with what the real KiCad finds.
//!
//! `ecad-compare --drc [--saved DIR] BOARD...` needs a KiCad with `crates/compare/kicad-probe.patch`,
//! as `--rules` does.

use crate::probe::{Failure, Tallies, ask, count};
use ecad_board::{Board, Layer, LayerSet, NetId};
use ecad_drc::{Decisions, Finding, Kind};
use ecad_geom::Pt;
use ecad_poly::Segment;
use ecad_rules::{Item, NoShapes, Rules};
use ecad_schematic::{Audience, Component, Design, Nets};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;

/// Boards with more findings than this take too long to look at which of them would be accepted.
const MOST_ACCEPTED: usize = 5_000;

pub fn compare(file: &Path, saved: Option<&Path>) -> Result<Tallies, Failure> {
    let theirs = ask(file, saved, "ECAD_DRC", &[])?;
    let board = Board::open(file)?;
    let known = known_ids(&board);
    let mut all = Tallies::new();
    compare_names(&board, &known, &theirs, &mut all);
    let zones = Item::all(&board).filter(|i| matches!(i, Item::Zone(..)));
    let zones: HashSet<String> = zones.filter_map(|i| Some(i.id(&board)?.to_ascii_lowercase())).collect();
    // Where we and KiCad found each thing.
    let mut found: BTreeMap<(&str, String), [Vec<Spot>; 2]> = BTreeMap::new();
    let mut add = |side: usize, kind: &'static str, at: [i32; 2], ids: &[&str], text: [&str; 3]| {
        let [layer, rule, message] = text;
        let is = |kinds: &[Kind]| kinds.iter().any(|k| k.key() == kind);
        let count = ids.iter().filter(|i| zones.contains(**i)).count();
        let is_edge = is(&[Kind::CopperEdgeClearance, Kind::SilkEdgeClearance, Kind::CopperOutsideBoard]);
        let is_silk = is(&[Kind::SilkOverlap, Kind::SilkOverCopper]);
        // KiCad takes one of several places that are equally near.
        let is_bridge = is(&[Kind::SolderMaskBridge]);
        let is_free = count == 2 || is_edge || is_silk || is_bridge;
        let (message, actual) = if is_free { without_actual(message) } else { (message.to_owned(), 0.0) };
        // KiCad names the rule of the pair's first track.
        let is_gap = is(&[Kind::DiffPairGapOutOfRange]);
        let (rule, message) =
            if is_gap { ("", without_rule(&message).to_owned()) } else { (rule, message) };
        // KiCad also says of libraries that are not there that they are not enabled.
        let is_off = is(&[Kind::LibFootprintIssues]);
        let message = message.split_once(" was not found at ").filter(|_| is_off).map_or(message.clone(), |m| {
            format!("{} is not enabled in the current configuration", m.0)
        });
        // KiCad orders teardrops and parts of net chains by where they lie in its memory.
        let mut ids = ids.to_vec();
        let is_chain = is(&[Kind::NetChainStubLength, Kind::NetChainReturnPath]);
        if count == 2 || is_chain {
            ids.sort_unstable();
            ids.dedup();
        }
        // KiCad tells only the last item of these, we all of them.
        if is(&[Kind::SkewOutOfRange, Kind::TooManyVias]) {
            ids.drain(..ids.len().saturating_sub(1));
        }
        // Of an outline's lines KiCad tells the first that is too close, we the closest.
        let edge = if is_edge && ids.len() > 1 { ids.remove(0).to_owned() } else { String::new() };
        // Markers of courtyards are in the middle of what they share, those of KiCad anywhere there.
        let is_shared = is(&[Kind::CourtyardsOverlap, Kind::InvalidOutline]);
        // KiCad knows the layer only for pads, vias and zones, and takes the front for most of them.
        let layer = if is_edge || is_chain { "any" } else { layer };
        let is_meeting = [" clearance ", "(nets ", "Items not allowed"].iter().any(|w| message.contains(w));
        // KiCad's pages are some micrometres larger than their names say.
        let in_frame = message.ends_with(IN_FRAME);
        // The middle of a footprint is rounded in another way.
        let is_library = is(&[Kind::LibFootprintIssues, Kind::LibFootprintMismatch]);
        let has_spot = is_shared || is_free || is_meeting || in_frame || is_library;
        let place = if has_spot { String::new() } else { format!("{} {} ", at[0], at[1]) };
        let what = format!("{layer} {place}{} {rule} {message}", names(&known, ids.iter().copied()));
        let is_loose = count > 0 || is_shared || is_silk || is_bridge || in_frame;
        found.entry((kind, what)).or_default()[side].push(Spot { at, actual, edge, is_loose });
    };
    let components = Design::load(&file.with_extension("kicad_sch")).ok();
    let components = components.map(|d| d.components(&Nets::new(&d), Audience::Board));
    let ours = ecad_drc::check_against(board.clone(), components.as_deref(), true);
    compare_accepted(&board, components.as_deref(), &theirs, &mut all);
    compare_details(&ours.findings, &theirs, &mut all);
    compare_creepage(board, &ours.findings, &theirs, &mut all);
    for f in ours.findings.iter().filter(|f| f.kind != Kind::Creepage) {
        let ids: Vec<&str> = f.items.iter().map(|i| i.uuid.as_str()).collect();
        let layer = f.layer.as_deref().and_then(Layer::from_name).map_or(-1, |l| l.index() as i32);
        let Finding { at, rule, message, .. } = f;
        let text = [&*layer.to_string(), rule.as_deref().unwrap_or(""), &message.replace('\n', " ")];
        add(0, f.kind.key(), [at.x, at.y], &ids, text);
    }
    let mut pairs: HashSet<[&str; 2]> = HashSet::new();
    for line in theirs.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        let [kind, layer, x, y, items, rule, message] = f[..] else { continue };
        // KiCad reports some gaps twice, and forgets its tolerance if the rules of layers differ.
        let is_gap = kind == Kind::DiffPairGapOutOfRange.key();
        if is_gap && (is_tiny(message) || !pairs.insert([items, without_rule(message)])) {
            continue;
        }
        let at = [x, y].map(|v| v.parse().unwrap_or_default());
        if let Some(kind) = ecad_drc::kinds().filter(|k| *k != Kind::Creepage).map(Kind::key).find(|k| *k == kind) {
            let mut ids: Vec<&str> = items.split(',').filter(|i| !i.is_empty()).collect();
            // KiCad fills up some of its lists to four with empty ids.
            if let [_, _, "00000000-0000-0000-0000-000000000000", _] = ids[..] {
                ids.truncate(2);
            }
            // The item of findings about the frame is the whole frame, with a new id each time.
            if layer == FRAME {
                let message = format!("{}{IN_FRAME}", message.trim_end_matches(IN_FRAME));
                add(1, kind, at, &[], ["-1", rule, &message]);
                continue;
            }
            add(1, kind, at, &ids, [layer, rule, message]);
        }
    }
    for ((kind, what), [ours, theirs]) in found {
        for i in 0..ours.len().max(theirs.len()) {
            let has = |spots: &[Spot]| if i < spots.len() { "found" } else { "nothing" };
            count(&mut all, kind, has(&ours), has(&theirs), || what.clone());
        }
        if let ([own], [other]) = (&ours[..], &theirs[..]) {
            compare_spots(&what, own, other, &mut all);
        }
    }
    Ok(all)
}

/// Whether we know findings again that someone accepted in KiCad.
fn compare_accepted(board: &Board, components: Option<&[Component]>, theirs: &str, all: &mut Tallies) {
    let mut marks: BTreeSet<String> = BTreeSet::new();
    let mut of_mask: Vec<Value> = Vec::new();
    for line in theirs.lines() {
        let [kind, layer, x, y, items, ..] = line.split('\t').collect::<Vec<_>>()[..] else { continue };
        let Some(kind) = Kind::parse(kind) else { continue };
        let number = layer.parse().ok().and_then(Layer::from_index);
        let layer = number.unwrap_or(Layer::F_CU).name();
        let mut ids = items.split(',').filter(|i| !i.is_empty());
        let (a, b) = (ids.next().unwrap_or(""), ids.next().unwrap_or(""));
        // KiCad 11 names all items, so there the third one counts too.
        if let Some(c) = ids.next().filter(|_| kind == Kind::SolderMaskBridge) {
            let items = [a, b, c].map(|value| json!({ "value": value }));
            let marker = json!({
                "error_type": "DRCET_SOLDERMASK_BRIDGE",
                "position": { "x_nm": x, "y_nm": y },
                "items": items,
            });
            of_mask.push(json!({ "marker": marker }));
            continue;
        }
        // As KiCad 10 writes them.
        marks.insert(match kind {
            Kind::CopperSliver | Kind::GenericWarning | Kind::GenericError => {
                format!("{}|{x}|{y}|{a}|{layer}", kind.key())
            }
            Kind::StarvedThermal => format!("{}|{x}|{y}|{a}|{b}|{layer}", kind.key()),
            _ => format!("{}|{x}|{y}|{a}|{b}", kind.key()),
        });
    }
    if marks.len() > MOST_ACCEPTED {
        return;
    }
    let marks: Vec<Value> = marks.into_iter().map(Value::from).chain(of_mask).collect();
    let json = json!({ "board": { "design_settings": { "drc_exclusions": marks } } });
    let decisions = Decisions::read(board, &json);
    for f in ecad_drc::check_with(board.clone(), components, &decisions, true).findings {
        // KiCad itself does not know things without ids again after closing the file.
        if f.items.iter().any(|i| i.uuid.is_empty()) || f.items.is_empty() && f.at == Pt::default() {
            continue;
        }
        let is_known = if f.excluded.is_some() { "known" } else { "new" };
        let what = || format!("{} at {} {} {:?}", f.message, f.at.x, f.at.y, f.items);
        count(all, format!("accepted {}", f.kind.key()), is_known, "known", what);
    }
}

/// Compares what the two say about each footprint that differs from its library.
fn compare_details(ours: &[Finding<Kind>], theirs: &str, all: &mut Tallies) {
    // We tell the numbers, and KiCad other names for layers and nets.
    let short = |words: &str| {
        let words = words.split([':', '(']).next().unwrap_or("").split(" on ").next().unwrap_or("").trim_end();
        match (words.find(" ["), words.find("] ")) {
            (Some(start), Some(end)) if start < end => format!("{}{}", &words[..start], &words[end + 1..]),
            _ => words.to_owned(),
        }
    };
    let mut told: BTreeMap<&str, [BTreeSet<String>; 2]> = BTreeMap::new();
    for f in ours.iter().filter(|f| f.kind == Kind::LibFootprintMismatch) {
        let words = f.details.iter().map(|d| short(d.trim_end_matches('.')));
        told.entry(f.items.first().map_or("", |i| &i.uuid)).or_default()[0].extend(words);
    }
    for line in theirs.lines() {
        let [_, id, words] = line.split('\t').collect::<Vec<_>>()[..] else { continue };
        // Those belong to the design. KiCad tells them only here.
        if line.starts_with("differs\t") && !words.contains("override.") {
            told.entry(id).or_default()[1].insert(short(words.trim_end_matches('.')));
        }
    }
    for (id, both) in told {
        let [ours, theirs] = both.map(|words| without_consequences(&words).join(", "));
        count(all, "what differs from the library", &ours, &theirs, || format!("footprint {id}"));
    }
}

/// The differences without those that only follow from another one. KiCad tells for a pad of
/// another shape or type also what this shape or type does not have, and it takes the pads by
/// their order in the file if the numbers are others.
fn without_consequences(words: &BTreeSet<String>) -> Vec<String> {
    const RENUMBERED: [&str; 3] = ["has different numbers", "is not in the library", "of the library is missing"];
    const OF_SHAPE: [&str; 6] = [
        "orientation differs",
        "trapezoid delta differs",
        "rounded corners differ",
        "chamfered corners differ",
        "chamfered corner sizes differ",
        "shape primitives differ",
    ];
    let is_renumbered = words.iter().any(|w| RENUMBERED.iter().any(|r| w.ends_with(r)));
    let follows = |w: &str, all: &[&str], from: &str| {
        let pad = all.iter().find_map(|end| w.strip_suffix(end));
        pad.is_some_and(|pad| words.contains(&format!("{pad}{from}")))
    };
    let mut left: Vec<String> = Vec::new();
    for w in words {
        let is_of_pad = w.starts_with("Pad ") && w != "Pad count differs";
        if is_renumbered && is_of_pad
            || follows(w, &OF_SHAPE, "pad shape type differs")
            || follows(w, &["drill shape differs"], "pad type differs")
        {
            continue;
        }
        left.push(w.clone());
    }
    left.extend(is_renumbered.then(|| "Pads have other numbers".to_owned()));
    left
}

/// KiCad's number for the frame around a page.
const FRAME: &str = "285";
const IN_FRAME: &str = " (in drawing sheet)";

/// Where a finding is.
struct Spot {
    at: [i32; 2],
    /// How far the two things are apart there, for zones, silkscreen and the board's edge.
    actual: f64,
    /// The line of the outline that is too close.
    edge: String,
    /// The two may differ.
    is_loose: bool,
}

/// A message about two zones without the distance they have, and that distance. The other numbers
/// lose the digits that they only have if the two look alike.
fn without_actual(message: &str) -> (String, f64) {
    let Some((start, rest)) = message.split_once("actual ") else { return (message.to_owned(), 0.0) };
    let (number, end) = rest.split_once(' ').unwrap_or((rest, ""));
    let short = |word: &str| word.parse::<f64>().map_or_else(|_| word.to_owned(), |n| n.to_string());
    let start = start.split(' ').map(short).collect::<Vec<_>>().join(" ");
    (format!("{start}actual {end}"), number.parse().unwrap_or(f64::NAN))
}

/// A message about the gap of a pair from `minimum gap` or `maximum gap` on.
fn without_rule(message: &str) -> &str {
    message.find("imum gap ").map_or(message, |i| &message[i - 3..])
}

/// Whether a gap breaks its limit by less than KiCad tolerates.
fn is_tiny(message: &str) -> bool {
    let mut numbers = without_rule(message).split(' ').filter_map(|w| w.parse::<f64>().ok());
    matches!((numbers.next(), numbers.next()), (Some(a), Some(b)) if (a - b).abs() < 0.0005)
}

/// Of two zones KiCad tells the first place where they are too close, we the closest one. Zones
/// often keep the same distance all around something, so markers near them can be anywhere there.
fn compare_spots(what: &str, ours: &Spot, theirs: &Spot, all: &mut Tallies) {
    if ours.actual > theirs.actual {
        count(all, "gaps", &ours.actual.to_string(), &theirs.actual.to_string(), || what.to_owned());
    }
    if ours.is_loose || ours.actual < theirs.actual || ours.edge != theirs.edge {
        return;
    }
    let is_near = (0..2).all(|i| ours.at[i].abs_diff(theirs.at[i]) <= 2);
    let at = if is_near { theirs.at } else { ours.at };
    count(all, "markers", &format!("{at:?}"), &format!("{:?}", theirs.at), || what.to_owned());
}

/// The shortest way between each two nets. KiCad takes any of several items and places that are
/// equally near, and does not let ways go over a straight track, whatever its net.
fn compare_creepage(mut board: Board, ours: &[Finding<Kind>], theirs: &str, all: &mut Tallies) {
    ecad_connect::settle_nets(&mut board);
    let nets = Item::all(&board).filter_map(|i| Some((i.id(&board)?.to_ascii_lowercase(), i.net()?)));
    let nets: HashMap<String, NetId> = nets.collect();
    let both = |ids: &[&str]| {
        let mut nets = ids.iter().filter_map(|i| nets.get(*i)).map(|n| n.0).collect::<Vec<_>>();
        nets.sort_unstable();
        nets
    };
    let mut found: BTreeMap<Vec<u32>, [f64; 2]> = BTreeMap::new();
    let mut over_track = HashSet::new();
    let far = |message: &str| without_actual(message).1;
    for f in ours.iter().filter(|f| f.kind == Kind::Creepage) {
        let nets = both(&f.items.iter().map(|i| i.uuid.as_str()).collect::<Vec<_>>());
        let layer = f.layer.as_deref().and_then(Layer::from_name);
        let mut tracks = board.tracks.iter().filter(|t| Some(t.layer) == layer && t.mid.is_none());
        let ways: Vec<Segment> = f.path.windows(2).map(|w| Segment { a: w[0], b: w[1] }).collect();
        if tracks.any(|t| ways.iter().any(|w| w.crosses(&Segment { a: t.start, b: t.end }))) {
            over_track.insert(nets.clone());
        }
        let best = &mut found.entry(nets).or_insert([f64::INFINITY; 2])[0];
        *best = best.min(far(&f.message));
    }
    for line in theirs.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        let [kind, _, _, _, items, _, message] = f[..] else { continue };
        if kind == Kind::Creepage.key() {
            let nets = both(&items.split(',').collect::<Vec<_>>());
            let best = &mut found.entry(nets).or_insert([f64::INFINITY; 2])[1];
            *best = best.min(far(message));
        }
    }
    for (nets, [ours, theirs]) in found {
        let is_same = (ours - theirs).abs() < 0.00015;
        let is_over = ours < theirs && over_track.contains(&nets);
        let topic = if is_over && !is_same { "creepage over tracks" } else { Kind::Creepage.key() };
        let theirs = if is_same || is_over { ours } else { theirs };
        count(all, topic, &ours.to_string(), &theirs.to_string(), || format!("nets {nets:?}"));
    }
}

/// The ids of a board's items. KiCad makes up ids for items that have none in the file, a broken
/// one, or the same as another one, so these do not count as known.
fn known_ids(board: &Board) -> HashSet<String> {
    let mut times: HashMap<String, usize> = HashMap::new();
    for id in Item::all(board).filter_map(|i| i.id(board)) {
        *times.entry(id.to_ascii_lowercase()).or_default() += 1;
    }
    let is_whole = |id: &str| matches!(id.chars().filter(|&c| c != '-').count(), 8 | 32);
    times.into_iter().filter(|t| t.1 == 1 && is_whole(&t.0)).map(|t| t.0).collect()
}

/// Whether we and KiCad call the items of a board the same and say that they are at the same place.
fn compare_names(board: &Board, known: &HashSet<String>, theirs: &str, all: &mut Tallies) {
    let mut board = board.clone();
    ecad_connect::settle_nets(&mut board);
    let rules = Rules::load(&board, &NoShapes);
    let enabled: LayerSet = board.layers.iter().map(|l| l.layer).collect();
    let ours: HashMap<String, Item> =
        Item::all(&board).filter_map(|i| Some((i.id(&board)?.to_ascii_lowercase(), i))).collect();
    for line in theirs.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        let ["item", id, x, y, name] = f[..] else { continue };
        let Some(item) = ours.get(id).filter(|_| known.contains(id)) else { continue };
        // KiCad makes fields with a number for a name out of hidden texts.
        let is_field = matches!(item, Item::Text(Some(_), t) if t.field.is_none() && !t.visible);
        // KiCad counts layers of zones that the board does not have.
        let is_wide = matches!(item, Item::Zone(_, z) if z.layers.iter().any(|l| !enabled.contains(l)));
        let is_other = matches!(item, Item::Other(..));
        if !is_field && !is_wide && !is_other {
            let own = ecad_drc::name(&board, &rules, *item).replace(['\t', '\n', '\r'], " ");
            count(all, "names", &own, name, || id.to_owned());
        }
        // KiCad tells where areas of footprints are in the library.
        if !is_other && !matches!(item, Item::Zone(Some(_), _)) {
            let at = ecad_drc::place(*item);
            count(all, "places", &format!("{} {}", at.x, at.y), &format!("{x} {y}"), || format!("{id} {name}"));
        }
    }
}

/// What a finding is about. The order of made up ids means nothing.
fn names<'a>(known: &HashSet<String>, ids: impl Iterator<Item = &'a str>) -> String {
    let mut ids: Vec<&str> = ids.map(|i| if known.contains(i) { i } else { "?" }).collect();
    if ids.contains(&"?") {
        ids.sort_unstable();
    }
    ids.join(",")
}
