use ecad_advice::Advisor;
use ecad_antenna::{Antenna, Band, Case, Found, Model, Options, Seen, coils, find};
use ecad_board::{Board, NetId};
use ecad_noise::limits;
use ecad_roles::PadRef;
use ecad_rules::Rules;
use ecad_shape::Places;
use ecad_sim::Complex;
use ecad_vna::{Curve, Load, Part, Radio, as_measured, picture, radio, ringing, way};
use ecad_wave::dense::Square;
use ecad_wave::touchstone::ports_by_name;
use ecad_wave::Touchstone;
use std::error::Error;
use std::path::Path;
use std::process::ExitCode;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[derive(Clone, Default)]
struct Wanted<'a> {
    places: Vec<&'a str>,
    band: Option<[f64; 2]>,
    to: Option<&'a str>,
    over: Option<&'a str>,
    picture: Option<&'a str>,
    antenna: Option<&'a str>,
    case: Option<f64>,
    step: Option<f64>,
    tolerances: bool,
    harmonics: bool,
    /// Inside the chip of a coil, in farads.
    chip: Option<f64>,
}

/// How far the calculated frequency of an antenna was off from published, measured ones.
const OFF: &str = "0.4 to 5 %, and 12 % on a board only 0.4 mm thick";

/// `ecad vna BOARD [FROM [TO]] ...`
pub fn run(path: &str, options: &[&str]) -> crate::Outcome {
    let mut wanted = Wanted::default();
    let mut options = options.iter();
    while let Some(&o) = options.next() {
        let mut next = |what: &str| options.next().copied().ok_or(format!("{o} needs {what}"));
        let number = |v: &str| v.parse::<f64>().ok().filter(|v| *v > 0.0).ok_or(format!("{o} needs a number"));
        match o {
            "--band" => {
                let text = next("two frequencies in MHz, such as 2400-2483.5")?;
                let ends = text.split_once('-').and_then(|(a, b)| Some([a.parse::<f64>().ok()?, b.parse::<f64>().ok()?]));
                let ends = ends.filter(|e| e[0] > 0.0 && e[1] > e[0]).ok_or("--band needs two frequencies in MHz, such as 2400-2483.5")?;
                wanted.band = Some(ends.map(|v| v * 1e6));
            }
            "--to" => wanted.to = Some(next("a file")?),
            "--over" => wanted.over = Some(next("a file")?),
            "--antenna" => wanted.antenna = Some(next("a file")?),
            "--picture" => wanted.picture = Some(next("a file")?),
            "--case" => wanted.case = Some(number(next("a distance in mm")?)?),
            "--step" => wanted.step = Some(number(next("a length in mm")?)?),
            "--chip" => wanted.chip = Some(number(next("the capacitor inside the chip in pF")?)? * 1e-12),
            "--tolerances" => wanted.tolerances = true,
            "--harmonics" => wanted.harmonics = true,
            _ if o.starts_with("--") => return Err(format!("unknown option {o}").into()),
            _ => wanted.places.push(o),
        }
    }
    let board = Board::open(Path::new(path))?;
    let rules = Rules::load(&board, &Places::new(&board));
    let advisor = Advisor::new(&board, &rules);
    let over = wanted.over.map(read).transpose()?;
    match wanted.places[..] {
        [] => antennas(&advisor, &board, &wanted, over.as_ref()),
        [one] if !one.contains('.') => antennas(&advisor, &board, &wanted, over.as_ref()),
        [from] => between(&advisor, &board, [from, ""], &wanted, over.as_ref()),
        [from, to] => between(&advisor, &board, [from, to], &wanted, over.as_ref()),
        _ => Err("an analyzer has two ends: give one or two pads, such as U1.21 J3.1".into()),
    }
}

fn read(path: &str) -> Result<Touchstone> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    Ok(Touchstone::read(&text, ports_by_name(path)).map_err(|e| format!("{path}: {e}"))?)
}

fn pad(board: &Board, name: &str) -> Result<PadRef> {
    let (part, number) = name.rsplit_once('.').ok_or(format!("{name} is no pad; write it as U1.21"))?;
    let i = board.footprints.iter().position(|f| f.reference().eq_ignore_ascii_case(part));
    let i = i.ok_or(format!("there is no part {part}"))?;
    let k = board.footprints[i].pads.iter().position(|p| p.number.eq_ignore_ascii_case(number));
    let k = k.ok_or(format!("{part} has no pad {number}"))?;
    Ok(PadRef { part: i as u32, pad: k as u32 })
}

fn decibels(v: Complex) -> f64 {
    20.0 * v.magnitude().max(1e-6).log10()
}

fn ohms(z: Complex) -> String {
    let sign = if z.im < 0.0 { '-' } else { '+' };
    format!("{:.0} {sign} j{:.0} ohms", z.re, z.im.abs())
}

fn between(
    advisor: &Advisor,
    board: &Board,
    ends: [&str; 2],
    wanted: &Wanted,
    over: Option<&Touchstone>,
) -> crate::Outcome {
    let from = pad(board, ends[0])?;
    let to = if ends[1].is_empty() { None } else { Some(pad(board, ends[1])?) };
    let [low, high] = wanted.band.unwrap_or([10e6, 10e9]);
    const COUNT: usize = 401;
    let mut hertz: Vec<f64> = (0..COUNT).map(|i| low + (high - low) * i as f64 / (COUNT - 1) as f64).collect();
    if wanted.band.is_none() && let Some(m) = over {
        hertz.clone_from(&m.hertz);
    }
    let seen = way(advisor, board, from, to, &hertz)?;
    let ports = if seen.is_pair { "between the two lines of the pair, 100 ohms" } else { "50 ohms" };
    let name = if to.is_some() { format!("{} to {}", ends[0], ends[1]) } else { ends[0].to_owned() };
    println!("{name}, {ports}");
    println!("  {:>9}  {:>8}  {:>8}", "GHz", "S11 dB", "S21 dB");
    for i in (0..hertz.len()).step_by((hertz.len() / 10).max(1)) {
        let s = &seen.seen.values[i];
        let through = to.map_or(String::new(), |_| format!("{:8.2}", decibels(s.at(1, 0))));
        println!("  {:9.3}  {:8.1}  {through}", hertz[i] / 1e9, decibels(s.at(0, 0)));
    }
    if seen.unknown > 0.0 {
        println!("  {:.1} mm of it have no plane and are only about right", seen.unknown);
    }
    let back: Vec<Complex> = seen.seen.values.iter().map(|s| s.at(0, 0)).collect();
    if let Some(m) = over {
        compare(&seen.seen, m);
    }
    save(&name, &seen.seen, &back, None, None, wanted, over)?;
    Ok(ExitCode::SUCCESS)
}

/// How far a measurement and the calculation are apart, for all that both have.
fn compare(seen: &Touchstone, measured: &Touchstone) {
    let n = seen.ports().min(measured.ports());
    let (low, high) = (seen.hertz[0], seen.hertz[seen.hertz.len() - 1]);
    let at: Vec<f64> = measured.hertz.iter().copied().filter(|f| (low..=high).contains(f)).collect();
    if at.is_empty() {
        println!("  The measured file has none of these frequencies");
        return;
    }
    for (i, j) in (0..n).flat_map(|i| (0..n).map(move |j| (i, j))).filter(|(i, j)| i >= j) {
        let mut sum = 0.0;
        for &f in &at {
            if let (Some(a), Some(b)) = (seen.at(f), measured.at(f)) {
                sum += (a.at(i, j) - b.at(i, j)).magnitude().powi(2);
            }
        }
        let off = (sum / at.len() as f64).sqrt();
        println!("  Measured and calculated S{}{} are {:.1} % of the whole wave apart", i + 1, j + 1, off * 100.0);
    }
    let lowest = |t: &Touchstone| {
        let all = at.iter().filter_map(|&f| Some((f, t.at(f)?.at(0, 0).magnitude())));
        all.min_by(|a, b| a.1.total_cmp(&b.1))
    };
    if let (Some(a), Some(b)) = (lowest(seen), lowest(measured))
        && b.1 < 0.5
    {
        println!("  Best match: calculated at {:.3} GHz, measured at {:.3} GHz ({:+.1} %)", a.0 / 1e9, b.0 / 1e9, (a.0 / b.0 - 1.0) * 100.0);
    }
}

fn save(
    title: &str,
    seen: &Touchstone,
    back: &[Complex],
    better: Option<(&[f64], &[Complex])>,
    band: Option<[f64; 2]>,
    wanted: &Wanted,
    over: Option<&Touchstone>,
) -> Result<()> {
    if let Some(path) = wanted.to {
        std::fs::write(path, seen.write(&[title, "Calculated by ecad vna, not measured"]))?;
        println!("  Wrote {path}");
    }
    if let Some(path) = wanted.picture {
        let mut curves = vec![Curve { name: "calculated", hertz: &seen.hertz, back }];
        if let Some((hertz, back)) = better {
            curves.push(Curve { name: "with matching parts", hertz, back });
        }
        let measured: Vec<Complex> = over.map(|m| m.values.iter().map(|s| s.at(0, 0)).collect()).unwrap_or_default();
        if let Some(m) = over {
            curves.push(Curve { name: "measured", hertz: &m.hertz, back: &measured });
        }
        std::fs::write(path, picture(title, &curves, band))?;
        println!("  Drew {path}");
    }
    Ok(())
}

fn antennas(advisor: &Advisor, board: &Board, wanted: &Wanted, over: Option<&Touchstone>) -> crate::Outcome {
    let name = |part: u32| board.footprints[part as usize].reference().to_owned();
    let is_wanted = |n: &str| wanted.places.first().is_none_or(|w| n.eq_ignore_ascii_case(w));
    let mut any = false;
    let coils = coils(advisor, board);
    for c in &coils {
        let ends = c.ends.map(|e| name(e.part));
        if wanted.places.is_empty() || ends.iter().any(|e| is_wanted(e)) {
            any = true;
            let [seen, tuned] = crate::coil::tell(advisor, board, c, wanted.band, wanted.chip);
            let [back, better] = [&seen, &tuned].map(|t| t.values.iter().map(|s| s.at(0, 0)).collect::<Vec<_>>());
            if let Some(m) = over {
                compare(&seen, m);
            }
            let band = wanted.band.or(c.band.map(|b| [b.from, b.to]));
            let title = format!("Coil at {}", ends[0]);
            save(&title, &seen, &back, None, band, &Wanted { picture: None, ..wanted.clone() }, over)?;
            if let Some(path) = wanted.picture {
                let mut curves = vec![
                    Curve { name: "as it is", hertz: &seen.hertz, back: &back },
                    Curve { name: "with the capacitor", hertz: &tuned.hertz, back: &better },
                ];
                let measured: Vec<Complex> = over.iter().flat_map(|m| &m.values).map(|s| s.at(0, 0)).collect();
                curves.extend(over.map(|m| Curve { name: "measured", hertz: &m.hertz, back: &measured }));
                std::fs::write(path, ringing(&title, &curves, band))?;
                println!("  Drew {path}");
            }
        }
    }
    let is_coil = |net: NetId| coils.iter().any(|c| c.nets.contains(&net));
    for found in find(advisor, board) {
        match found {
            Found::Copper(Antenna { net, .. }) | Found::Part { net, .. } | Found::Plug { net, .. } if is_coil(net) => {}
            Found::Copper(a) => {
                let name = a.part.map_or_else(|| "The antenna of tracks".to_owned(), name);
                if is_wanted(&name) {
                    any = true;
                    antenna(advisor, board, &a, &name, wanted, over)?;
                }
            }
            Found::Part { net, part } | Found::Plug { net, part } if is_wanted(&name(part)) => {
                any = true;
                let load = Load::part(board, net, part).ok_or("the antenna has no pad")?;
                bought(advisor, board, &load, &name(part), wanted, over)?;
            }
            _ => {}
        }
    }
    if !any {
        println!("No antenna found on this board. A module with an antenna of its own was measured by its maker;");
        println!("keep its end free of copper. A coil is found if it is made of tracks, lines or arcs, not of a filled area.");
        println!("For any line, give two pads, such as U1.21 J3.1.");
    }
    Ok(ExitCode::SUCCESS)
}

/// An antenna whose shape only its maker knows, or that is outside.
fn bought(
    advisor: &Advisor,
    board: &Board,
    load: &Load,
    name: &str,
    wanted: &Wanted,
    over: Option<&Touchstone>,
) -> Result<()> {
    let known = Band::of(&[board.nets[load.net.0 as usize].as_str(), name]);
    let words = load.part.map(|p| &board.footprints[p as usize]);
    let known = known.or_else(|| Band::of(&words.map(|f| [&*f.lib_id, f.field("Value").unwrap_or_default()])?));
    let band = wanted.band.or(known.map(|b| [b.from, b.to])).unwrap_or([2400e6, 2483.5e6]);
    let what = board.nets[load.net.0 as usize].trim_start_matches('/');
    if band[1] < 30e6 && wanted.antenna.is_none() {
        println!("{name} on {what}: a coil for NFC is joined here. Its own board tells what it is and which capacitor");
        println!("  tunes it: ecad vna COIL.kicad_pcb. A line this short does nothing at 13.56 MHz.");
        return Ok(());
    }
    println!("{name} on {what}, for {:.0} to {:.1} MHz", band[0] / 1e6, band[1] / 1e6);
    let antenna = match wanted.antenna {
        Some(path) => {
            println!("  The antenna as in {path}");
            read(path)?
        }
        None => {
            println!("  It is a part to buy or a plug, so only its maker knows how it radiates. Taken as perfect here;");
            println!("  give the maker's file with --antenna FILE.s1p.");
            let ends = vec![0.5 * band[0], 2.0 * band[1]];
            let values = vec![Square { size: 1, values: vec![Complex::from(0.0)] }; 2];
            Touchstone { hertz: ends, values, ohms: vec![50.0] }
        }
    };
    let on = radio(advisor, board, load, &antenna, band)?;
    println!(
        "  Now {:.0} % of the power gets into it over the whole band ({:.1} dB come back)",
        on.now.least * 100.0,
        20.0 * on.now.back.max(1e-6).log10(),
    );
    advise(board, &on);
    let all = |parts: &[Part]| -> Vec<Complex> {
        (0..on.fit.hertz.len()).map(|i| on.fit.at(i, &on.spots, parts).1).collect()
    };
    let (now, better) = (all(&on.now.parts), all(&on.best.parts));
    let values = now.iter().map(|&v| Square { size: 1, values: vec![v] }).collect();
    let seen = Touchstone { hertz: on.fit.hertz.clone(), values, ohms: vec![50.0] };
    if let Some(m) = over {
        compare(&seen, m);
    }
    let better = (on.best != on.now).then_some((&*on.fit.hertz, &*better));
    save(&format!("{name} on {what}, as the chip sees it"), &seen, &now, better, Some(band), wanted, over)
}

/// The lowest point of what comes back: hertz, and as a part of the wave.
fn dip(hertz: &[f64], back: &[Complex]) -> (f64, f64) {
    let all = hertz.iter().zip(back).map(|(&f, b)| (f, b.magnitude()));
    all.min_by(|a, b| a.1.total_cmp(&b.1)).unwrap_or((0.0, 1.0))
}

fn antenna(
    advisor: &Advisor,
    board: &Board,
    a: &Antenna,
    name: &str,
    wanted: &Wanted,
    over: Option<&Touchstone>,
) -> Result<()> {
    let band = wanted.band.or(a.band.map(|b| [b.from, b.to]));
    let is_guess = band.is_none();
    let band = band.unwrap_or([2400e6, 2483.5e6]);
    let middle = (band[0] * band[1]).sqrt();
    let mut from = 0.6 * middle;
    let mut to = 1.5 * middle;
    if let Some(m) = over {
        // Room for what was measured, but not so much that it takes for ever.
        from = from.min(m.hertz[0].max(0.4 * middle));
        to = to.max(m.hertz[m.hertz.len() - 1].min(2.2 * middle));
    }
    let case = wanted.case.map(|away| Case::plastic(away, 1.5));
    let options = Options {
        from,
        to,
        step: wanted.step,
        case: [case, None],
        surface: ecad_channel::SURFACE,
        listen: vec![middle],
    };
    let what = board.nets[a.net.0 as usize].trim_start_matches('/');
    println!("{name} on {what}, for {:.0} to {:.1} MHz{}", band[0] / 1e6, band[1] / 1e6, if is_guess { " (a guess; --band changes it)" } else { "" });
    let model = Model::new(advisor, board, a, options.clone())?;
    model.remarks.iter().for_each(|r| println!("  {r}."));
    let seen = model.solve(&mut |_| true);
    let (at, least) = dip(&seen.hertz, &seen.back);
    let measured = as_measured(&seen);
    let on = radio(advisor, board, &Load::copper(a), &measured, band)?;
    let far = at / middle - 1.0;
    println!("  Best match at {:.3} GHz, where {:.1} dB come back", at / 1e9, 20.0 * least.log10());
    let gets = |part: f64| part * 100.0;
    println!(
        "  Now {:.0} % of the power gets into it over the whole band ({:.1} dB come back)",
        gets(on.now.least),
        20.0 * on.now.back.max(1e-6).log10(),
    );
    if far.abs() > 0.02 {
        let (is, make) = if far < 0.0 { ("long", "shorter") } else { ("short", "longer") };
        println!("  It is too {is} for this band: make it about {:.0} % {make}, or match it:", far.abs() * 100.0);
    }
    advise(board, &on);
    // Of what gets in, not of what is offered.
    let entered = |hertz: f64| 1.0 - measured.at(hertz).map_or(0.0, |s| s.at(0, 0).magnitude().powi(2)).min(0.99);
    if let Some(f) = seen.far.first() {
        println!(
            "  Of what gets in, {:.0} % go out into the air and the rest warms the board; {:+.1} dBi in the strongest direction",
            (f.out / entered(f.hertz) * 100.0).min(100.0),
            10.0 * (f.gain / entered(f.hertz)).log10(),
        );
    }
    if wanted.harmonics {
        harmonics(advisor, board, a, &options, band)?;
    }
    if wanted.tolerances {
        tolerances(advisor, board, a, &options, at)?;
    }
    println!("  How sure: against published antennas that were measured, the frequency was off by {OFF}.");
    println!("  How deep the match is can't be promised on a small board: a cable or a hand on it is part of the");
    println!("  antenna. So take the values as a start, and leave the places on the board.");
    println!("  Measure the first board, and lay the file of the analyzer over this with --over.");
    if let Some(m) = over {
        compare(&measured, m);
    }
    let better: Vec<Complex> = (0..on.fit.hertz.len()).map(|i| on.fit.at(i, &on.spots, &on.best.parts).1).collect();
    let better = (on.best != on.now).then_some((&*on.fit.hertz, &*better));
    save(&format!("{name} on {what}"), &measured, &seen.back, better, Some(band), wanted, over)
}

/// Which parts to fit, and what each of them does.
fn advise(board: &Board, on: &Radio) {
    if on.now.least < 1e-3 && on.best.least < 1e-3 {
        println!("  Nothing reaches it: a track is missing on the way, or a part in the line is not fitted");
        return;
    }
    let used = on.best.parts.iter().filter(|p| **p != Part::None).count();
    if used == 0 || on.best.parts == on.now.parts || on.best.least_real < on.now.least_real + 0.03 {
        println!("  No small part would make that better by more than 3 %");
        return;
    }
    let end = |i: usize| if i == 1 { "at the antenna" } else { "on the side of the chip" };
    for (k, (spot, part)) in on.spots.iter().zip(&on.best.parts).enumerate() {
        match on.fitted.get(k) {
            Some(&f) => {
                let f = &board.footprints[f as usize];
                let none = if spot.to.is_some() { "0 ohms".to_owned() } else { "leave it out".to_owned() };
                let to = if *part == Part::None { none } else { part.to_string() };
                println!("    {}: {to}{}", f.reference(), if spot.to.is_some() { ", in the line" } else { ", to ground" });
            }
            None if *part != Part::None => {
                let place = if spot.to.is_some() { "in the line, right at the antenna".to_owned() } else { format!("to ground, {}", end(spot.at)) };
                println!("    {part} {place}");
            }
            None => {}
        }
    }
    println!(
        "  Then {:.0} % get into it, and at least {:.0} % with parts that are 5 % off",
        on.best.least * 100.0,
        on.best.least_real * 100.0,
    );
    if on.fitted.is_empty() {
        println!("  There are no places for them yet. Add three beside the antenna: to ground, in the line, to ground.");
    }
    let i = on.fit.hertz.len() / 2;
    let own = Complex::from(1.0) / on.fit.antenna[i];
    println!("  Why: in the middle of the band the antenna is {}, and the line wants 50", ohms(own));
}

/// The same with the insulation as far off as boards are.
fn tolerances(advisor: &Advisor, board: &Board, a: &Antenna, options: &Options, at: f64) -> Result<()> {
    let options = Options { listen: Vec::new(), ..options.clone() };
    let mut found = Vec::new();
    for by in [0.95, 1.05] {
        let mut model = Model::new(advisor, board, a, options.clone())?;
        model.flat.layers.iter_mut().filter(|l| l.permittivity > 3.0).for_each(|l| l.permittivity *= by);
        let seen: Seen = model.solve(&mut |_| true);
        found.push(dip(&seen.hertz, &seen.back).0);
    }
    println!(
        "  With insulation that is 5 % off, as makers allow, the best match moves by {:+.0} and {:+.0} MHz",
        (found[0] - at) / 1e6,
        (found[1] - at) / 1e6,
    );
    Ok(())
}

/// How well the antenna sends the overtones of its chip, and so how weak those have to be.
fn harmonics(advisor: &Advisor, board: &Board, a: &Antenna, options: &Options, band: [f64; 2]) -> Result<()> {
    let middle = (band[0] * band[1]).sqrt();
    let listen = vec![2.0 * middle, 3.0 * middle];
    let options = Options { from: 1.9 * middle, to: 3.1 * middle, listen, ..options.clone() };
    let seen = Model::new(advisor, board, a, options)?.solve(&mut |_| true);
    println!("  Overtones: a chip makes its frequency two and three times over, too, and the antenna sends them");
    // 47 CFR 15.247 and EN 300 328 are for these bands only.
    let is_fcc = band[0] >= 902e6 && band[1] <= 928e6 || band[0] >= 2400e6 && band[1] <= 2483.5e6;
    let is_eu = band[0] >= 2400e6 && band[1] <= 2483.5e6;
    for (f, times) in seen.far.iter().zip([2.0, 3.0]) {
        let gain = 10.0 * f.gain.max(1e-9).log10();
        println!("    {:.2} GHz: {gain:+.1} dBi as it is, without the parts that match it", f.hertz / 1e9);
        if is_fcc {
            let ends = band.map(|b| b * times);
            match limits::is_kept_free(ends[0], ends[1]).then(|| limits::Rule::Fcc.at(f.hertz)).flatten() {
                Some(most) => {
                    let most = limits::power(most);
                    println!("      FCC 15.205 keeps this band free: {most:.1} dBm may go out on average, so the chip may give {:.0} dBm", most - gain);
                }
                None => println!("      FCC 15.247: at least 20 dB below the signal itself"),
            }
        }
        if is_eu {
            println!("      EN 300 328: -30 dBm may go out, so the chip may give {:.0} dBm", -30.0 - gain);
        }
    }
    if !is_fcc && !is_eu {
        println!("    What is allowed there depends on the band and the country; no limit is built in for this one yet");
    }
    println!("    What your chip gives is in its data sheet. If that is more, a low-pass between chip and antenna helps.");
    Ok(())
}
