use ecad_advice::{Advisor, Reason};
use ecad_board::{Board, Layer, LayerSet, NetId, Track, Via};
use ecad_geom::{Nm, Pt, format_mm, parse_mm};
use ecad_route::{Changes, Copper, Mode, Place, Pointer, Refusal, Router, Settings, Spot, Wish};
use ecad_rules::Rules;
use ecad_shape::Places;
use std::path::Path;
use std::process::ExitCode;

/// A place on the way.
struct Stop<'a> {
    word: &'a str,
    /// Pads with this number, or none if it is just a point.
    pads: Vec<Place>,
    at: Pt,
    /// Has a via, which leads to another layer.
    via: Option<Option<Layer>>,
}

#[derive(Default)]
struct Options<'a> {
    out: Option<&'a str>,
    width: Option<Nm>,
    gap: Option<Nm>,
    layer: Option<Layer>,
    /// Both lines of a pair, or only one. None if it is as it fits.
    pair: Option<bool>,
    /// Also lay all tracks beside it that go to the same part.
    together: bool,
    /// Also lay tracks from these places.
    with: Vec<Stop<'a>>,
    around: bool,
    /// The same width all the way, also at small pads.
    one_width: bool,
    only_try: bool,
}

/// What came out, for people.
struct Laid {
    changes: Changes,
    nets: Vec<NetId>,
    width: Nm,
    gap: Option<Nm>,
    reason: Option<Reason>,
}

/// So many things that are in the way are listed.
const MOST: usize = 5;

/// `ecad track BOARD FROM TO... [options]`
pub fn run(file: &str, words: &[&str]) -> crate::Outcome {
    let mut board = Board::open(Path::new(file)).map_err(|e| format!("{file}: {e}"))?;
    let (stops, options) = read(&board, words)?;
    let rules = Rules::load(&board, &Places::new(&board));
    let advisor = Advisor::new(&board, &rules);
    let laid = lay(&board, &rules, &advisor, &stops, &options)?;
    drop(rules);

    let (mut tracks, mut vias): (Vec<Track>, Vec<Via>) = Default::default();
    for a in laid.changes.added.iter().map(|a| &a.copper) {
        match a {
            Copper::Track(t) if laid.nets.contains(&t.net) => tracks.push(t.clone()),
            Copper::Via(v) if laid.nets.contains(&v.net) => vias.push((**v).clone()),
            _ => {}
        }
    }
    tell(&board, &laid, &tracks, &vias);
    for tip in advisor.drawn(&tracks, &vias) {
        println!("  {}: {}", tip.title, tip.says);
    }
    if options.only_try {
        return Ok(ExitCode::SUCCESS);
    }
    put(&mut board, "Lay a track", &laid.changes, options.out.unwrap_or(file))
}

/// Makes the changes, pours the areas again that were poured, and saves the board.
pub fn put(board: &mut Board, label: &str, changes: &Changes, out: &str) -> crate::Outcome {
    board.edit(label, |e| changes.apply(e))?;
    save(board, out)
}

/// Pours the areas again that were poured, and saves the board.
pub fn save(board: &mut Board, out: &str) -> crate::Outcome {
    if board.zones.iter().any(|z| !z.fills.is_empty()) {
        let poured = ecad_fill::refill(board.clone());
        board.edit("Fill zones", |e| poured.store(e))?;
    }
    std::fs::write(out, board.doc.write(Default::default()))?;
    println!("wrote {out}");
    Ok(ExitCode::SUCCESS)
}

/// A point such as `120.5,80`.
pub fn place(word: &str) -> Option<Pt> {
    let (x, y) = word.split_once(',')?;
    Some(Pt { x: parse_mm(x)?, y: parse_mm(y)? })
}

pub fn copper_layer(board: &Board, name: &str) -> Result<Layer, String> {
    let on_board = |l: &Layer| l.is_copper() && board.layers.iter().any(|b| b.layer == *l);
    Layer::from_name(name).filter(on_board).ok_or(format!("{name} is no copper layer of the board"))
}

fn read<'a>(board: &Board, words: &[&'a str]) -> Result<(Vec<Stop<'a>>, Options<'a>), String> {
    let (mut stops, mut options): (Vec<Stop>, _) = (Vec::new(), Options::default());
    let mut words = words.iter().copied().peekable();
    while let Some(word) = words.next() {
        let mut value = || words.next().ok_or(format!("expected something after {word}"));
        let length = |w: &str| parse_mm(w).filter(|&l| l > 0).ok_or(format!("{w} is no length in mm"));
        match word {
            "-o" => options.out = Some(value()?),
            "--width" => options.width = Some(length(value()?)?),
            "--gap" => options.gap = Some(length(value()?)?),
            "--layer" => options.layer = Some(copper_layer(board, value()?)?),
            "--pair" => options.pair = Some(true),
            "--single" => options.pair = Some(false),
            "--together" => options.together = true,
            "--with" => {
                let words = value()?;
                // A point has a comma too.
                let all: Vec<&str> = match place(words) {
                    Some(_) => vec![words],
                    None => words.split(',').filter(|w| !w.is_empty()).collect(),
                };
                for word in all {
                    options.with.push(stop(board, word)?);
                }
            }
            "--around" => options.around = true,
            "--one-width" => options.one_width = true,
            "--try" => options.only_try = true,
            "via" => {
                let last = stops.last_mut().filter(|s| s.via.is_none());
                let last = last.ok_or("a via comes right after its place, as in \"120.5,80 via\"")?;
                let layer = words.peek().and_then(|w| copper_layer(board, w).ok());
                if layer.is_some() {
                    words.next();
                }
                last.via = Some(layer);
            }
            _ => stops.push(stop(board, word)?),
        }
    }
    if stops.len() < 2 {
        return Err("a track needs two places at least, such as U1.3 and 120.5,80".into());
    }
    // Of several pads with one number, it is the one nearest to the place before or after.
    for i in 0..stops.len() {
        let near = stops[if i == 0 { 1 } else { i - 1 }].at;
        let at = |p: &Place| pad_of(board, *p).map(|p| p.position);
        stops[i].pads.sort_by_key(|p| at(p).map(|at| at.distance_sq(near)));
        if let Some(at) = stops[i].pads.first().and_then(at) {
            stops[i].at = at;
        }
    }
    Ok((stops, options))
}

fn stop<'a>(board: &Board, word: &'a str) -> Result<Stop<'a>, String> {
    if let Some(at) = place(word) {
        return Ok(Stop { word, pads: Vec::new(), at, via: None });
    }
    let unknown = || format!("expected a pad such as U1.3, or a point such as 120.5,80, not {word}");
    let (part, number) = word.rsplit_once('.').ok_or_else(unknown)?;
    let mut parts = board.footprints.iter().enumerate().filter(|(_, f)| f.reference() == part).peekable();
    if parts.peek().is_none() {
        return Err(format!("there is no part {part} on the board"));
    }
    let pads = parts.flat_map(|(f, footprint)| {
        let pads = footprint.pads.iter().enumerate().filter(|(_, p)| p.number == number);
        pads.map(move |(i, p)| (Place::Pad(f as u32, i as u32), p.position))
    });
    let pads: Vec<(Place, Pt)> = pads.collect();
    let at = pads.first().ok_or(format!("{part} has no pad {number}"))?.1;
    Ok(Stop { word, pads: pads.into_iter().map(|p| p.0).collect(), at, via: None })
}

fn pad_of(board: &Board, place: Place) -> Option<&ecad_board::Pad> {
    let Place::Pad(f, i) = place else { return None };
    board.footprints.get(f as usize)?.pads.get(i as usize)
}

/// The only copper layer of a pad, if it is not on several.
fn layer_of(board: &Board, stop: &Stop) -> Option<Layer> {
    let pad = pad_of(board, *stop.pads.first()?)?;
    let mut layers = board.layers.iter().map(|l| l.layer).filter(|&l| l.is_copper() && pad.layers.contains(l));
    layers.next().filter(|_| layers.next().is_none())
}

fn lay(
    board: &Board,
    rules: &Rules,
    advisor: &Advisor,
    stops: &[Stop],
    options: &Options,
) -> Result<Laid, String> {
    let places = Places::with_rules(board, rules);
    let mode = if options.around { Mode::WalkAround } else { Mode::Shove };
    let settings = Settings { mode, necks: !options.one_width, ..Settings::default() };
    let mut router = Router::new(rules.on(board, &places), settings);
    router.add_pairs(advisor.intent.pairs());
    let first = &stops[0];
    let layer = layer_of(board, first).or(options.layer);
    let next = (first.via.is_none()).then(|| layer_of(board, &stops[1])).flatten();
    let layer = layer.or(next).unwrap_or(Layer::F_CU);
    let mut spot = find(&router, first, layer);
    let Some(item) = spot.item else {
        return Err(format!("nothing to start at: there is no pad, via or track at {}", first.word));
    };
    let net = router.net_of(item);
    let name = |net: NetId| board.nets[net.0 as usize].as_str();
    let is_paired = advisor.intent.net(net).partner.is_some();
    let both = router.starts_of_pair(spot);
    let mut several = Vec::new();
    if options.together {
        several = router.alike(spot, layer);
        if several.len() < 2 {
            return Err(format!("nothing beside {} goes to the same part", first.word));
        }
    }
    for stop in &options.with {
        let spot_here = find(&router, stop, layer);
        let Some(here) = spot_here.item else {
            return Err(format!("nothing to start at: there is no pad, via or track at {}", stop.word));
        };
        if several.is_empty() {
            several.push(spot);
        }
        if several.iter().all(|s| s.item.is_none_or(|i| router.net_of(i) != router.net_of(here))) {
            several.push(spot_here);
        }
    }
    let is_group = several.len() > 1;
    let is_pair = !is_group
        && options.pair.unwrap_or(is_paired && both.is_some_and(|s| s.is_likely));
    let mut nets = vec![net];
    let others = several.iter().skip(1).filter_map(|s| s.item);
    nets.extend(others.map(|i| router.net_of(i)));
    nets.extend(both.filter(|_| is_pair).map(|s| router.net_of(s.items[1])));

    let wish = |layer: Layer| {
        let sizing = advisor.sizes(net, layer);
        let gap = sizing.gap.filter(|_| is_pair);
        let is_usual = sizing.reason == Reason::Class && gap.is_none();
        Wish {
            width: options.width.or((!is_usual).then_some(sizing.width)),
            gap: options.gap.or(gap),
            ..Wish::default()
        }
    };
    let begin = |router: &mut Router, spot: Spot, layer: Layer| {
        let begun = match is_pair {
            _ if is_group => router.start_several(&several, layer, wish(layer)),
            true => router.start_pair(spot, layer, wish(layer)),
            false => router.start_route(spot, layer, wish(layer)),
        };
        begun.map_err(|why| refused(&why, first.word))
    };
    begin(&mut router, spot, layer)?;
    let sizes = router.sizes(spot, layer);
    let start = router.layer().unwrap_or(layer);
    let mut changes = None;
    if let Some(to) = first.via {
        router.add_via(to.unwrap_or(other_side(start)));
        if !router.lead_to(spot, false) {
            return Err(format!("there is no room for a via at {}", first.word));
        }
        router.set_wish(wish(router.layer().unwrap_or(start)));
    }
    for (i, stop) in stops.iter().enumerate().skip(1) {
        let layer = router.layer().unwrap_or(start);
        let pad = stop.pads.first().and_then(|&p| pad_of(board, p));
        if let Some(pad) = pad.filter(|p| !nets.contains(&p.net)) {
            let nets: Vec<&str> = nets.iter().map(|&n| name(n)).collect();
            return Err(format!("{} belongs to {}, and the track to {}", stop.word, name(pad.net), nets.join(" and ")));
        }
        if let Some(only) = layer_of(board, stop).filter(|&l| l != layer) {
            let (only, layer) = (only.name(), layer.name());
            return Err(format!(
                "{} is on {only}, but the track is on {layer} there: it needs a via on the way, such as \"120.5,80 via\"",
                stop.word
            ));
        }
        spot = find(&router, stop, layer);
        if let Some(to) = stop.via {
            router.add_via(to.unwrap_or(other_side(layer)));
        }
        if !router.lead_to(spot, i + 1 == stops.len()) {
            let mut why = format!("found no way to {} on {}", stop.word, layer.name());
            why += match (stop.via.is_some(), is_pair) {
                (false, _) if is_group => " for all of them side by side",
                (false, _) => "",
                (true, _) if is_group => " with room for all vias there",
                (true, false) => " with room for a via there",
                (true, true) => " with room for both vias there",
            };
            why += if options.around { "" } else { ", also not by pushing others aside" };
            let width = format_mm(router.sizes(spot, layer).width);
            if is_group {
                why += &format!(". The tracks are {width} mm wide: try a smaller --width, or fewer of them --with");
            } else if is_pair {
                why += &format!(". The lines are {width} mm wide: try a smaller --width, or --single");
            } else if let Some((_, got)) = router.ends() {
                let far = got.distance(stop.at) * 1e-6;
                why += &format!(". It is {width} mm wide and gets to {}, {far:.2} mm short of it", point(got));
            }
            let clashes = router.clashes();
            for thing in clashes.iter().take(MOST) {
                why += &format!("\n  in the way: {}", ecad_drc::name(board, rules, thing.on(board)));
            }
            return Err(why);
        }
        let is_last = i + 1 == stops.len();
        if router.is_done() || is_last {
            changes = router.finish(false).or(changes);
            if !is_last {
                if is_group {
                    return Err(format!("the tracks end at {} already", stop.word));
                }
                spot = find(&router, stop, layer);
                begin(&mut router, spot, layer)?;
            }
        } else {
            router.set_wish(wish(router.layer().unwrap_or(layer)));
        }
    }
    if is_group {
        // One of them may have got less than the others.
        let has_track = |n: &&NetId| {
            changes.iter().flat_map(|c| &c.added).any(|a| matches!(&a.copper, Copper::Track(t) if t.net == **n))
        };
        if let Some(net) = nets.iter().find(|n| !has_track(n)) {
            return Err(format!("no track came out for {}", name(*net)));
        }
    }
    let changes = changes.ok_or("the track is there already")?;
    let reason = options.width.is_none().then(|| advisor.sizes(net, start).reason);
    let pair = is_pair.then(|| wish(start).gap.unwrap_or(sizes.gap));
    Ok(Laid { changes, nets, width: wish(start).width.unwrap_or(sizes.width), gap: pair, reason })
}

fn other_side(layer: Layer) -> Layer {
    if layer == Layer::F_CU { Layer::B_CU } else { Layer::F_CU }
}

/// What is at a stop, for the track that is being laid or could start there.
fn find(router: &Router, stop: &Stop, layer: Layer) -> Spot {
    let pointer =
        Pointer { at: stop.at, reach: 0, grid: None, snaps: true, layer, shown: LayerSet::ALL_COPPER };
    let pad = stop.pads.first().and_then(|&p| router.spot_on(p, &pointer));
    pad.unwrap_or_else(|| router.spot(&pointer))
}

fn refused(why: &Refusal, place: &str) -> String {
    match why {
        Refusal::NotCopper => "tracks only run on copper layers".to_owned(),
        Refusal::BareHole => format!("the hole at {place} has no copper"),
        Refusal::RuleArea(name) if name.is_empty() => format!("a rule area at {place} forbids tracks"),
        Refusal::RuleArea(name) => format!("the rule area {name} at {place} forbids tracks"),
        Refusal::Text => format!("there is text at {place}"),
        Refusal::TooClose => format!("even a thin track is too close to something at {place}"),
        Refusal::NoPair => format!("what is at {place} is not half of a differential pair"),
        Refusal::NothingBeside => format!("there is only one track to lay from {place}"),
        Refusal::OnOtherLayers => "the tracks start on different layers".to_owned(),
        Refusal::NoOtherHalf => format!("the other half of the pair is not next to {place}"),
    }
}

pub fn point(p: Pt) -> String {
    format!("{:.2},{:.2}", p.x as f64 * 1e-6, p.y as f64 * 1e-6)
}

fn tell(board: &Board, laid: &Laid, tracks: &[Track], vias: &[Via]) {
    let length = |net: NetId| {
        let own = tracks.iter().filter(|t| t.net == net);
        own.map(|t| match t.arc().and_then(|a| a.circle()) {
            Some(c) => c.radius * c.sweep.abs(),
            None => t.start.distance(t.end),
        } * 1e-6).sum::<f64>()
    };
    for &net in &laid.nets {
        let vias = match vias.iter().filter(|v| v.net == net).count() {
            0 => String::new(),
            1 => ", 1 via".to_owned(),
            n => format!(", {n} vias"),
        };
        println!("{}: {:.2} mm of track{vias}", board.nets[net.0 as usize], length(net));
    }
    let gap = laid.gap.map_or(String::new(), |g| format!(", {} mm apart", format_mm(g)));
    let why = laid.reason.as_ref().map_or(String::new(), |r| format!(" ({})", r.says(|l| l.name())));
    println!("  {} mm wide{gap}{why}", format_mm(laid.width));
    let is_other = |p: &Place| match p {
        Place::Track(i) => !laid.nets.contains(&board.tracks[*i as usize].net),
        Place::Via(i) => !laid.nets.contains(&board.vias[*i as usize].net),
        _ => false,
    };
    let pushed = laid.changes.hidden().filter(is_other).count();
    if pushed > 0 {
        println!("  pushed {pushed} tracks and vias of other nets aside");
    }
}
