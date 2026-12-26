//! How quiet a supply is: what a chip has of it at each frequency, and what a switching regulator
//! leaves on it.

use crate::plot::{self, GAP, LINE, Plot, seconds, volts};
use crate::theme::{self, Color};
use crate::ui::{Area, Ui, text};
use ecad_bench::{ABOVE, During, Hum, Noise, Quiet, Ripple, amps, three};

/// How many turns of a regulator are drawn.
const TURNS: usize = 2;
/// Around a trace, as a part of its height.
const SPARE: f64 = 0.15;
/// A scale of ohms has at least so many powers of ten.
const LEAST: f64 = 1.0;
/// Ripple below this part of a supply is not worth a plot.
const FAINT: f64 = 1e-3;

fn ohms(ohms: f64) -> String {
    amps(ohms).replace('A', "Ω")
}

fn hertz(hertz: f64) -> String {
    match hertz {
        h if h >= 0.9995e6 => format!("{} MHz", three(h * 1e-6)),
        h => format!("{} kHz", three(h * 1e-3)),
    }
}

/// The supply that a net belongs to, or that a chip on that net lives from.
pub(crate) fn of(noise: &Noise, net: ecad_board::NetId) -> Option<&Hum> {
    let own = noise.supplies.iter().find(|s| s.net == net);
    own.or_else(|| noise.supplies.iter().find(|s| s.chips.iter().any(|c| c.net == net)))
}

/// The impedance over the frequency, both in powers of ten.
fn impedance(ui: &mut Ui, area: Area, y: &mut f32, noise: &Noise, chip: &Quiet, name: &str) {
    let points = noise.hertz.iter().zip(&chip.ohms).filter(|p| *p.0 <= ABOVE * 1.001);
    let trace: Vec<[f64; 2]> =
        points.map(|(h, o)| [h.log10(), f64::from(o.max(1e-6)).log10()]).collect();
    let (Some(first), Some(last)) = (trace.first(), trace.last()) else { return };
    let along = [first[0], last[0]];
    let (mut low, mut high) = (f64::MAX, f64::MIN);
    trace.iter().for_each(|p| (low, high) = (low.min(p[1]), high.max(p[1])));
    let spare = SPARE * (high - low).max(LEAST) + 0.5 * (LEAST - (high - low)).max(0.0);
    let up = [low - spare, high + spare];
    let decades = |[from, to]: [f64; 2]| (from.ceil() as i32..=to.floor() as i32).map(f64::from);
    let place = chip.worst.0.max(noise.hertz[0]).log10();
    let worst = [place, plot::at(&trace, place)];
    let mut levels = vec![(worst[1], ohms(10f64.powf(worst[1])), Color::CLEAR)];
    levels.extend(decades(up).map(|d| (d, ohms(10f64.powf(d)), theme::PANEL_EDGE)));
    let words = format!("Supply at {name}");
    let plot = Plot {
        more: Vec::new(),
        band: None,
        words: &words,
        along,
        up,
        ticks: decades(along).map(|d| (d, hertz(10f64.powf(d)))).collect(),
        levels,
        limit: None,
        dot: Some((worst, None)),
        trace,
    };
    plot.show(ui, area, y, |h, o| format!("{} at {}", ohms(10f64.powf(o)), hertz(10f64.powf(h))));
}

/// The voltage while a regulator switches.
fn ripple(ui: &mut Ui, area: Area, y: &mut f32, ripple: &Ripple, name: &str) {
    if ripple.wave.is_empty() {
        return;
    }
    let turn = 1.0 / ripple.hertz;
    let count = ripple.wave.len();
    let at = |i: usize| [i as f64 / count as f64 * turn, f64::from(ripple.wave[i % count])];
    let trace: Vec<[f64; 2]> = (0..=TURNS * count).map(at).collect();
    let (mut low, mut high) = (0.0, 0.0);
    trace.iter().for_each(|p| (low, high) = (p[1].min(low), p[1].max(high)));
    let along = [0.0, TURNS as f64 * turn];
    let spare = SPARE * (high - low).max(1e-6);
    let about = if ripple.is_guess { "about " } else { "" };
    let words = format!("{name} switches at {about}{}", hertz(ripple.hertz));
    // Two digits are enough beside a guess, and fit.
    let digit = 10f64.powf((high - low).max(1e-9).log10().floor() - 1.0);
    let level = |v: f64| (v, volts((v / digit).round() * digit), theme::PANEL_EDGE);
    let plot = Plot {
        more: Vec::new(),
        band: None,
        words: &words,
        trace,
        along,
        up: [low - spare, high + spare],
        ticks: plot::times(along, 0.0),
        levels: vec![level(high), level(low)],
        limit: None,
        dot: None,
    };
    plot.show(ui, area, y, |t, v| format!("{} at {}", volts(v), seconds(t)));
}

/// Draws what is known of a supply, or only one side of it. `wanted` is the part to be shown, if it
/// has to do with this supply. `name` gives the name of a part.
pub(crate) fn show(
    ui: &mut Ui,
    area: Area,
    y: &mut f32,
    (noise, hum): (&Noise, &Hum),
    only: Option<During>,
    wanted: Option<u32>,
    name: impl Fn(u32) -> String,
) {
    let small = text(theme::SMALL, theme::QUIET);
    let says = |ui: &mut Ui, y: &mut f32, words: &str| {
        *y += ui.paragraph(Area { y: *y, h: 1e4, ..area }, words, LINE, small) + GAP;
    };
    let chip = hum.chips.iter().find(|c| Some(c.part) == wanted).or(hum.chips.first());
    if let Some(chip) = chip.filter(|_| only != Some(During::Switching)) {
        impedance(ui, area, y, noise, chip, &name(chip.part));
        let shakes = format!(
            "Steps of {}, a guess, shake it by up to {}.",
            amps(chip.step),
            volts(chip.volts())
        );
        let more = " Select another chip on the board to see its supply.";
        let more = if hum.chips.len() > 1 && only.is_none() { more } else { "" };
        says(ui, y, &format!("{shakes}{more}"));
    }
    if only != Some(During::Steps) {
        let own = hum.ripples.iter().filter(|r| wanted == Some(r.part) || only.is_none());
        let loudest = own.max_by(|a, b| a.volts.total_cmp(&b.volts));
        match loudest {
            Some(r) if r.volts >= FAINT * hum.volts.abs() => {
                ripple(ui, area, y, r, &name(r.part));
            }
            Some(r) => {
                let words = format!("{} leaves less than 0.1 % of ripple.", name(r.part));
                says(ui, y, &words);
            }
            None => {}
        }
    }
}
