use crate::track::{place, point, save};
use ecad_arrange::wish::wish;
use ecad_arrange::{FIELD, Here, Wish};
use ecad_board::{Board, Layer, NetId};
use ecad_drc::Kind;
use ecad_geom::{Angle, Pt, pt};
use ecad_route::{Changes, Mode, Place, Pose, Router, Settings};
use ecad_rules::Rules;
use ecad_sexpr::NodeId;
use ecad_shape::Places;
use std::collections::HashMap;
use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;

#[derive(Default)]
struct Options<'a> {
    out: Option<&'a str>,
    turn: f64,
    is_flipped: bool,
    around: bool,
    /// Also if something is wrong there.
    anyway: bool,
    only_try: bool,
}

/// Where the first part goes.
enum Goal {
    To(Pt),
    By(Pt),
}

/// How long the router may look for room.
const PATIENCE: Duration = Duration::from_secs(4);
/// What a part or its tracks can do wrong in a new place.
const WRONG: [Kind; 8] = [
    Kind::Clearance,
    Kind::ShortingItems,
    Kind::TracksCrossing,
    Kind::HoleClearance,
    Kind::HoleToHole,
    Kind::CopperEdgeClearance,
    Kind::CourtyardsOverlap,
    Kind::CopperOutsideBoard,
];
/// So many of one kind of trouble are listed.
const LISTED: usize = 5;

/// `ecad move BOARD PART... to X,Y [options]`
pub fn run(file: &str, words: &[&str]) -> crate::Outcome {
    let old = Board::open(Path::new(file)).map_err(|e| format!("{file}: {e}"))?;
    let (names, goal, options) = read(words)?;
    let parts = names.iter().map(|n| part(&old, n)).collect::<Result<Vec<_>, _>>()?;
    let from = old.footprints[parts[0]].transform.translate;
    let by = match goal {
        Goal::To(to) => to - from,
        Goal::By(by) => by,
    };
    let turn = Angle(options.turn);
    let pose = Pose { about: from, is_flipped: options.is_flipped, turn, by };
    if pose.is_start() {
        return Err("that is where it is already".into());
    }

    let mode = if options.around { Mode::WalkAround } else { Mode::Shove };
    let settings = Settings { mode, ..Settings::default() };
    let changes = carry(&old, &parts, &pose, settings.clone());
    let own: Vec<NetId> = parts.iter().flat_map(|&p| &old.footprints[p].pads).map(|p| p.net).collect();
    let is_other = |p: &Place| match p {
        Place::Track(i) => !own.contains(&old.tracks[*i as usize].net),
        Place::Via(i) => !own.contains(&old.vias[*i as usize].net),
        _ => false,
    };
    let pushed = changes.hidden().filter(is_other).count();

    let mut board = old.clone();
    let nodes: Vec<_> = parts.iter().map(|&p| old.footprints[p].node).collect();
    let wishes = held(&old, &nodes);
    board.edit("Move", |e| {
        changes.apply(e)?;
        if pose.is_flipped {
            e.flip(&nodes, pose.about)?;
        }
        if pose.turn != Angle::ZERO {
            e.rotate(&nodes, pose.about, pose.turn)?;
        }
        if by == pt(0, 0) { Ok(()) } else { e.translate(&nodes, by) }
    })?;
    // An area may have joined what it does not reach any more.
    let before = filled(&old)?;
    let mut now = filled(&board)?;
    if let Some(found) = ecad_route::rejoin(&before, &now, settings, PATIENCE) {
        board.edit("Join again", |e| found.changes.apply(e))?;
        now = filled(&board)?;
    }

    // Its new place counts more than where it was wanted before.
    let kept = new_wishes(&board, wishes);
    board.edit("Move", |e| kept.iter().try_for_each(|(n, wish)| e.set_field(*n, FIELD, wish)))?;

    let trouble = trouble(&before, &now);
    let at = board.footprints[parts[0]].transform.translate;
    let said = format!("{}: moved by {:.2} mm to {}", names.join(" and "), from.distance(at) * 1e-6, point(at));
    if !trouble.is_empty() && !options.anyway {
        let list = trouble.join("\n  ");
        return Err(format!("{} can't go there without trouble:\n  {list}\n--anyway takes that", names.join(" and ")).into());
    }
    println!("{said}");
    if pushed > 0 {
        println!("  pushed {pushed} tracks and vias of other nets aside");
    }
    if !kept.is_empty() {
        println!("  its new place is kept on the board. Its symbol may still name the old one");
    }
    for line in trouble {
        println!("  {line}");
    }
    if options.only_try {
        return Ok(ExitCode::SUCCESS);
    }
    save(&mut board, options.out.unwrap_or(file))
}

/// Which of these parts are where they are wanted, and what is wanted.
fn held(board: &Board, nodes: &[NodeId]) -> Vec<(NodeId, Wish)> {
    let Some(here) = Here::of(board) else { return Vec::new() };
    let own = board.footprints.iter().filter(|f| nodes.contains(&f.node));
    let wished = own.filter_map(|f| Some((f, wish(f)?.ok()?)));
    wished.filter(|(f, w)| here.holds(f, w)).map(|(f, w)| (f.node, w)).collect()
}

/// What to write to those that are not there any more.
fn new_wishes(board: &Board, held: Vec<(NodeId, Wish)>) -> Vec<(NodeId, String)> {
    let Some(here) = Here::of(board) else { return Vec::new() };
    let new = |(node, old): (NodeId, Wish)| {
        let f = board.footprints.iter().find(|f| f.node == node).filter(|f| !here.holds(f, &old))?;
        let side = Some(usize::from(f.side == Layer::B_CU));
        let new = if old.spot.is_some() { here.wish(f) } else { Wish { side, ..Wish::default() } };
        Some((node, new.to_string()))
    };
    held.into_iter().filter_map(new).collect()
}

fn read<'a>(words: &[&'a str]) -> Result<(Vec<&'a str>, Goal, Options<'a>), String> {
    let mut options = Options::default();
    let (mut names, mut goal) = (Vec::new(), None);
    let mut words = words.iter().copied();
    while let Some(word) = words.next() {
        let mut value = || words.next().ok_or(format!("expected something after {word}"));
        let spot = |w: &str| place(w).ok_or(format!("expected a point such as 120.5,80, not {w}"));
        match word {
            "-o" => options.out = Some(value()?),
            "to" => goal = Some(Goal::To(spot(value()?)?)),
            "by" => goal = Some(Goal::By(spot(value()?)?)),
            "--turn" => {
                let turn = value()?;
                let turn = turn.parse().ok().filter(|t: &f64| t.is_finite());
                options.turn = turn.ok_or("expected degrees after --turn, such as 90 or -45")?;
            }
            "--flip" => options.is_flipped = true,
            "--around" => options.around = true,
            "--anyway" => options.anyway = true,
            "--try" => options.only_try = true,
            _ if word.starts_with('-') => return Err(format!("what is {word}?")),
            _ => names.push(word),
        }
    }
    if names.is_empty() {
        return Err("expected which part, such as U1 to 120.5,80 or U1 by 0,2".into());
    }
    // It may also turn where it is.
    let is_turned = options.turn != 0.0 || options.is_flipped;
    let goal = goal.or(is_turned.then_some(Goal::By(pt(0, 0))));
    let goal = goal.ok_or("expected to where, such as to 120.5,80 or by 0,2")?;
    Ok((names, goal, options))
}

fn part(board: &Board, name: &str) -> Result<usize, String> {
    let is_it = |i: &usize| board.footprints[*i].reference().eq_ignore_ascii_case(name);
    let mut all = (0..board.footprints.len()).filter(is_it);
    let first = all.next().ok_or(format!("there is no part {name} on the board"))?;
    if all.next().is_some() {
        return Err(format!("there are several parts {name} on the board"));
    }
    if board.footprints[first].locked { Err(format!("{name} is locked")) } else { Ok(first) }
}

/// What tracks do when parts move.
fn carry(board: &Board, parts: &[usize], pose: &Pose, settings: Settings) -> Changes {
    let rules = Rules::load(board, &Places::new(board));
    let places = Places::with_rules(board, &rules);
    let mut router = Router::new(rules.on(board, &places), settings);
    let parts: Vec<u32> = parts.iter().map(|&p| p as u32).collect();
    router.start_carry(&parts, &[]);
    router.carry_to(pose, PATIENCE);
    router.changes()
}

/// The board with its areas poured again, if they were.
fn filled(board: &Board) -> Result<Board, ecad_board::EditError> {
    let mut board = board.clone();
    if board.zones.iter().any(|z| !z.fills.is_empty()) {
        let poured = ecad_fill::refill(board.clone());
        board.edit("Fill zones", |e| poured.store(e))?;
    }
    Ok(board)
}

/// What is wrong now and was not before.
fn trouble(before: &Board, now: &Board) -> Vec<String> {
    let mut torn: Vec<(NetId, Pt)> = ecad_route::torn(before, now);
    torn.sort_unstable();
    let open = torn.iter().map(|(net, at)| {
        format!("no room for a track of {} at {}", now.nets[net.0 as usize], point(*at))
    });
    let mut lines: Vec<String> = open.collect();
    let count = lines.len();
    shorten(&mut lines, count, "open connections");

    let find = |board: &Board| {
        let mut found = ecad_drc::check(board.clone(), true).findings;
        found.retain(|f| WRONG.contains(&f.kind));
        found
    };
    // Numbers change with each track that gets longer.
    let key = |f: &ecad_drc::Finding<Kind>| {
        let mut names: Vec<String> = f.items.iter().map(|i| without_numbers(&i.name)).collect();
        names.sort_unstable();
        (f.kind, names)
    };
    let mut known: HashMap<_, usize> = HashMap::new();
    find(before).iter().for_each(|f| *known.entry(key(f)).or_default() += 1);
    let mut wrong = Vec::new();
    for f in find(now) {
        match known.get_mut(&key(&f)) {
            Some(n) if *n > 0 => *n -= 1,
            _ => {
                let names: Vec<&str> = f.items.iter().map(|i| &*i.name).collect();
                wrong.push(format!("{} at {}: {}", f.message, point(f.at), names.join(", ")));
            }
        }
    }
    let count = wrong.len();
    shorten(&mut wrong, count, "things too close");
    lines.extend(wrong);
    lines
}

fn shorten(lines: &mut Vec<String>, count: usize, what: &str) {
    if count > LISTED {
        lines.truncate(LISTED);
        lines.push(format!("and {} more {what}", count - LISTED));
    }
}

fn without_numbers(name: &str) -> String {
    let is_length = |w: &&str| w.starts_with(|c: char| c.is_ascii_digit());
    name.split(' ').filter(|w| !is_length(w)).collect::<Vec<_>>().join(" ")
}
