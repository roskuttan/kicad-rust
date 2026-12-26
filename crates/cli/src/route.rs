use ecad_autoroute::wishes::{Sum, VARIABLES, Wishes};
use ecad_autoroute::{Open, Why, route_as_wished, strip};
use ecad_board::Board;
use ecad_compute::{Choice, Compute, Watch};
use ecad_geom::{Pt, Rect};
use ecad_rules::Rules;
use ecad_shape::Places;
use std::io::{IsTerminal, Write};
use std::num::NonZeroUsize;
use std::path::Path;
use std::process::ExitCode;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, Instant};

/// Shows how far some work is, and ends it after some time. Also says whether that was needed.
pub fn follow<T>(most: Option<Duration>, work: impl FnOnce(&Watch) -> T) -> (T, bool) {
    let (start, watch) = (Instant::now(), Watch::default());
    let found = std::thread::scope(|s| {
        let (finished, wait) = channel::<()>();
        let watch = &watch;
        s.spawn(move || {
            let shows = std::io::stderr().is_terminal();
            let mut stage = "";
            // The channel closes when the work ends, also if it panics.
            while wait.recv_timeout(Duration::from_millis(200)) == Err(RecvTimeoutError::Timeout) {
                if most.is_some_and(|s| start.elapsed() > s) {
                    watch.stop();
                }
                let now = watch.stage();
                if now != stage {
                    stage = now;
                    eprintln!("{}{:4.0} s: {stage}", if shows { "\r\x1b[K" } else { "" }, start.elapsed().as_secs_f32());
                }
                if shows {
                    let (done, total) = watch.progress();
                    eprint!("\r{done} of {total} connections, {:.0} s ", start.elapsed().as_secs_f32());
                    let _ = std::io::stderr().flush();
                }
            }
            if shows {
                eprint!("\r\x1b[K");
            }
        });
        let _finished = finished;
        work(watch)
    });
    (found, watch.is_stopped())
}

/// Options for what a person wants. Those from the fourth on are in the order of [`VARIABLES`].
const WISHES: [&str; 13] = [
    "--only", "--parts", "--area", "--first", "--skip", "--layers", "--no-vias", "--ways", "--via-price", "--vias-in-pads", "--gaps-through", "--widths",
    "--ground-vias",
];

/// Names after an option, with commas between them.
fn names(text: &str) -> Vec<String> {
    text.split(',').map(str::trim).filter(|t| !t.is_empty()).map(str::to_owned).collect()
}

/// Two corners in millimetres, such as `10,10,40,30`.
fn area(text: &str) -> Option<Rect> {
    let numbers: Option<Vec<f64>> = text.split(',').map(|n| n.trim().parse().ok()).collect();
    let [a, b, c, d] = numbers?[..] else { return None };
    let at = |x: f64, y: f64| Pt { x: (x * 1e6) as i32, y: (y * 1e6) as i32 };
    Some(Rect::of([at(a, b), at(c, d)]))
}

/// Keeps wishes in the project of a board.
fn save(board: &Path, wishes: &Wishes) -> std::io::Result<()> {
    ecad_project::change_file(board, |json| {
        if !json["text_variables"].is_object() {
            json["text_variables"] = serde_json::json!({});
        }
        let Some(all) = json["text_variables"].as_object_mut() else { return };
        for (name, text) in VARIABLES.into_iter().zip(wishes.texts()) {
            match text.is_empty() {
                true => _ = all.remove(name),
                false => _ = all.insert(name.to_owned(), text.into()),
            }
        }
    })
}

/// `ecad route BOARD [-o FILE] [--again] [--cores N] [--seconds N]`, and what a person wants: see the
/// help. It adds to what the project holds, or takes its place.
pub fn run(words: &[&str]) -> crate::Outcome {
    // The board may stand anywhere among the options.
    let takes_text = |o: &str| WISHES.contains(&o) || ["--cores", "--seconds", "-o"].contains(&o);
    let is_board = |i: &usize| !words[*i].starts_with('-') && (*i == 0 || !takes_text(words[*i - 1]));
    let at = (0..words.len()).find(is_board).ok_or("which board?")?;
    let (file, options) = (words[at], [&words[..at], &words[at + 1..]].concat());
    let (mut out, mut again, mut cores, mut seconds) = (file, false, None, None);
    let mut board = Board::open(Path::new(file)).map_err(|e| format!("{file}: {e}"))?;
    let (mut wishes, mut notes) = Wishes::of(&board);
    let mut is_saved = false;
    let mut options = options.iter();
    while let Some(o) = options.next() {
        if let Some(i) = WISHES.iter().position(|w| w == o) {
            let text = options.next().ok_or(format!("something has to follow {o}"))?;
            let mut texts = [""; VARIABLES.len()];
            match i {
                0 => wishes.only = names(text),
                1 => wishes.parts = names(text),
                2 => wishes.area = Some(area(text).ok_or("expected an area like 10,10,40,30")?),
                _ => {
                    texts[i - 3] = text;
                    let (new, wrong) = Wishes::read(&texts);
                    if let Some(wrong) = wrong.first() {
                        return Err(wrong.replace(VARIABLES[i - 3], o).into());
                    }
                    match i {
                        3 => wishes.first = new.first,
                        4 => wishes.skip = new.skip,
                        5 => wishes.layers = new.layers,
                        6 => wishes.no_vias = new.no_vias,
                        7 => wishes.ways = new.ways,
                        8 => wishes.via_price = new.via_price,
                        9 => wishes.vias_in_pads = new.vias_in_pads,
                        10 => wishes.gaps_through = new.gaps_through,
                        11 => wishes.widths = new.widths,
                        _ => wishes.no_ground_vias = new.no_ground_vias,
                    }
                }
            }
            continue;
        }
        let mut number = || options.next().and_then(|n| n.parse::<u32>().ok()).ok_or("expected a number");
        match *o {
            "--again" => again = true,
            "--save" => is_saved = true,
            "--no-wishes" => (wishes, notes) = Default::default(),
            "--cores" => cores = NonZeroUsize::new(number()? as usize),
            "--seconds" => seconds = Some(Duration::from_secs(number()?.into())),
            "-o" => out = options.next().ok_or("expected a file after -o")?,
            _ => return Err(format!("unknown option {o}").into()),
        }
    }
    if is_saved {
        save(Path::new(file), &wishes)?;
    }
    if again {
        wishes.before = strip(&mut board)?;
    }
    let start = Instant::now();
    let rules = Rules::load(&board, &Places::new(&board));
    let compute = Compute::new(Choice { cores });
    let (found, is_stopped) = follow(seconds, |watch| route_as_wished(&board, &rules, &wishes, &compute, watch));
    found.copper.add_to(&mut board)?;
    let poured = ecad_fill::refill(board.clone());
    board.edit("Fill zones", |e| poured.store(e))?;
    std::fs::write(out, board.doc.write(Default::default()))?;

    notes.iter().chain(&found.notes).for_each(|n| println!("note: {n}"));
    let open = found.open.len();
    println!(
        "{} of {} connections made, {:.0} mm of track and {} vias{}, in {:.1} s",
        found.wanted as usize - open,
        found.wanted,
        found.copper.length().abs(),
        found.copper.vias.len(),
        if found.ground_vias > 0 { format!(", {} of them between areas of copper", found.ground_vias) } else { String::new() },
        start.elapsed().as_secs_f32(),
    );
    let at = |p: Pt| format!("{:.2}, {:.2}", p.x as f64 / 1e6, p.y as f64 / 1e6);
    for &Open { net, from, to, why } in &found.open {
        let why = match why {
            Why::NoRoom => "no way through what is there",
            Why::Apart(gap) => &format!("no way keeps the {} mm to other nets that the rules ask for", gap as f64 / 1e6),
            Why::Forbidden => "a rule or a wish allows no tracks or vias where it would need them",
            Why::Crowded if is_stopped => "not found in the time",
            Why::Crowded => "no way found next to the other nets",
        };
        println!("  open: {} from {} to {}: {why}", board.nets[net.0 as usize], at(from), at(to));
    }
    let pads = board.footprints.iter().flat_map(|f| f.pads.iter().map(move |p| (p.node, format!("{}.{}", f.reference(), p.number))));
    let pads: Vec<String> = pads.filter(|p| found.copper.vias.iter().any(|v| v.in_pad == Some(p.0))).map(|p| p.1).collect();
    if !pads.is_empty() {
        println!("vias in pads, which the factory has to fill and cap: {}", pads.join(", "));
    }
    println!("wrote {out}");
    if wishes.shape_tracks() && !is_stopped {
        let mut before = Board::open(Path::new(file))?;
        if again {
            strip(&mut before)?;
        }
        let (plain, is_stopped) = follow(seconds, |watch| route_as_wished(&before, &rules, &wishes.without_shapes(), &compute, watch));
        if !is_stopped {
            println!("{}", Sum::of(&found).costs(&Sum::of(&plain)));
        }
    }
    Ok(if open == 0 { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}
