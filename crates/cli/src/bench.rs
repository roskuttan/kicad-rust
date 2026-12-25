use ecad_bench::{Bench, Grade, Mostly, Reached, Settings, State, Switched, Way, Work, amps, three};
use ecad_board::{Board, Layer, NetId};
use ecad_heat::Body;
use ecad_intent::Intent;
use ecad_roles::{Drawn, Pins, Roles};
use ecad_rules::{NoShapes, Rules};
use ecad_schematic::Design;
use std::collections::BTreeMap;
use std::path::Path;
use std::process::ExitCode;

/// What to do, from the command line.
#[derive(Default)]
struct Options<'a> {
    supplies: Vec<(&'a str, f64)>,
    loads: Vec<(&'a str, f64)>,
    around: Option<f64>,
    wind: f64,
    picture: Option<&'a str>,
    only_netlist: bool,
    all: bool,
}

/// Takes `+3V3=1.2` or `U1=80m` apart.
fn pair(text: &str) -> Result<(&str, f64), String> {
    let wrong = || format!("`{text}` should look like NAME=NUMBER");
    let (name, value) = text.rsplit_once('=').ok_or_else(wrong)?;
    let value = value.trim_end_matches(['V', 'A', 'v', 'a']);
    let sign = if value.starts_with('-') { -1.0 } else { 1.0 };
    let value = ecad_roles::value::number(value.trim_start_matches(['-', '+'])).ok_or_else(wrong)?;
    Ok((name, sign * value))
}

impl<'a> Options<'a> {
    fn read(mut options: &[&'a str]) -> Result<Options<'a>, String> {
        let mut out = Options::default();
        loop {
            options = match options {
                ["--supply", supply, rest @ ..] => {
                    out.supplies.push(pair(supply)?);
                    rest
                }
                ["--load", load, rest @ ..] => {
                    out.loads.push(pair(load)?);
                    rest
                }
                ["--around", celsius, rest @ ..] => {
                    let number = celsius.parse().map_err(|_| format!("`{celsius}` is no number"))?;
                    out.around = Some(number);
                    rest
                }
                ["--wind", speed, rest @ ..] => {
                    out.wind = speed.parse().map_err(|_| format!("`{speed}` is no number"))?;
                    rest
                }
                ["--picture", file, rest @ ..] => {
                    out.picture = Some(file);
                    rest
                }
                ["--netlist", rest @ ..] => {
                    out.only_netlist = true;
                    rest
                }
                ["--all", rest @ ..] => {
                    out.all = true;
                    rest
                }
                [] => return Ok(out),
                [other, ..] => return Err(format!("unknown or incomplete option {other} for a board")),
            };
        }
    }

    fn settings(&self, board: &Board, roles: &Roles) -> Result<Settings, String> {
        let net = |name: &str| {
            let is_it = |n: &String| n == name || n.rsplit('/').next() == Some(name);
            board.nets.iter().position(is_it).map(|i| NetId(i as u32))
        };
        let part = |name: &str| roles.parts.iter().position(|p| p.reference.eq_ignore_ascii_case(name));
        let mut out = Settings::default();
        for &(name, volts) in &self.supplies {
            out.volts.push((net(name).ok_or_else(|| format!("there is no net {name}"))?, volts));
        }
        for &(name, amps) in &self.loads {
            match (net(name), part(name)) {
                (Some(net), _) => out.loads.push((net, amps)),
                (_, Some(part)) => out.parts.push((part as u32, amps)),
                _ => return Err(format!("there is no net or part {name}")),
            }
        }
        out.around = self.around.unwrap_or(out.around);
        out.wind = self.wind;
        Ok(out)
    }
}

/// Lines of a table, with every column as wide as it has to be.
fn table(rows: &[Vec<String>]) {
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    let width = |c: usize| rows.iter().filter_map(|r| r.get(c)).map(|t| t.chars().count()).max().unwrap_or(0);
    let widths: Vec<usize> = (0..columns).map(width).collect();
    for row in rows {
        let cells: Vec<String> = row.iter().zip(&widths).map(|(t, &w)| format!("{t:<w$}")).collect();
        println!("  {}", cells.join("  ").trim_end());
    }
}

fn watts(watts: f64) -> String {
    amps(watts).replace('A', "W")
}

fn volts(volts: f64) -> String {
    amps(volts).replace('A', "V")
}

/// Fills the areas of a board if a net has some of which none ever was.
fn filled(mut board: Board) -> Result<Board, Box<dyn std::error::Error>> {
    let mut has_copper: BTreeMap<u32, bool> = BTreeMap::new();
    let is_area = |z: &&ecad_board::Zone| z.keepout.is_none() && z.layers.iter().any(Layer::is_copper);
    for z in board.zones.iter().filter(is_area).filter(|z| z.net != NetId::NONE) {
        *has_copper.entry(z.net.0).or_default() |= !z.fills.is_empty();
    }
    if has_copper.values().any(|has| !has) {
        let new = ecad_fill::refill(board.clone());
        board.edit("Fill zones", |e| new.store(e))?;
    }
    Ok(board)
}

/// Powers a board up and tells what happens.
pub fn run(file: &str, options: &[&str]) -> crate::Outcome {
    let (variant, options) = crate::variants::taken(options)?;
    let options = Options::read(&options)?;
    let mut board = crate::variants::board(Path::new(file), variant)?;
    if !options.only_netlist {
        board = filled(board)?;
    }
    // Files that other programs write often have no names of pins.
    let pins = if board.footprints.iter().any(|f| Pins::are_missing(&board, f)) {
        let schematic = Path::new(file).with_extension("kicad_sch");
        let design = schematic.exists().then(|| Design::load(&schematic).ok()).flatten();
        ecad_bench::pins(&board, design.as_ref())
    } else {
        Pins::default()
    };
    let roles = Roles::with_pins(&board, &Drawn::default(), &pins);
    let rules = Rules::load(&board, &NoShapes);
    let intent = Intent::of(&board, &roles, &rules);
    let bench = Bench::new(&board, &roles, &intent, &options.settings(&board, &roles)?);
    if options.only_netlist {
        print!("{}", bench.to_spice(Work::Normal));
        return Ok(ExitCode::SUCCESS);
    }
    if bench.inputs.is_empty() {
        return Err("no supply was found on this board, so there is nothing to power up".into());
    }
    let mut copper = bench.copper();
    let (mut normal, _) = bench.run_in_copper(&mut copper, Work::Normal)?;
    let body = Body::new(&board).ok_or("this board has no size")?;
    let (most, losses, warmth) = bench.run_warm(&mut copper, &body, Work::Most)?;
    bench.warm(&body, &mut normal, None);
    let mut charging = bench.charging()?;
    if let Some(state) = &mut charging {
        bench.warm(&body, state, None);
    }
    let net = |n: NetId| board.nets[n.0 as usize].as_str();
    let part = |p: u32| {
        let value = board.footprints[p as usize].value();
        format!("{} ({value})", roles.parts[p as usize].reference)
    };

    println!("Powered by");
    let rows = bench.inputs.iter().filter(|i| options.all || most.amps[i.element][0].abs() > 1e-5);
    let rows: Vec<Vec<String>> = rows.map(|i| {
        let from = i.part.map_or("nothing found that feeds it".to_owned(), part);
        let guess = if i.is_guess { " (a guess)" } else { "" };
        let at = |s: &State| amps(-s.amps[i.element][0]);
        vec![
            net(i.net).to_owned(),
            format!("{} V{guess}", three(i.volts)),
            at(&normal),
            format!("at most {}", at(&most)),
            from,
        ]
    }).collect();
    table(&rows);

    println!("\nSupplies");
    let at_most = bench.supplies(&most);
    let mut rows = Vec::new();
    for s in bench.supplies(&normal) {
        let most = at_most.iter().find(|o| o.net == s.net).map_or(0.0, |o| o.amps.max(s.amps));
        if !options.all && most < 1e-5 {
            continue;
        }
        let mut from: Vec<&str> = Vec::new();
        for &e in &s.from {
            let name = roles.parts.get(bench.elements[e].part as usize).map(|p| p.reference.as_str());
            from.extend(name.filter(|n| !from.contains(n)));
        }
        from.truncate(3);
        rows.push(vec![
            net(s.net).to_owned(),
            format!("{} V", three(s.volts)),
            amps(s.amps),
            format!("at most {}", amps(most)),
            if from.is_empty() { String::new() } else { format!("from {}", from.join(", ")) },
        ]);
    }
    table(&rows);

    let is_shown = |w: &&Way| options.all || w.to.first().is_some_and(|r| r.volts.abs() >= 1e-3);
    let ways: Vec<&Way> = losses.ways.iter().filter(is_shown).collect();
    if !ways.is_empty() {
        println!("\nLost in the copper, at most");
        let says = |r: &Reached| format!("{} at {}", volts(r.volts.abs()), roles.parts[r.part as usize].reference);
        let rows: Vec<Vec<String>> = ways.iter().take(if options.all { ways.len() } else { 8 }).map(|w| {
            let mostly = match w.mostly {
                Mostly::Tracks { layer, width } => format!("tracks of {} mm on {}", three(width), layer.name()),
                Mostly::Vias => "vias".to_owned(),
                Mostly::Areas => "areas".to_owned(),
            };
            vec![
                net(w.net).to_owned(),
                w.to.first().map_or(String::new(), says),
                format!("{} from {}", amps(w.amps), roles.parts[w.from as usize].reference),
                watts(w.watts),
                format!("mostly in {mostly}"),
            ]
        }).collect();
        table(&rows);
    }
    let around = bench.air().celsius;
    let air = if options.wind > 0.0 { format!("wind of {} m/s", three(options.wind)) } else { "still air".into() };
    println!("\nWarmest parts, in {air} at {} °C", three(around));
    // Chargers only work while they charge.
    let hardest = |p: u32| {
        let charging = charging.as_ref().filter(|s| s.watts[p as usize] > most.watts[p as usize]);
        charging.unwrap_or(&most)
    };
    // Others are only as warm as these make them.
    let warm = (0..roles.parts.len() as u32).filter(|&p| hardest(p).watts[p as usize] > 1e-3);
    let mut hot: Vec<(f64, u32)> = warm.map(|p| (bench.celsius(hardest(p), p), p)).collect();
    hot.sort_by(|a, b| b.0.total_cmp(&a.0));
    let shown = if options.all { hot.len() } else { 8 };
    let rows: Vec<Vec<String>> = hot.iter().take(shown).map(|&(celsius, p)| {
        vec![
            part(p),
            watts(normal.watts[p as usize]),
            format!("at most {}", watts(hardest(p).watts[p as usize])),
            format!("up to about {celsius:.0} °C"),
        ]
    }).collect();
    table(&rows);
    let warmest = [Layer::F_CU, Layer::B_CU].map(|l| warmth.warmest(&body, l).map(|w| (w, l)));
    if let Some(((at, celsius), layer)) = warmest.into_iter().flatten().max_by(|a, b| a.0.1.total_cmp(&b.0.1)) {
        let mm = |v: i32| three(f64::from(v) * 1e-6);
        println!(
            "  The board itself gets up to {celsius:.0} °C, at {}, {} on {}, from {} in all.",
            mm(at.x), mm(at.y), layer.name(), watts(warmth.watts)
        );
    }
    if let Some(file) = options.picture {
        let picture = warmth.picture(&body, around, 1800);
        let png = crate::draw::png(&picture.dots, picture.width as u32, picture.height as u32)?;
        std::fs::write(file, png)?;
        println!("  {file} shows how warm it gets where.");
    }

    let mut notes = bench.notes(&normal, &most, charging.as_ref());
    notes.extend(bench.copper_notes(&most, &losses));
    notes.extend(bench.warm_note(&most, &body, &warmth));
    if !notes.is_empty() {
        println!("\nLook at");
        for i in bench.inputs.iter().filter(|i| i.is_guess && most.amps[i.element][0].abs() > 1e-5) {
            println!(
                "  The {} V of {} are a guess, and what follows can depend on it. Set it with --supply {}=VOLTS.",
                three(i.volts), net(i.net), net(i.net)
            );
        }
        notes.iter().for_each(|n| println!("  {}", n.text));
    }

    let of = |grade: Grade| -> Vec<u32> {
        (0..bench.parts.len() as u32).filter(|&p| bench.parts[p as usize].grade == grade).collect()
    };
    let list = |parts: &[u32]| {
        let says = |&p: &u32| vec![part(p), bench.parts[p as usize].says.clone()];
        table(&parts.iter().map(says).collect::<Vec<_>>());
    };
    let (known, guessed, out) = (of(Grade::Known), of(Grade::Guess), of(Grade::Out));
    println!(
        "\nModels of parts: {} by their value, {} as is common for their family, {} guessed, {} left out.",
        of(Grade::Value).len(), known.len(), guessed.len(), out.len()
    );
    if options.all {
        println!("\nCommon for the family");
        list(&known);
        println!("\nGuessed");
        list(&guessed);
    }
    if !out.is_empty() {
        println!("Left out");
        list(&out);
    }
    if !bench.switched.is_empty() {
        println!("Taken as on, though a chip on the board decides");
        let says = |s: &Switched| vec![net(s.net).to_owned(), format!("by {}, which {} turns on", part(s.part), part(s.by))];
        table(&bench.switched.iter().map(says).collect::<Vec<_>>());
    }
    let programs: Vec<&str> =
        bench.programs().into_iter().map(|p| roles.parts[p as usize].reference.as_str()).collect();
    if !programs.is_empty() {
        println!("Programs are not simulated, so these only take their current: {}", programs.join(", "));
    }
    if !options.all {
        println!("--all lists every part. --supply NAME=VOLTS and --load NAME=AMPS replace a guess.");
    }
    Ok(ExitCode::SUCCESS)
}
