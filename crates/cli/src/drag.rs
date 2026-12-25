use crate::track::{copper_layer, place, point, put};
use ecad_board::{Board, Layer, LayerSet, NetId, Track};
use ecad_geom::{Pt, Vec2};
use ecad_intent::Intent;
use ecad_roles::Roles;
use ecad_route::{Changes, Copper, Mode, Place, Pointer, Router, Settings, Spot};
use ecad_rules::Rules;
use ecad_shape::Places;
use std::path::Path;
use std::process::ExitCode;

#[derive(Default)]
struct Options<'a> {
    out: Option<&'a str>,
    layer: Option<Layer>,
    /// Drag what is here too.
    with: Vec<(&'a str, Pt)>,
    /// Only one line of a pair.
    single: bool,
    around: bool,
    /// As far as there is room.
    far: bool,
    only_try: bool,
}

/// Where the middle of a track or via goes.
enum Goal {
    To(Pt),
    By(Pt),
}

/// What is dragged follows the pointer in steps like this, so that it pushes others ahead of it.
const STEP: f64 = 100_000.0;
/// As near as this is there.
const NEAR: f64 = 1_000.0;

/// `ecad drag BOARD FROM TO [options]`
pub fn run(file: &str, words: &[&str]) -> crate::Outcome {
    let mut board = Board::open(Path::new(file)).map_err(|e| format!("{file}: {e}"))?;
    let (from, goal, options) = read(&board, words)?;
    let mut what = vec![at(&board, from, options.layer)?];
    for &with in &options.with {
        let place = at(&board, with, options.layer)?;
        if !what.contains(&place) {
            what.push(place);
        }
    }
    let Dragged { changes, nets, from, to, short } = drag(&board, &what, from.1, &goal, &options)?;
    let names: Vec<&str> = nets.iter().map(|n| board.nets[n.0 as usize].as_str()).collect();
    let far = from.distance(to) * 1e-6;
    if short > NEAR && !options.far {
        return Err(format!(
            "there is no room for {} there: {} gets as near as {:.2} mm. --far takes that",
            names.join(" and "),
            names[0],
            short * 1e-6
        )
        .into());
    }
    let Some(changes) = changes.filter(|c| !c.is_empty()) else {
        return Err(format!("{} can't move there at all", names.join(" and ")).into());
    };
    let rest = if short > NEAR { format!(", up to {:.2} mm short of it", short * 1e-6) } else { String::new() };
    println!("{}: dragged by {far:.2} mm to {}{rest}", names.join(" and "), point(to));
    let is_other = |p: &Place| match p {
        Place::Track(i) => !nets.contains(&board.tracks[*i as usize].net),
        Place::Via(i) => !nets.contains(&board.vias[*i as usize].net),
        _ => false,
    };
    let pushed = changes.hidden().filter(is_other).count();
    if pushed > 0 {
        println!("  pushed {pushed} tracks and vias of other nets aside");
    }
    if options.only_try {
        return Ok(ExitCode::SUCCESS);
    }
    put(&mut board, "Drag a track", &changes, options.out.unwrap_or(file))
}

type Named<'a> = (&'a str, Pt);

fn read<'a>(board: &Board, words: &[&'a str]) -> Result<(Named<'a>, Goal, Options<'a>), String> {
    let mut options = Options::default();
    let (mut from, mut to, mut is_by): (Option<Named>, _, _) = (None, None, false);
    let mut words = words.iter().copied();
    let place = |w: &'a str| {
        place(w).map(|p| (w, p)).ok_or(format!("expected a point such as 120.5,80, not {w}"))
    };
    while let Some(word) = words.next() {
        let mut value = || words.next().ok_or(format!("expected something after {word}"));
        match word {
            "-o" => options.out = Some(value()?),
            "--layer" => options.layer = Some(copper_layer(board, value()?)?),
            "--with" => options.with.push(place(value()?)?),
            "--single" => options.single = true,
            "--around" => options.around = true,
            "--far" => options.far = true,
            "--try" => options.only_try = true,
            "by" if from.is_some() && to.is_none() => is_by = true,
            _ if from.is_none() => from = Some(place(word)?),
            _ if to.is_none() => to = Some(place(word)?.1),
            _ => return Err(format!("one place to drag to is enough, what is {word}?")),
        }
    }
    let (Some(from), Some(to)) = (from, to) else {
        return Err("expected what to drag and to where, such as 120.5,80 120.5,82 or 120.5,80 by 0,2".into());
    };
    Ok((from, if is_by { Goal::By(to) } else { Goal::To(to) }, options))
}

/// How far a point is from the middle of a track.
fn off(track: &Track, p: Pt) -> f64 {
    let Some(c) = track.arc().and_then(|a| a.circle()) else {
        let (v, w) = ((track.end - track.start).vec(), (p - track.start).vec());
        let along = (v.dot(w) / v.dot(v).max(1.0)).clamp(0.0, 1.0);
        return (w - v.scaled(along)).length();
    };
    let v = p.vec() - c.center;
    let ends = track.start.distance(p).min(track.end.distance(p));
    let start = track.start.vec() - c.center;
    let turn = (start.cross(v).atan2(start.dot(v)) * c.sweep.signum()).rem_euclid(std::f64::consts::TAU);
    if turn <= c.sweep.abs() { (v.length() - c.radius).abs() } else { ends }
}

/// The via or track at a point.
fn at(board: &Board, (word, p): Named, layer: Option<Layer>) -> Result<Place, String> {
    let is_there = |t: &Track| off(t, p) <= f64::from(t.width) / 2.0 + NEAR;
    let vias = board.vias.iter().enumerate();
    let via = vias.filter(|(_, v)| v.position.distance(p) <= f64::from(v.largest_size()) / 2.0).map(|(i, _)| i);
    if let Some(i) = via.min_by(|&a, &b| {
        let far = |i: usize| board.vias[i].position.distance(p);
        far(a).total_cmp(&far(b))
    }) {
        return match board.vias[i].locked {
            true => Err(format!("the via at {word} is locked")),
            false => Ok(Place::Via(i as u32)),
        };
    }
    let tracks = board.tracks.iter().enumerate();
    let tracks = tracks.filter(|(_, t)| is_there(t) && layer.is_none_or(|l| t.layer == l));
    let tracks: Vec<(usize, &Track)> = tracks.collect();
    let nearest = tracks.iter().min_by(|a, b| off(a.1, p).total_cmp(&off(b.1, p)));
    let on = layer.map_or(String::new(), |l| format!(" on {}", l.name()));
    let &(i, track) = nearest.ok_or(format!("there is no track or via at {word}{on}"))?;
    if let Some((_, other)) = tracks.iter().find(|(_, t)| t.layer != track.layer) {
        let (a, b) = (track.layer.name(), other.layer.name());
        return Err(format!("there are tracks on {a} and {b} at {word}: choose with --layer"));
    }
    if track.locked { Err(format!("the track at {word} is locked")) } else { Ok(Place::Track(i as u32)) }
}

struct Dragged {
    changes: Option<Changes>,
    nets: Vec<NetId>,
    from: Pt,
    to: Pt,
    /// How far from there it ended.
    short: f64,
}

fn drag(
    board: &Board,
    what: &[Place],
    from: Pt,
    goal: &Goal,
    options: &Options,
) -> Result<Dragged, String> {
    let rules = Rules::load(board, &Places::new(board));
    let intent = Intent::of(board, &Roles::of(board), &rules);
    let places = Places::with_rules(board, &rules);
    let mode = if options.around { Mode::WalkAround } else { Mode::Shove };
    let settings = Settings { mode, smooth_dragged: false, ..Settings::default() };
    let mut router = Router::new(rules.on(board, &places), settings);
    router.add_pairs(intent.pairs());
    let pointer = Pointer {
        at: from,
        reach: 0,
        grid: None,
        snaps: false,
        layer: Layer::F_CU,
        shown: LayerSet::ALL_COPPER,
    };
    let start = router.spot_on(what[0], &pointer);
    let start = start.ok_or("the router can't move this")?;
    let net = start.item.map_or(NetId::NONE, |i| router.net_of(i));
    router.settings.drag_pairs = !options.single && intent.net(net).partner.is_some();
    let others = router.items_of(&what[1..]);
    let to = match *goal {
        Goal::To(to) => to,
        Goal::By(by) => start.at + by,
    };
    if to == start.at {
        return Err("that is where it is already".into());
    }
    let is_track = matches!(what[0], Place::Track(_));
    let go = |router: &mut Router, steps: usize| {
        if !router.start_drag_with(start, &others, false) {
            return None;
        }
        for step in 1..=steps {
            let by: Vec2 = (to - start.at).vec().scaled(step as f64 / steps as f64);
            router.go_to(Spot::from(start.at + by.round()));
        }
        let far = |c: &Copper| match c {
            Copper::Track(t) if is_track && t.net == net => Some(off(t, to)),
            Copper::Via(v) if !is_track && v.net == net => Some(v.position.distance(to)),
            _ => None,
        };
        let changes = router.changes();
        let head = router.head();
        let nearest = head.iter().chain(changes.shown()).filter_map(far).min_by(f64::total_cmp);
        Some(nearest.unwrap_or(start.at.distance(to)))
    };
    let steps = ((to - start.at).vec().length() / STEP).ceil().max(1.0) as usize;
    let mut short = go(&mut router, steps).ok_or("these can't be dragged together")?;
    if short > NEAR && steps > 1 {
        // At once it may find a way that is not on the way there.
        let at_once = go(&mut router, 1).unwrap_or(f64::INFINITY);
        short = if at_once < short { at_once } else { go(&mut router, steps).unwrap_or(short) };
    }
    let nets = router.nets();
    Ok(Dragged { changes: router.finish(false), nets, from: start.at, to, short })
}
