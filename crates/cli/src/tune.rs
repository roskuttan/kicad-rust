use crate::track::save;
use ecad_board::{Board, NetId};
use ecad_connect::settle_nets;
use ecad_geom::{Nm, parse_mm};
use ecad_route::{Corners, Pattern};
use ecad_rules::matches_ignoring_case;
use ecad_tune::{Ask, Options, Told, Want};
use std::path::Path;
use std::process::ExitCode;

#[derive(Default)]
struct Words<'a> {
    out: Option<&'a str>,
    nets: Vec<&'a str>,
    to: Option<Nm>,
    options: Options,
    /// Only say how long all are.
    only_list: bool,
    only_try: bool,
}

/// `ecad tune BOARD [NET...] [options]`
pub fn run(file: &str, words: &[&str]) -> crate::Outcome {
    let mut board = Board::open(Path::new(file)).map_err(|e| format!("{file}: {e}"))?;
    let words = read(words)?;
    settle_nets(&mut board);
    let ask = match words.nets.is_empty() {
        true => Ask::Rules,
        false => Ask::Nets { nets: nets(&board, &words.nets)?, to: words.to },
    };
    if words.only_list {
        let all = ecad_tune::wants(&board, &ask);
        let all: Vec<Told> =
            all.into_iter().map(|want| Told { length: want.length, shapes: 0, is_shorter: false, want }).collect();
        tell(&board, &all, true, false);
        return Ok(ExitCode::SUCCESS);
    }
    let done = ecad_tune::tune(&mut board, &ask, &words.options)?;
    tell(&board, &done.all, !words.nets.is_empty(), true);
    if !done.has_changed() {
        return Ok(ExitCode::SUCCESS);
    }
    let shapes = |n: usize| if n == 1 { "1 shape".into() } else { format!("{n} shapes") };
    print!("{} laid", shapes(done.shapes.len()));
    println!("{}", if done.taken_off > 0 { format!(", {} taken off", shapes(done.taken_off)) } else { "".into() });
    if done.shorter > 0 {
        println!("{} got a shorter way", if done.shorter == 1 { "1 connection".into() } else { format!("{} connections", done.shorter) });
    }
    if words.only_try {
        return Ok(ExitCode::SUCCESS);
    }
    save(&mut board, words.out.unwrap_or(file))
}

fn read<'a>(all: &[&'a str]) -> Result<Words<'a>, String> {
    let mut out = Words::default();
    let mut words = all.iter().copied();
    while let Some(word) = words.next() {
        let mut value = || words.next().ok_or(format!("expected something after {word}"));
        let length = |w: &str| parse_mm(w).filter(|&l| l > 0).ok_or(format!("{w} is no length in mm"));
        let tuning = &mut out.options.tuning;
        match word {
            "-o" => out.out = Some(value()?),
            "--to" => out.to = Some(length(value()?)?),
            "--shape" => {
                tuning.pattern = match value()? {
                    "accordion" => Pattern::Accordion,
                    "trombone" => Pattern::Trombone,
                    "sawtooth" => Pattern::Sawtooth,
                    w => return Err(format!("the shapes are accordion, trombone and sawtooth, not {w}")),
                }
            }
            "--height" => tuning.height = Some(length(value()?)?),
            "--space" => tuning.space = Some(length(value()?)?),
            "--chamfer" => tuning.corners = Corners::Chamfered,
            "--again" => out.options.again = true,
            "--list" => out.only_list = true,
            "--try" => out.only_try = true,
            w if w.starts_with("--") => return Err(format!("there is no option {w}")),
            net => out.nets.push(net),
        }
    }
    if out.to.is_some() && out.nets.is_empty() {
        return Err("--to needs the nets that should be that long, such as \"DQ*\"".into());
    }
    Ok(out)
}

/// The nets with these names, which may have `*` and `?`, and may leave out all up to the last `/`
/// or `.` of the net.
fn nets(board: &Board, names: &[&str]) -> Result<Vec<NetId>, String> {
    let mut out = Vec::new();
    for name in names {
        let fits = |net: &str| {
            let own = net.rsplit(['/', '.']).next().unwrap_or(net);
            matches_ignoring_case(name, net) || matches_ignoring_case(name, own)
        };
        let ids = (0..).map(NetId).zip(&board.nets).filter(|(_, net)| !net.is_empty() && fits(net));
        let mut ids = ids.map(|(id, _)| id).peekable();
        if ids.peek().is_none() {
            return Err(format!("no net fits {name}"));
        }
        let has_track = |id: &NetId| board.tracks.iter().any(|t| t.net == *id);
        let found: Vec<NetId> = ids.filter(has_track).collect();
        if found.is_empty() {
            return Err(format!("{name} has no tracks yet"));
        }
        out.extend(found.into_iter().filter(|id| !out.contains(id)).collect::<Vec<_>>());
    }
    Ok(out)
}

/// One line for each reason, and one for each connection that is not right, or for all.
fn tell(board: &Board, all: &[Told], lists_all: bool, is_done: bool) {
    let mut reasons: Vec<&str> = Vec::new();
    for told in all {
        if !reasons.contains(&&*told.want.why) {
            reasons.push(&told.want.why);
        }
    }
    let right = |these: &[&Told]| these.iter().filter(|t| t.is_good() && !t.want.is_open).count();
    let before = |these: &[&Told]| these.iter().filter(|t| t.want.is_good() && !t.want.is_open).count();
    let count = |these: &[&Told]| {
        let (now, old) = (right(these), before(these));
        let old = if is_done && now != old { format!(", {old} before") } else { String::new() };
        format!("{now} of {} right{old}", these.len())
    };
    let every: Vec<&Told> = all.iter().collect();
    if all.is_empty() {
        println!("nothing on this board has to have a certain length");
        return;
    }
    if reasons.len() > 1 {
        println!("{}", count(&every));
    }
    for why in reasons {
        let these: Vec<&Told> = all.iter().filter(|t| t.want.why == why).collect();
        println!("{}{}", if why.is_empty() { String::new() } else { format!("{why}: ") }, count(&these));
        for told in these.iter().filter(|t| lists_all || !t.is_good() || t.want.is_open || t.is_shorter) {
            let nets: Vec<&str> = told.want.nets.iter().map(|n| &*board.nets[n.0 as usize]).collect();
            println!("  {}: {}", nets.join(" and "), state(told, is_done));
        }
    }
}

/// Such as `31.250 mm, was 30.100: 0.350 mm too short, there is no more room beside it`.
fn state(told: &Told, is_done: bool) -> String {
    let Told { want, length, shapes, is_shorter } = told;
    let Want { least, most, .. } = *want;
    let unit = if want.is_time { "ps" } else { "mm" };
    // Nanometres and attoseconds.
    let size = |x: i64| format!("{:.3}", x as f64 / 1e6);
    if want.is_open {
        return "not connected all the way yet".into();
    }
    let was = if want.length == *length { String::new() } else { format!(", was {}", size(want.length)) };
    let was = was + if *is_shorter { ", on a shorter way" } else { "" };
    let rest = match length {
        l if l < &least && is_done => {
            format!(": {} {unit} too short, there is no more room beside it", size(least - l))
        }
        l if l < &least => format!(": {} {unit} too short", size(least - l)),
        l if l > &most && is_done && *shapes == 0 => {
            format!(": {} {unit} too long, also when straight, and there is no shorter way without moving others", size(l - most))
        }
        l if l > &most => format!(": {} {unit} too long", size(l - most)),
        _ => String::new(),
    };
    format!("{} {unit}{was}{rest}", size(*length))
}
