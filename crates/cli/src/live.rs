//! Runs a board as if it lay on the table, and does by the command line what hands would do.

use crate::bench::{hertz, known, seconds, table, volts};
use ecad_bench::{
    Bench, Doing, Drive, Joins, Likeness, Live, Loose, Processor, Screen, Settings, Sort, Told, Touch, Trace,
    Turning, Visit, Wifi, Wireless, Work, amps, programs_near, Lack, Program, three,
};
use ecad_board::{Board, NetId};
use ecad_roles::Roles;
use std::collections::HashMap;
use std::io::Write;
use std::path::Path;
use std::process::ExitCode;
use std::time::{Duration, Instant};

/// How long the board runs at first, and at the end to see what goes on.
const SETTLES: f64 = 0.1;
const LOOKS: f64 = 0.1;
/// How long the network of a board may take to come, in seconds.
const PATIENCE: f64 = 15.0;

struct Names<'a> {
    board: &'a Board,
    roles: &'a Roles,
}

impl Names<'_> {
    fn net(&self, name: &str) -> Result<NetId, String> {
        let is_it = |n: &String| n == name || n.rsplit('/').next() == Some(name);
        let found = self.board.nets.iter().position(is_it);
        found.map(|i| NetId(i as u32)).ok_or_else(|| format!("there is no net {name}"))
    }

    fn part(&self, part: u32) -> String {
        let value = self.board.footprints[part as usize].value();
        format!("{} ({value})", self.roles.parts[part as usize].reference)
    }

    /// `SW1`, or `SW1.3` for the third of several.
    fn hand(&self, live: &Live, name: &str) -> Result<usize, String> {
        let (reference, place) = match name.split_once('.') {
            Some((r, n)) => (r, Some(n.parse().map_err(|_| format!("`{n}` is no number"))?)),
            None => (name, None),
        };
        let found = live.hands().iter().position(|h| match h.part {
            Some(p) => {
                self.roles.parts[p as usize].reference.eq_ignore_ascii_case(reference)
                    && (place.is_none() || h.place == place)
            }
            None => h.net.is_some_and(|n| self.board.nets[n.0 as usize] == *name),
        });
        found.ok_or_else(|| format!("{name} is nothing to press, switch, turn or plug in"))
    }

    /// What a sensor feels, as `U3.temperature` or `U3.temp`.
    fn feel(&self, live: &Live, name: &str) -> Option<usize> {
        let (reference, what) = name.split_once('.')?;
        let bare = |t: &str| t.to_lowercase().replace(|c: char| !c.is_alphanumeric(), "");
        live.feels().iter().position(|(part, feel)| {
            self.roles.parts[*part as usize].reference.eq_ignore_ascii_case(reference)
                && bare(feel.name).starts_with(&bare(what))
        })
    }

    fn pin(&self, p: &Loose) -> (String, String) {
        let pad = self.roles.pad(p.pad);
        let reference = &self.roles.parts[p.pad.part as usize].reference;
        (format!("{reference}.{}", pad.number), pad.function.clone())
    }

    /// `U1.PB0`, `U1.14`, or the net at a pin.
    fn loose(&self, live: &Live, name: &str) -> Result<usize, String> {
        let pins = live.pins();
        let is_it = |p: &Loose| {
            let (by_number, function) = self.pin(p);
            let reference = &self.roles.parts[p.pad.part as usize].reference;
            let is_called = |f: &str| format!("{reference}.{f}").eq_ignore_ascii_case(name);
            // KiCad writes the number behind names that a part has twice, as in `PB0_12`.
            let own = by_number.rsplit('.').next().map(|n| format!("_{n}")).unwrap_or_default();
            let function = function.strip_suffix(&own).unwrap_or(&function);
            by_number.eq_ignore_ascii_case(name) || function.split('/').any(is_called)
        };
        let by_net = || {
            let net = self.net(name).ok()?;
            pins.iter().position(|p| self.roles.pad(p.pad).net == net)
        };
        let found = pins.iter().position(is_it).or_else(by_net);
        found.ok_or_else(|| format!("{name} is no pin that a program would move"))
    }
}

/// `high`, `low`, `free`, `5Hz`, or `1kHz@20` for one that is high for 20 % of the time.
fn told(text: &str) -> Result<Told, String> {
    Ok(match text {
        "high" | "1" => Told::Is(Drive::High),
        "low" | "0" => Told::Is(Drive::Low),
        "free" => Told::Is(Drive::Off),
        _ => {
            let wrong = || format!("`{text}` should be high, low, free, or as 5Hz or 1kHz@20");
            let (rate, high) = text.split_once('@').unwrap_or((text, "50"));
            let rate = rate.strip_suffix("Hz").ok_or_else(wrong)?;
            let hertz = ecad_roles::value::number(rate).ok_or_else(wrong)?;
            Told::Blinks { hertz, high: high.parse::<f64>().map_err(|_| wrong())? / 100.0 }
        }
    })
}

/// What a voltage did: from where to where, and how often a second.
fn moves(times: &[f64], volts: &[f64]) -> (f64, f64, Option<f64>) {
    let least = volts.iter().copied().fold(f64::INFINITY, f64::min);
    let most = volts.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let (up, down) = (least + 0.6 * (most - least), least + 0.4 * (most - least));
    let mut is_high = volts.first().is_some_and(|&v| v > up);
    let mut rises = Vec::new();
    for (&t, &v) in times.iter().zip(volts) {
        if !is_high && v > up {
            is_high = true;
            rises.push(t);
        } else if v < down {
            is_high = false;
        }
    }
    let rate = match rises[..] {
        [first, .., last] => Some((rises.len() - 1) as f64 / (last - first)),
        _ => None,
    };
    (least, most, rate)
}

fn write(file: &str, names: &[&str], trace: &Trace) -> std::io::Result<()> {
    let mut text = "seconds".to_owned();
    names.iter().for_each(|n| text += &format!(",{n}"));
    for (i, t) in trace.times.iter().enumerate() {
        text += &format!("\n{t:e}");
        trace.volts.iter().for_each(|v| text += &format!(",{:.5}", v[i]));
    }
    std::fs::write(file, text + "\n")
}

/// Draws a display with the eight dots that a letter for the blind has.
fn show(screen: &Screen) {
    const DOTS: [[u32; 2]; 4] = [[0x01, 0x08], [0x02, 0x10], [0x04, 0x20], [0x40, 0x80]];
    // What differs from most of it is what it says, also dark letters on a lit ground.
    let mut counts: HashMap<[u8; 3], usize> = HashMap::new();
    screen.dots.iter().for_each(|d| *counts.entry(*d).or_default() += 1);
    let ground =
        counts.into_iter().max_by_key(|(dot, count)| (*count, *dot)).map_or([0; 3], |c| c.0);
    // Large ones are drawn smaller.
    let step = screen.width.div_ceil(160).max(1);
    let is_lit = |x: usize, y: usize| {
        let (x, y) = (x * step, y * step);
        let dot = (x < screen.width).then(|| screen.dots.get(y * screen.width + x)).flatten();
        dot.is_some_and(|d| d.iter().zip(ground).any(|(c, g)| c.abs_diff(g) > 60))
    };
    let (width, height) = (screen.width.div_ceil(step), screen.height.div_ceil(step));
    if !screen.dots.iter().flatten().any(|c| *c > 60) {
        println!("  nothing, it is dark");
        return;
    }
    for y in (0..height).step_by(4) {
        let letter = |x: usize| {
            let own = (0..4).flat_map(|dy| (0..2).map(move |dx| (dx, dy)));
            let bits = own.filter(|(dx, dy)| is_lit(x + dx, y + dy)).map(|(dx, dy)| DOTS[dy][dx]);
            char::from_u32(0x2800 + bits.sum::<u32>()).unwrap_or(' ')
        };
        println!("  {}", (0..width).step_by(2).map(letter).collect::<String>());
    }
}

/// How a chip gets on with Wi-Fi, in words.
fn wireless(names: &Names, live: &Live, w: &Wireless) -> Vec<String> {
    let name = names.part(w.part);
    let mut lines = match &w.does {
        Joins::Not(Some(wanted)) if !live.networks().contains(wanted) => {
            vec![format!("{name} looks for the Wi-Fi network \"{wanted}\", which isn't there")]
        }
        Joins::Not(Some(wanted)) => vec![format!("{name} looks for the Wi-Fi network \"{wanted}\"")],
        Joins::Not(None) => vec![format!("{name} uses Wi-Fi and has joined no network")],
        Joins::Wrong(wifi) => vec![format!("{name} has the wrong password for the Wi-Fi network \"{wifi}\"")],
        Joins::Joined { name: wifi, address, page } => {
            let mut lines = vec![format!("{name} has joined the Wi-Fi network \"{wifi}\"")];
            lines.extend(address.map(|a| format!("Its address is {a}")));
            // Someone who isn't there while it runs can't open it.
            lines.extend(page.map(|p| format!("Its web page is at http://127.0.0.1:{p} while the board runs")));
            lines
        }
    };
    if let Some(own) = &w.own {
        lines.push(format!("{name} opens a Wi-Fi network of its own, \"{}\"", own.name));
        lines.extend(match own.visit {
            Visit::Not => Some("The step join lets this computer join it, and so opens its web page".into()),
            Visit::Never => Some("It only lets in who can do WPA3, and that isn't simulated yet".into()),
            Visit::Wrong => Some("This computer can't join it: its password wasn't found in the program".into()),
            Visit::Comes => None,
            Visit::In { address, page: Some(page) } => Some(format!(
                "This computer has joined it. The board is {address} there, its web page is at http://127.0.0.1:{page} while the board runs"
            )),
            Visit::In { address, page: None } => Some(format!("This computer has joined it. The board is {address} there")),
        });
    }
    lines
}

/// Runs the board at its real pace, for so many seconds or until it is stopped, and tells what happens. So a
/// browser can open its web page.
fn serve(live: &mut Live, names: &Names, time: Option<f64>) -> Result<(), String> {
    /// One look, in seconds.
    const LOOK: f64 = 0.01;
    let (begun, from) = (Instant::now(), live.time());
    println!("The board runs. {}", if time.is_none() { "Stop it with Ctrl+C." } else { "" });
    let mut known: Vec<String> = Vec::new();
    let mut late = 0.0;
    while time.is_none_or(|t| live.time() - from < t) {
        live.run(LOOK)?;
        for p in live.processors() {
            let said = live.said(p.part);
            let mut out = std::io::stdout().lock();
            out.write_all(&said).and_then(|()| out.flush()).map_err(|e| e.to_string())?;
        }
        let states = live.wireless();
        let states: Vec<String> = states.iter().flat_map(|w| wireless(names, live, w)).collect();
        let wants = live.wanted().iter().map(|w| format!("The program wants to reach {w}. Allow it with --internet"));
        let states: Vec<String> = states.into_iter().chain(wants).collect();
        states.iter().filter(|s| !known.contains(s)).for_each(|s| println!("[{s}]"));
        known = states;
        // What was lost isn't made up for.
        let ahead = live.time() - from - begun.elapsed().as_secs_f64() + late;
        if ahead > 0.0 {
            std::thread::sleep(Duration::from_secs_f64(ahead));
        } else {
            late -= ahead;
        }
    }
    Ok(())
}

/// Text with `\n`, `\r`, `\t` and bytes such as `\x03` in it.
fn typed(text: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(k) = rest.find('\\') {
        out.extend(rest[..k].bytes());
        rest = &rest[k + 1..];
        let byte = |from: &str| u8::from_str_radix(from.get(1..3)?, 16).ok();
        let (new, used) = match rest.bytes().next() {
            Some(b'n') => (b'\n', 1),
            Some(b'r') => (b'\r', 1),
            Some(b't') => (b'\t', 1),
            Some(b'\\') => (b'\\', 1),
            Some(b'x') if byte(rest).is_some() => (byte(rest).unwrap_or(0), 3),
            _ => (b'\\', 0),
        };
        out.push(new);
        rest = &rest[used..];
    }
    out.extend(rest.bytes());
    out
}

/// Does one thing after the other.
fn act(live: &mut Live, names: &Names, steps: &[&str]) -> Result<(), String> {
    let mut steps = steps;
    loop {
        steps = match steps {
            ["press" | "on" | "plug", name, rest @ ..] => {
                live.set(names.hand(live, name)?, 1.0);
                rest
            }
            ["release" | "off" | "pull", name, rest @ ..] => {
                live.set(names.hand(live, name)?, 0.0);
                rest
            }
            ["say", text, rest @ ..] => {
                let text = typed(text);
                let all = live.processors();
                let [p] = &all[..] else {
                    return Err("only a board with one processor can be told something".into());
                };
                live.say(p.part, &text);
                rest
            }
            ["wait", time, rest @ ..] => {
                let time = ecad_roles::value::number(time).ok_or("wait for how many seconds?")?;
                live.run(time)?;
                rest
            }
            ["join", rest @ ..] => {
                let from = live.time();
                let opens = |w: &Wireless| w.own.is_some().then_some(w.part);
                let part = loop {
                    if let Some(part) = live.wireless().iter().find_map(opens) {
                        break part;
                    }
                    if live.time() - from > PATIENCE {
                        return Err("the board opens no Wi-Fi network that one could join".into());
                    }
                    live.run(LOOKS)?;
                };
                live.visit(Some(part));
                rest
            }
            ["serve", rest @ ..] => {
                let time = rest.first().and_then(|t| ecad_roles::value::number(t));
                serve(live, names, time)?;
                if time.is_some() { &rest[1..] } else { rest }
            }
            ["set", what, rest @ ..] => {
                let (name, value) = what.split_once('=').ok_or("set needs NAME=VALUE")?;
                match names.loose(live, name) {
                    Ok(pin) => live.tell(pin, told(value)?),
                    Err(_) if names.feel(live, name).is_some() => {
                        let felt = value.parse().ok().or_else(|| ecad_roles::value::number(value));
                        let felt = felt.ok_or_else(|| format!("`{value}` is no number"))?;
                        live.feel(names.feel(live, name).unwrap_or(0), felt);
                    }
                    Err(no_pin) => {
                        let hand =
                            names.hand(live, name).map_err(|e| format!("{no_pin}, and {e}"))?;
                        let value =
                            value.parse().map_err(|_| format!("`{value}` is not from 0 to 1"))?;
                        live.set(hand, value);
                    }
                }
                rest
            }
            [] => return Ok(()),
            [other, ..] => return Err(format!("unknown or incomplete: {other}")),
        }
    }
}

/// Opens a program. One in Python gets MicroPython from its site, once.
fn opened(path: &Path, chip: &str) -> Result<Program, String> {
    let lack = match Program::open(path, chip) {
        Err(Lack::Python(python)) => {
            println!("Loading MicroPython {} from {}", python.version, python.address);
            python.fetch().map_err(|e| e.to_string())?;
            Program::open(path, chip)
        }
        other => other,
    };
    lack.map_err(|e| match e {
        Lack::Python(_) => "MicroPython could not be kept on this computer.".into(),
        Lack::Other(why) => why,
    })
}

/// Gives the processors their programs: those that were named, or the newest one near the board.
fn load(live: &mut Live, names: &Names, file: &str, named: &[&str]) -> Result<(), String> {
    let all = live.processors();
    let from = |p: &Processor, path: &Path, live: &mut Live| {
        let result = opened(path, p.name).and_then(|f| live.begin(p.part, &f));
        result.map_err(|e| format!("{}: {e}", path.display()))?;
        println!("{} runs {}", names.part(p.part), path.display());
        Ok::<(), String>(())
    };
    for name in named {
        let (part, path) = match name.split_once('=') {
            Some((part, path)) => (Some(part), path),
            None => (None, *name),
        };
        let is_it = |p: &&Processor| {
            let own = &names.roles.parts[p.part as usize].reference;
            part.is_none_or(|n| own.eq_ignore_ascii_case(n))
        };
        let p = all.iter().find(is_it);
        let none = "there is no processor on the board whose program can be run here";
        from(p.ok_or(none)?, Path::new(path), live)?;
    }
    if let ([], [p]) = (named, &all[..]) {
        let folder = Path::new(file).parent().unwrap_or(Path::new(""));
        for path in programs_near(folder) {
            if from(p, &path, live).is_ok() {
                break;
            }
        }
    }
    Ok(())
}

/// A row for a motor.
fn turning(names: &Names, m: &Turning) -> Vec<String> {
    let sort = match m.sort {
        Sort::Plain => "motor",
        Sort::Fan => "fan",
        Sort::Stepper => "stepper",
        Sort::Phases => "three phases",
        Sort::Servo => "servo",
    };
    let does = match m.sort {
        Sort::Servo => format!("at {:.0}°", 360.0 * m.turns),
        _ if m.is_stuck => "stands still, its load is too much".to_owned(),
        _ if m.speed == 0.0 || m.speed.abs() < 0.05 => "stands still".to_owned(),
        _ => {
            let way = if m.speed < 0.0 { " backwards" } else { "" };
            format!("{} turns a minute{way}", three(m.speed.abs()))
        }
    };
    let gone = if m.sort == Sort::Servo { String::new() } else { format!("{:.2} turns so far", m.turns) };
    let lost = if m.lost > 0 { format!("{} steps lost", m.lost) } else { String::new() };
    vec![names.part(m.part), sort.to_owned(), does, amps(m.amps), gone, lost]
}

/// Says how near to the real ones the chips are, the least real last.
fn likeness(live: &Live, names: &Names) {
    let marks = live.marks();
    for (like, words) in [
        (Likeness::Program, "Run their real program"),
        (Likeness::Sheet, "Work by their data sheet, compared with it"),
        (Likeness::Typical, "Work by their data sheet, with typical values that nobody has checked"),
        (Likeness::Near, "Approximated"),
        (Likeness::Not, "Not simulated"),
    ] {
        let own = marks.iter().filter(|m| m.like == like);
        let rows: Vec<_> = own.map(|m| vec![names.part(m.part), m.says.clone()]).collect();
        if !rows.is_empty() {
            println!("\n{words}");
            table(&rows);
        }
    }
}

pub fn run(file: &str, words: &[&str]) -> crate::Outcome {
    let (variant, words) = crate::variants::taken(words)?;
    let mut steps: Vec<&str> = Vec::new();
    let (mut watched, mut out, mut only_netlist) = (Vec::new(), None, false);
    let mut programs = Vec::new();
    let mut wifi = Wifi::default();
    let mut words = &words[..];
    loop {
        words = match words {
            ["--watch", nets, rest @ ..] => {
                watched.extend(nets.split(','));
                rest
            }
            ["--program", file, rest @ ..] => {
                programs.push(*file);
                rest
            }
            ["--wifi", name, rest @ ..] => {
                wifi.name = Some((*name).to_owned());
                rest
            }
            ["--password", text, rest @ ..] => {
                wifi.password = Some((*text).to_owned());
                rest
            }
            ["--internet", rest @ ..] => {
                wifi.has_internet = true;
                rest
            }
            ["--table", file, rest @ ..] => {
                out = Some(*file);
                rest
            }
            ["--netlist", rest @ ..] => {
                only_netlist = true;
                rest
            }
            [step, rest @ ..] => {
                steps.push(step);
                rest
            }
            [] => break,
        }
    }
    let board = crate::variants::board(Path::new(file), variant)?;
    let (roles, intent) = known(file, &board);
    let bench = Bench::new(&board, &roles, &intent, &Settings::default());
    let (rest, most) = (bench.run(Work::Normal)?, bench.run(Work::Most)?);
    let story = bench.story(&rest, &most).ok();
    if only_netlist {
        print!("{}", bench.live_as_spice(&rest, &most, story.as_ref()));
        return Ok(ExitCode::SUCCESS);
    }
    let names = Names { board: &board, roles: &roles };
    let mut live = bench.live(&rest, &most, story.as_ref())?;
    live.set_wifi(wifi);
    load(&mut live, &names, file, &programs)?;
    let start = Instant::now();
    live.run(SETTLES)?;
    let nets = watched.iter().map(|n| names.net(n)).collect::<Result<Vec<_>, _>>()?;
    if !nets.is_empty() {
        live.watch(&nets);
    }
    act(&mut live, &names, &steps)?;
    // What a table holds starts with the first step.
    let mut seen = live.seen();
    // What only one pad has leads nowhere.
    let leads = |n: NetId| roles.nets[n.0 as usize].pads.len() > 1;
    let all = (0..board.nets.len() as u32).map(NetId);
    let all: Vec<NetId> = all.filter(|&n| leads(n) && live.volts(n).is_some()).collect();
    let shown = if nets.is_empty() { &all } else { &nets };
    live.watch(shown);
    live.run(LOOKS)?;
    let last = live.seen();
    let took = start.elapsed().as_secs_f64();

    let supplies = bench.supplies(&rest);
    println!("After {}", seconds(live.time()));
    let mut rows = Vec::new();
    for (net, v) in shown.iter().zip(&last.volts) {
        let (least, most, rate) = moves(&last.times, v);
        let is_moving = most - least > 0.05;
        if nets.is_empty() && !is_moving && !supplies.iter().any(|s| s.net == *net) {
            continue;
        }
        let name = board.nets[net.0 as usize].clone();
        rows.push(match (is_moving, rate) {
            (false, _) => vec![name, volts(v.last().copied().unwrap_or(0.0))],
            (true, None) => vec![name, format!("{} to {}", volts(least), volts(most))],
            (true, Some(rate)) => {
                let rate = if rate < 1000.0 { format!("{} Hz", three(rate)) } else { hertz(rate) };
                vec![name, format!("{} to {}", volts(least), volts(most)), rate]
            }
        });
    }
    table(&rows);
    if !live.lights().is_empty() {
        println!("\nLights");
        let rows = live.lights().iter().map(|l| vec![names.part(l.part), amps(l.amps)]);
        table(&rows.collect::<Vec<_>>());
    }
    if !live.motors().is_empty() {
        println!("\nMotors");
        let rows = live.motors().into_iter().map(|m| turning(&names, &m));
        table(&rows.collect::<Vec<_>>());
    }
    println!("\nTo press, switch, turn or plug in");
    let rows = live.hands().into_iter().map(|h| {
        let name = match (h.part, h.net) {
            (Some(p), _) => names.part(p),
            (None, Some(n)) => board.nets[n.0 as usize].clone(),
            _ => String::new(),
        };
        let place = h.place.map_or(String::new(), |n| format!("number {n}"));
        let state = match (h.touch, h.value >= 0.5) {
            (Touch::Button, true) => "pressed".to_owned(),
            (Touch::Button, false) => "not pressed".to_owned(),
            (Touch::Switch, true) => "closed".to_owned(),
            (Touch::Switch, false) => "open".to_owned(),
            (Touch::Choice, true) => "on the second side".to_owned(),
            (Touch::Choice, false) => "on the first side".to_owned(),
            (Touch::Knob, _) => format!("turned to {} %", three(100.0 * h.value)),
            (Touch::Plug, true) => "plugged in".to_owned(),
            (Touch::Plug, false) => "pulled out".to_owned(),
        };
        vec![name, state, place]
    });
    table(&rows.collect::<Vec<_>>());
    if !live.feels().is_empty() {
        println!("\nWhat sensors feel and motors are made for, to change with set PART.NAME=VALUE");
        let rows = live.feels().into_iter().map(|(part, f)| {
            let range = format!("from {} to {}", f.least, f.most);
            vec![names.part(part), f.name.to_owned(), format!("{} {}", three(f.value), f.unit), range]
        });
        table(&rows.collect::<Vec<_>>());
    }
    for (parts, address) in live.clashes() {
        let parts: Vec<_> = parts.iter().map(|p| names.part(*p)).collect();
        println!(
            "\nMistake: {} all answer to address {address:#04x} on the same bus",
            parts.join(", ")
        );
    }
    for (part, says) in live.warnings() {
        println!("\nMistake: {} {says}", names.part(part));
    }
    for (part, screen) in live.screens() {
        println!("\n{} shows", names.part(part));
        show(&screen.upright());
    }
    for p in live.processors() {
        let does = match p.does {
            Doing::Nothing => "has no program. Name one with --program FILE".to_owned(),
            Doing::Held => "is held in reset, or has too little supply".to_owned(),
            Doing::Learns(done) => format!("gets its Python files, {done} % are there"),
            Doing::Runs => format!("runs its program at {}", hertz(p.hertz)),
            Doing::Sleeps => "sleeps until something wakes it".to_owned(),
            Doing::Other => "waits for a program over its serial port, as BOOT0 is high".to_owned(),
            Doing::Waits => "waits for a new program, as GPIO9 was low when it started".to_owned(),
            Doing::Lost(why) => format!("failed: {why}"),
        };
        println!("\n{} {does}", names.part(p.part));
        let said = live.said(p.part);
        if !said.is_empty() {
            println!("It said:");
            for line in String::from_utf8_lossy(&said).lines() {
                println!("  {line}");
            }
        }
    }
    for w in live.wireless() {
        println!("\n{}", wireless(&names, &live, &w).join("\n"));
    }
    if !live.wanted().is_empty() {
        println!("\nThe program wanted to reach these, and may only with --internet:");
        live.wanted().iter().for_each(|w| println!("  {w}"));
    }
    if !live.pins().is_empty() {
        println!("\nPins that a program would move");
        let rows = live.pins().into_iter().map(|p| {
            let (name, function) = names.pin(&p);
            let state = match p.told {
                Told::Is(Drive::High) => "high".to_owned(),
                Told::Is(Drive::Low) => "low".to_owned(),
                Told::Is(Drive::Off) => "free".to_owned(),
                Told::Blinks { hertz: h, high } => {
                    format!("{} Hz, high for {} %", three(h), three(100.0 * high))
                }
            };
            vec![name, function, board.nets[roles.pad(p.pad).net.0 as usize].clone(), state]
        });
        table(&rows.collect::<Vec<_>>());
    }
    likeness(&live, &names);
    println!(
        "\n{} of the board took {}, in {} rounds.",
        seconds(live.time()),
        seconds(took),
        live.rounds()
    );
    if let Some(file) = out {
        if nets.is_empty() {
            return Err("--table needs --watch NET,NET".into());
        }
        seen.times.extend(&last.times);
        seen.volts.iter_mut().zip(&last.volts).for_each(|(a, b)| a.extend(b));
        write(file, &watched, &seen)?;
    }
    Ok(ExitCode::SUCCESS)
}
