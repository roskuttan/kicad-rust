//! A network analyzer for the board that is open: how much power gets into its antennas, which small
//! parts help, and what gets through between any two pads. The pads are those one selects.

use crate::app::{App, Command, Request};
use crate::document::{Document, Target};
use crate::guide_view::Marks;
use crate::icons::Icon;
use crate::input::Key;
use crate::line::Line;
use crate::plot::{self, Plot};
use crate::smith::{Shown, Trace, smith};
use crate::theme::{self, Color};
use crate::ui::{Area, Side, Ui, id, text};
use ecad_advice::Advisor;
use ecad_antenna::{Band, Coil, Found, Model, NFC, Options, coils, find};
use ecad_board::{Board, NetId};
use ecad_channel::SURFACE;
use ecad_geom::Pt;
use ecad_roles::PadRef;
use ecad_rules::Rules;
use ecad_scene::{Ink, Source, Surface};
use ecad_shape::Places;
use ecad_vna::{
    Advice, Load, Need, OFF, Part, Radio, Tuning, as_measured, overtones, radiates, radio, way,
};
use ecad_wave::dense::Square;
use ecad_wave::touchstone::{impedance, ports_by_name};
use ecad_wave::{Complex, Touchstone};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Arc, Weak};
use std::time::Instant;

const STEP: f32 = 18.0;
const GAP: f32 = 7.0;
/// Less than this part of the power in the band is worth a warning.
const FAIR: f64 = 0.75;
/// The band if nothing tells which one is meant.
const USUAL: [f64; 2] = [2400e6, 2483.5e6];
/// Below that an antenna is a coil, and its band can't be chosen.
const LEAST: f64 = 100e6;
const COUNT: usize = 401;
/// The room for the capacitor of a chip.
const FIELD: f32 = 76.0;
/// Short names of the bands that can be chosen, in the order of [`Band::all`].
const BANDS: [&str; 6] = ["433", "868", "GPS", "2.4 GHz", "5 GHz", "UWB"];

/// What it is joined to.
#[derive(Clone, PartialEq, Debug)]
pub(crate) enum Place {
    /// By its name, which stays when the board changes.
    Antenna(String),
    Way(PadRef, Option<PadRef>),
}

enum What {
    Radio(Found),
    Coil(Box<Coil>),
}

struct Antenna {
    name: String,
    what: What,
    nets: [NetId; 2],
    part: Option<u32>,
    /// Where it is joined, and what it is for.
    at: Pt,
    band: Option<Band>,
}

/// What has to be known of a board first.
struct Known {
    board: Board,
    advisor: Advisor,
    antennas: Vec<Antenna>,
}

struct Answer {
    /// What comes back is read as the ohms between the ends of a coil.
    is_coil: bool,
    band: Option<[f64; 2]>,
    now: Trace,
    better: Option<Trace>,
    /// What gets through, in decibels.
    through: Option<Vec<f64>>,
    /// The most important thing, and whether it is good enough.
    head: (String, bool),
    said: Vec<String>,
    /// Parts to fit, and what comes of it.
    fixes: Vec<(Option<u32>, String)>,
    after: Vec<String>,
    sure: Vec<String>,
}

struct Running {
    place: Place,
    since: Instant,
    is_slow: bool,
    stop: Arc<AtomicBool>,
    result: Receiver<Result<Answer, String>>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// What an antenna sends of its frequency two and three times over. It takes long, so it is asked for.
struct Overtones {
    place: Place,
    since: Instant,
    stop: Arc<AtomicBool>,
    result: Receiver<Result<Vec<String>, String>>,
    said: Option<Result<Vec<String>, String>>,
}

impl Drop for Overtones {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

struct Seen {
    place: Place,
    /// The board was changed since.
    is_old: bool,
    answer: Result<Answer, String>,
}

/// A file of a real analyzer, or of the maker of an antenna.
struct File {
    name: String,
    values: Touchstone,
}

#[derive(Default)]
pub(crate) struct Analyzer {
    pub open: bool,
    /// The board that is known, or being looked at.
    board: Weak<Board>,
    known: Option<Arc<Known>>,
    learning: Option<Receiver<Known>>,
    selection: Vec<Target>,
    picked: Option<Place>,
    seen: Vec<Seen>,
    running: Option<Running>,
    overtones: Option<Overtones>,
    measured: Option<File>,
    maker: Option<(Place, File)>,
    /// What a person says an antenna is for, by its name.
    bands: Vec<(String, Band)>,
    /// What the chip of a coil brings, in farads, by the name of the coil, and while it is typed.
    chips: Vec<(String, f64)>,
    typing: Option<(String, Line)>,
    /// The next file is that of the maker.
    asks_maker: bool,
    /// The frequency under the pointer.
    here: Option<f64>,
}

/// What was pressed in the panel.
enum Pressed {
    Close,
    Pick(Place),
    Again,
    Overtones,
    Band(String, Band),
    Go(u32),
    File { is_maker: bool },
    NoFile { is_maker: bool },
}

fn name_of(board: &Board, p: PadRef) -> String {
    let f = &board.footprints[p.part as usize];
    format!("{}.{}", f.reference(), f.pads[p.pad as usize].number)
}

fn is_there(board: &Board, p: PadRef) -> bool {
    board.footprints.get(p.part as usize).is_some_and(|f| (p.pad as usize) < f.pads.len())
}

impl Known {
    fn of(board: Board, older: Option<Arc<Advisor>>) -> Known {
        let rules = Rules::load(&board, &Places::new(&board));
        let advisor = match older {
            Some(a) => a.again(&board, &rules),
            None => Advisor::new(&board, &rules),
        };
        let own_coils = coils(&advisor, &board);
        let nets: Vec<NetId> = own_coils.iter().flat_map(|c| c.nets).collect();
        let name_of_net = |net: NetId| board.nets[net.0 as usize].trim_start_matches('/');
        let wound = own_coils.into_iter().map(|c| {
            let start = c.ends[0];
            let f = &board.footprints[start.part as usize];
            let is_part = c.nets[0] != c.nets[1];
            Antenna {
                name: format!("Coil at {} on {}", f.reference(), name_of_net(c.nets[0])),
                nets: c.nets,
                part: is_part.then_some(start.part),
                at: f.pads[start.pad as usize].position,
                band: Some(NFC),
                what: What::Coil(Box::new(c)),
            }
        });
        let antennas = find(&advisor, &board).into_iter().filter_map(|found| {
            let (net, part, at, band) = match &found {
                Found::Copper(a) => (a.net, a.part, a.start().at, a.band),
                &Found::Part { net, part } | &Found::Plug { net, part } => {
                    let f = &board.footprints[part as usize];
                    let at = f.pads.iter().find(|p| p.net == net)?.position;
                    let value = f.field("Value").unwrap_or_default();
                    let net_name = board.nets[net.0 as usize].as_str();
                    let band = Band::of(&[net_name, f.reference()]);
                    (net, Some(part), at, band.or_else(|| Band::of(&[&f.lib_id, value])))
                }
            };
            if nets.contains(&net) {
                return None;
            }
            let part_name = part.map(|p| board.footprints[p as usize].reference().to_owned());
            let on = name_of_net(net);
            let name = part_name.unwrap_or_else(|| "Antenna of tracks".to_owned());
            let name = format!("{name} on {on}");
            Some(Antenna { name, what: What::Radio(found), nets: [net; 2], part, at, band })
        });
        let antennas = antennas.chain(wound).collect();
        Known { board, advisor, antennas }
    }

    fn antenna(&self, name: &str) -> Option<&Antenna> {
        self.antennas.iter().find(|a| a.name == name)
    }

    fn title(&self, place: &Place) -> String {
        match place {
            Place::Antenna(name) => name.clone(),
            Place::Way(a, None) => format!("At {}", name_of(&self.board, *a)),
            Place::Way(a, Some(b)) => {
                format!("From {} to {}", name_of(&self.board, *a), name_of(&self.board, *b))
            }
        }
    }

    fn has(&self, place: &Place) -> bool {
        match place {
            Place::Antenna(name) => self.antenna(name).is_some(),
            Place::Way(a, b) => [Some(*a), *b].iter().flatten().all(|p| is_there(&self.board, *p)),
        }
    }

    /// What is meant by a selection, if anything is.
    fn place(&self, doc: &Document) -> Option<Place> {
        let source = |t: &Target| match *t {
            Target::Item(i) => Some(doc.item(i).source),
            _ => None,
        };
        let pads = doc.selection.iter().filter_map(source).filter_map(|s| match s {
            Source::Pad { footprint, pad } => Some(PadRef { part: footprint, pad }),
            _ => None,
        });
        let pads: Vec<PadRef> = pads.collect();
        if let [a, b] = pads[..] {
            return Some(Place::Way(a, Some(b)));
        }
        let [one] = doc.selection[..] else { return None };
        let (net, part) = (
            doc.net_of(one),
            match (one, pads.first()) {
                (Target::Part(p), _) => Some(p),
                (_, Some(p)) => Some(p.part),
                _ => None,
            },
        );
        let is_its = |a: &&Antenna| {
            part.is_some() && a.part == part || net != NetId::NONE && a.nets.contains(&net)
        };
        let own = self.antennas.iter().find(is_its).map(|a| Place::Antenna(a.name.clone()));
        own.or_else(|| Some(Place::Way(*pads.first()?, None)))
    }

    /// Whether it takes many seconds.
    fn is_slow(&self, place: &Place) -> bool {
        let Place::Antenna(name) = place else { return false };
        self.antenna(name).is_some_and(|a| matches!(a.what, What::Radio(Found::Copper(_))))
    }

    fn measure(
        &self,
        place: &Place,
        maker: Option<&Touchstone>,
        band: Option<Band>,
        chip: Option<f64>,
        stop: &AtomicBool,
    ) -> Result<Answer, String> {
        match place {
            Place::Antenna(name) => {
                let a = self.antenna(name).ok_or("it is not on the board any more")?;
                match &a.what {
                    What::Radio(found) => self.radiates(found, maker, band.or(a.band), stop),
                    What::Coil(c) => Ok(self.rings(c, chip)),
                }
            }
            Place::Way(from, to) => self.leads(*from, *to),
        }
    }

    fn rings(&self, coil: &Coil, chip: Option<f64>) -> Answer {
        let of = Tuning::of(&self.advisor, &self.board, coil, None);
        let trace = |more: f64| Trace::of(&of.seen(more), 0);
        let (copper, wanted) = (of.about_copper(), of.about_wanted());
        let mut said = vec![format!("{}.", of.name), of.about_coil()];
        let mut after = Vec::new();
        let (head, better) = match chip {
            Some(c) => {
                after.push(wanted);
                let need = of.need(c);
                let better = match need {
                    Need::More(v) => Some(trace(c + v)),
                    _ => None,
                };
                ((of.about_need(c), need == Need::Nothing), better)
            }
            None => {
                let words = "Its chip has a capacitor inside. Type it above, from the data sheet, and the rest is told.";
                after.push(words.to_owned());
                ((wanted, true), Some(trace(of.missing())))
            }
        };
        // Nothing else helps as long as copper is in the way.
        let head = match copper {
            Some(words) if of.is_spoiled() => {
                after.insert(0, head.0);
                (words, false)
            }
            words => {
                said.extend(words);
                head
            }
        };
        Answer {
            is_coil: true,
            band: None,
            now: trace(chip.unwrap_or(0.0)),
            better,
            through: None,
            head,
            said,
            fixes: Vec::new(),
            after,
            sure: vec![Tuning::how_sure()],
        }
    }

    fn radiates(
        &self,
        found: &Found,
        maker: Option<&Touchstone>,
        band: Option<Band>,
        stop: &AtomicBool,
    ) -> Result<Answer, String> {
        let known = band.map(|b| [b.from, b.to]);
        let band = known.unwrap_or(USUAL);
        if band[0] < LEAST {
            return Err("a coil for NFC is joined here. Open the coil's own board to see what it is, and which capacitor tunes it. A line this short does nothing at 13.56 MHz".to_owned());
        }
        let mut said = Vec::new();
        let range = format!("{:.0} to {:.1} MHz", band[0] / 1e6, band[1] / 1e6);
        said.push(match known {
            Some(_) => format!("For {range}."),
            None => format!(
                "For {range}, which is a guess: no name says what it is for. Pick another above."
            ),
        });
        let (load, seen, sure) = match found {
            Found::Copper(copper) => {
                let middle = (band[0] * band[1]).sqrt();
                let (from, to) = (0.6 * middle, 1.5 * middle);
                let options = Options {
                    from,
                    to,
                    step: None,
                    case: [None, None],
                    surface: SURFACE,
                    listen: vec![middle],
                };
                let model = Model::new(&self.advisor, &self.board, copper, options)?;
                said.extend(model.remarks.iter().map(|r| format!("{r}.")));
                let seen = model.solve(&mut |_| !stop.load(Ordering::Relaxed));
                let all = seen.hertz.iter().zip(&seen.back).map(|(&f, b)| (f, b.magnitude()));
                let (at, least) = all.min_by(|a, b| a.1.total_cmp(&b.1)).unwrap_or((middle, 1.0));
                let back = 20.0 * least.max(1e-6).log10();
                said.push(format!("Its best match is at {:.3} GHz, with {back:.1} dB.", at / 1e9));
                let far = at / middle - 1.0;
                if far.abs() > 0.02 {
                    let (is, make) =
                        if far < 0.0 { ("long", "shorter") } else { ("short", "longer") };
                    let by = 100.0 * far.abs();
                    said.push(format!(
                        "It is too {is} for this band. Make it about {by:.0} % {make}, or match it with parts."
                    ));
                }
                let measured = as_measured(&seen);
                said.extend(seen.far.first().map(|f| format!("{}.", radiates(f, &measured))));
                let sure = vec![
                    format!("Against published antennas that were measured, the frequency was off by {OFF}."),
                    "How deep the match is can't be promised on a small board: a cable or a hand on it is part of the antenna. Take the values as a start, and leave the places on the board.".to_owned(),
                    "Measure the first board, and lay its file over this.".to_owned(),
                ];
                (Load::copper(copper), measured, sure)
            }
            Found::Part { net, part } | Found::Plug { net, part } => {
                let load =
                    Load::part(&self.board, *net, *part).ok_or("it has no pad on this net")?;
                let (seen, sure) = match maker {
                    Some(m) => (m.clone(), vec!["The antenna is as its maker's file says, so with the ground of the maker's own test board.".to_owned()]),
                    None => {
                        let one = Square { size: 1, values: vec![Complex::from(0.0)] };
                        let hertz = vec![0.5 * band[0], 2.0 * band[1]];
                        let perfect = Touchstone { hertz, values: vec![one; 2], ohms: vec![50.0] };
                        (perfect, vec!["Only its maker knows how it radiates, so it is taken as perfect here. With the maker's file (.s1p) this gets real.".to_owned()])
                    }
                };
                (load, seen, sure)
            }
        };
        if stop.load(Ordering::Relaxed) {
            return Err("it was stopped".to_owned());
        }
        let on =
            radio(&self.advisor, &self.board, &load, &seen, band).map_err(|e| e.to_string())?;
        let with = |parts: &[Part]| Trace {
            hertz: on.fit.hertz.clone(),
            back: (0..on.fit.hertz.len()).map(|i| on.fit.at(i, &on.spots, parts).1).collect(),
        };
        let is_copper = matches!(found, Found::Copper(_));
        let own = Trace {
            hertz: seen.hertz.clone(),
            back: seen.values.iter().map(|s| s.at(0, 0)).collect(),
        };
        let now = if is_copper { own } else { with(&on.now.parts) };
        let part = 100.0 * on.now.least;
        let head = match is_copper || maker.is_some() {
            true => format!("{part:.0} % of the power gets into it, over the whole band"),
            false => format!("The line leads {part:.0} % of the power to it, over the whole band"),
        };
        let (fixes, after) = self.advised(&on);
        let better = (on.best != on.now && !fixes.is_empty()).then(|| with(&on.best.parts));
        let head = (head, on.now.least >= FAIR);
        let (is_coil, band) = (false, Some(band));
        Ok(Answer { is_coil, band, now, better, through: None, head, said, fixes, after, sure })
    }

    fn overtones(
        &self,
        place: &Place,
        band: Option<Band>,
        stop: &AtomicBool,
    ) -> Result<Vec<String>, String> {
        let Place::Antenna(name) = place else { return Ok(Vec::new()) };
        let a = self.antenna(name).ok_or("it is not on the board any more")?;
        let What::Radio(Found::Copper(copper)) = &a.what else { return Ok(Vec::new()) };
        let band = band.or(a.band).map_or(USUAL, |b| [b.from, b.to]);
        let middle = (band[0] * band[1]).sqrt();
        let options = Options {
            from: 1.9 * middle,
            to: 3.1 * middle,
            step: None,
            case: [None, None],
            surface: SURFACE,
            listen: vec![2.0 * middle, 3.0 * middle],
        };
        let model = Model::new(&self.advisor, &self.board, copper, options)?;
        let seen = model.solve(&mut |_| !stop.load(Ordering::Relaxed));
        if stop.load(Ordering::Relaxed) {
            return Err("it was stopped".to_owned());
        }
        Ok(overtones(&seen.far, band).iter().map(|l| l.trim().to_owned()).collect())
    }

    fn advised(&self, on: &Radio) -> (Vec<(Option<u32>, String)>, Vec<String>) {
        match on.advice(&self.board) {
            Advice::Unreached => {
                let words = "Nothing reaches it: a track is missing on the way, or a part in the line is not fitted.";
                (Vec::new(), vec![words.to_owned()])
            }
            Advice::Enough => {
                (Vec::new(), vec!["No small part would make that more than 3 % better.".to_owned()])
            }
            Advice::Fixes { list, has_places, why } => {
                let (best, real) = (100.0 * on.best.least, 100.0 * on.best.least_real);
                let mut after = vec![format!(
                    "Then {best:.0} % get into it, and at least {real:.0} % with parts that are 5 % off."
                )];
                if !has_places {
                    after.push("There are no places for them yet. Add three beside the antenna: to ground, in the line, to ground.".to_owned());
                }
                after.push(format!("Why: {why}."));
                (list.into_iter().map(|f| (f.part, f.text)).collect(), after)
            }
        }
    }

    fn leads(&self, from: PadRef, to: Option<PadRef>) -> Result<Answer, String> {
        let (low, high) = (10e6, 10e9);
        let hertz: Vec<f64> =
            (0..COUNT).map(|i| low + (high - low) * i as f64 / (COUNT - 1) as f64).collect();
        let seen = way(&self.advisor, &self.board, from, to, &hertz).map_err(|e| e.to_string())?;
        let of =
            |i: usize| -> Vec<Complex> { seen.seen.values.iter().map(|s| s.at(i, 0)).collect() };
        let back = of(0);
        let through = to.map(|_| of(1).iter().map(|&v| decibels(v)).collect::<Vec<_>>());
        let head = match &through {
            Some(t) => match hertz.iter().zip(t).find(|(_, d)| **d < -3.01) {
                Some((f, _)) if *f <= low => {
                    ("Less than half of the power gets through".to_owned(), false)
                }
                Some((f, _)) => {
                    (format!("More than half of the power gets through up to {}", giga(*f)), true)
                }
                None => ("More than half of the power gets through up to 10 GHz".to_owned(), true),
            },
            None => ("What comes back at this pad".to_owned(), true),
        };
        let mut said = vec![match seen.is_pair {
            true => "Between the two lines of the pair, against 100 ohms.".to_owned(),
            false => "Against 50 ohms.".to_owned(),
        }];
        if to.is_none() {
            said.push("Select a second pad with Shift to see what gets through.".to_owned());
        }
        let mut sure = Vec::new();
        if seen.unknown > 0.0 {
            let mm = seen.unknown;
            sure.push(format!(
                "{mm:.1} mm of it have no plane, so that piece is only about right."
            ));
        }
        let now = Trace { hertz, back };
        let (fixes, after) = Default::default();
        let (is_coil, band, better) = (false, None, None);
        Ok(Answer { is_coil, band, now, better, through, head, said, fixes, after, sure })
    }
}

pub(crate) fn decibels(v: Complex) -> f64 {
    20.0 * v.magnitude().max(1e-6).log10()
}

/// A number without zeros that say nothing.
fn plain(v: f64) -> String {
    let words = format!("{v:.2}");
    words.trim_end_matches('0').trim_end_matches('.').to_owned()
}

fn giga(hertz: f64) -> String {
    match hertz {
        f if f < 1e8 => format!("{:.2} MHz", f / 1e6),
        f if f < 1e9 => format!("{:.0} MHz", f / 1e6),
        f => format!("{:.2} GHz", f / 1e9),
    }
}

/// Whether this is a file of a network analyzer.
pub(crate) fn is_measured(path: &Path) -> bool {
    let end = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    let ports = end.strip_prefix('s').and_then(|e| e.strip_suffix('p'));
    end == "ts" || ports.is_some_and(|n| n.parse::<u32>().is_ok())
}

impl Analyzer {
    fn answer(&self) -> Option<&Seen> {
        let picked = self.picked.as_ref()?;
        self.seen.iter().find(|s| s.place == *picked)
    }

    /// The band that a person chose for it.
    fn band(&self, place: &Place) -> Option<Band> {
        let Place::Antenna(name) = place else { return None };
        self.bands.iter().find(|b| b.0 == *name).map(|b| b.1)
    }

    pub(crate) fn is_typing(&self) -> bool {
        self.open && self.typing.is_some()
    }

    /// Takes the capacitor of a chip as it was typed. Nothing means that it is not known.
    fn settle(&mut self) {
        let Some((name, line)) = self.typing.take() else { return };
        let words = line.text().trim().replace(',', ".");
        let bare = words.trim_end_matches(|c: char| !c.is_ascii_digit());
        self.chips.retain(|c| c.0 != name);
        if let Some(v) = bare.parse::<f64>().ok().filter(|v| (0.0..1e5).contains(v)) {
            self.chips.push((name.clone(), v * 1e-12));
        }
        self.forget(&Place::Antenna(name));
    }

    fn hear(&mut self, ui: &mut Ui) {
        if self.typing.is_none() || ui.blocked {
            return;
        }
        let typed = std::mem::take(&mut ui.input.text);
        if let Some((_, line)) = self.typing.as_mut().filter(|_| !typed.is_empty()) {
            line.insert(&typed);
        }
        for key in std::mem::take(&mut ui.input.keys) {
            match (key, &mut self.typing) {
                (Key::Escape, _) => self.typing = None,
                (Key::Enter | Key::Tab, _) => self.settle(),
                (key, Some((_, line))) => {
                    line.key(key, ui.input.mods);
                }
                _ => {}
            }
        }
    }

    fn chip(&self, name: &str) -> Option<f64> {
        self.chips.iter().find(|c| c.0 == name).map(|c| c.1)
    }

    /// The capacitor inside the chip of a coil, which can be typed over.
    fn chip_field(&mut self, ui: &mut Ui, mut row: Area, name: &str) {
        let field = row.cut_right(FIELD);
        let body = text(theme::BODY, theme::TEXT);
        ui.text(row, Side::Left, "Capacitor inside the chip", body);
        let r = ui.sense(id("chip field"), field);
        let is_now = self.typing.is_some();
        let edge = if is_now { ui.light } else { theme::CONTROL };
        ui.frame(field, theme::SMALL_RADIUS, theme::FIELD, edge);
        let inner = field.inset(8.0, 0.0);
        if let Some((_, line)) = &mut self.typing {
            ui.typed(id("chip typed"), inner, line, 20.0, body);
            // A click elsewhere is an answer, too.
            if ui.input.pressed.is_some() && !r.hovered {
                self.settle();
            }
            return;
        }
        let known = self.chip(name).map(|v| plain(v * 1e12));
        match &known {
            Some(v) => ui.text(inner, Side::Right, &format!("{v} pF"), body),
            None => ui.text(inner, Side::Right, "? pF", text(theme::BODY, theme::QUIET)),
        };
        if r.clicked {
            self.typing = Some((name.to_owned(), Line::new(known.unwrap_or_default())));
        }
    }

    fn forget(&mut self, place: &Place) {
        self.seen.retain(|s| s.place != *place);
        self.running.take_if(|r| r.place == *place);
        self.overtones.take_if(|o| o.place == *place);
    }
}

impl App {
    pub(crate) fn analyzer_or_not(&mut self) {
        let was_whole = self.sees_all();
        self.analyzer.open = !self.analyzer.open;
        if self.analyzer.open {
            self.close_beside(Command::Analyzer);
        } else {
            self.analyzer.running = None;
            self.analyzer.overtones.take_if(|o| o.said.is_none());
        }
        if was_whole && !self.sees_all() {
            self.run(Command::Fit);
        }
    }

    pub(crate) fn shows_analyzer(&self) -> bool {
        self.analyzer.open && !self.is_at_start() && self.doc.is_some() && !self.on_schematic()
    }

    /// Lets go of another board.
    pub(crate) fn forget_analyzer(&mut self) {
        self.analyzer = Analyzer { open: self.analyzer.open, ..Analyzer::default() };
    }

    pub(crate) fn time_to_analyze(&self) -> Option<f64> {
        let of = &self.analyzer;
        let is_busy =
            of.running.is_some() || of.overtones.as_ref().is_some_and(|o| o.said.is_none());
        (self.shows_analyzer() && is_busy).then_some(0.5)
    }

    /// Follows the board and what is selected on it, and measures in the background.
    pub(crate) fn look_at_analyzer(&mut self) {
        if !self.shows_analyzer() || self.moving.is_some() {
            return;
        }
        let Some(doc) = &self.doc else { return };
        let of = &mut self.analyzer;
        if let Some(known) = of.learning.as_ref().and_then(|l| l.try_recv().ok()) {
            of.learning = None;
            let known = Arc::new(known);
            // What takes long is kept, and said to be old.
            of.seen.retain(|s| known.has(&s.place) && known.is_slow(&s.place));
            of.seen.iter_mut().for_each(|s| s.is_old = true);
            if of.picked.as_ref().is_none_or(|p| !known.has(p)) {
                of.picked = known.antennas.first().map(|a| Place::Antenna(a.name.clone()));
            }
            of.known = Some(known);
            of.selection.clear();
        }
        let is_same = std::ptr::eq(of.board.as_ptr(), Arc::as_ptr(&doc.board));
        if !is_same {
            if doc.filling.is_busy() || self.auto.is_busy() {
                return;
            }
            let board = doc.board.clone();
            let older = self.guide.advisor();
            let (send, learning) = channel();
            let wake = self.wake.clone();
            (of.board, of.running, of.known) = (Arc::downgrade(&board), None, None);
            of.overtones = None;
            of.learning = Some(learning);
            self.compute.pool.spawn(move || {
                let own = Board::clone(&board);
                drop(board);
                if send.send(Known::of(own, older)).is_ok() {
                    wake();
                }
            });
            return;
        }
        let Some(known) = of.known.clone() else { return };
        if of.selection != doc.selection {
            of.selection.clone_from(&doc.selection);
            of.picked = known.place(doc).or(of.picked.take());
        }
        if let Some(o) = of.overtones.as_mut().filter(|o| o.said.is_none()) {
            o.said = match o.result.try_recv() {
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => {
                    Some(Err("this program has a fault there".to_owned()))
                }
                Ok(said) => Some(said),
            };
        }
        if let Some(running) = &of.running {
            let answer = match running.result.try_recv() {
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => {
                    Some(Err("this program has a fault there".to_owned()))
                }
                Ok(answer) => Some(answer),
            };
            if let Some(answer) = answer {
                let place = running.place.clone();
                of.forget(&place);
                of.running = None;
                of.seen.push(Seen { place, is_old: false, answer });
            }
        }
        let Some(place) = of.picked.clone() else { return };
        let is_running = of.running.as_ref().is_some_and(|r| r.place == place);
        if is_running || of.answer().is_some() {
            return;
        }
        let maker = of.maker.as_ref().filter(|m| m.0 == place).map(|m| m.1.values.clone());
        let band = of.band(&place);
        let chip = match &place {
            Place::Antenna(name) => of.chip(name),
            Place::Way(..) => None,
        };
        let stop = Arc::new(AtomicBool::new(false));
        let (send, result) = channel();
        of.running = Some(Running {
            place: place.clone(),
            since: Instant::now(),
            is_slow: known.is_slow(&place),
            stop: stop.clone(),
            result,
        });
        let (compute, wake) = (self.compute.clone(), self.wake.clone());
        std::thread::spawn(move || {
            let answer =
                compute.pool.install(|| known.measure(&place, maker.as_ref(), band, chip, &stop));
            if send.send(answer).is_ok() {
                wake();
            }
        });
    }

    fn look_at_overtones(&mut self) {
        let of = &mut self.analyzer;
        let (Some(known), Some(place)) = (of.known.clone(), of.picked.clone()) else { return };
        let band = of.band(&place);
        let stop = Arc::new(AtomicBool::new(false));
        let (send, result) = channel();
        let since = Instant::now();
        let (own, stopped) = (place.clone(), stop.clone());
        of.overtones = Some(Overtones { place, since, stop, result, said: None });
        let (compute, wake) = (self.compute.clone(), self.wake.clone());
        std::thread::spawn(move || {
            let said = compute.pool.install(|| known.overtones(&own, band, &stopped));
            if send.send(said).is_ok() {
                wake();
            }
        });
    }

    /// Takes a file of an analyzer.
    pub fn open_measured(&mut self, path: &Path) {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let read = std::fs::read_to_string(path).map_err(|e| e.to_string());
        let read = read
            .and_then(|t| Touchstone::read(&t, ports_by_name(&name)).map_err(|e| e.to_string()));
        let values = match read {
            Ok(v) => v,
            Err(e) => return self.tell(format!("{name} cannot be read: {e}"), true),
        };
        if self.on_schematic() || self.doc.is_none() {
            let text = "Open a board first: this file is laid over what is calculated for it";
            return self.tell(text.to_owned(), true);
        }
        if !self.analyzer.open {
            self.analyzer_or_not();
        }
        let of = &mut self.analyzer;
        let file = File { name, values };
        match (std::mem::take(&mut of.asks_maker), of.picked.clone()) {
            (true, Some(place)) => {
                of.forget(&place);
                of.maker = Some((place, file));
            }
            _ => of.measured = Some(file),
        }
    }

    /// What is said of the place that is measured, once that is known: the title, the most important
    /// thing, and the parts to fit.
    pub fn analyzed(&self) -> Option<(String, String, Vec<String>)> {
        let of = &self.analyzer;
        if !of.open {
            return None;
        }
        let (known, seen) = (of.known.as_ref()?, of.answer()?);
        let title = known.title(&seen.place);
        Some(match &seen.answer {
            Ok(a) => (title, a.head.0.clone(), a.fixes.iter().map(|f| f.1.clone()).collect()),
            Err(e) => (title, e.clone(), Vec::new()),
        })
    }

    /// Whether the board was changed since that was calculated.
    pub fn is_analysis_old(&self) -> bool {
        self.analyzer.answer().is_some_and(|s| s.is_old)
    }

    /// The antennas that were found, once the board was looked at.
    pub fn antennas(&self) -> Option<Vec<&str>> {
        let known = self.analyzer.known.as_ref()?;
        Some(known.antennas.iter().map(|a| a.name.as_str()).collect())
    }

    /// The name of the file that is laid over it.
    pub fn measured(&self) -> Option<&str> {
        self.analyzer.measured.as_ref().map(|f| f.name.as_str())
    }

    /// Where it is joined to the board.
    pub(crate) fn mark_analyzer(&mut self) {
        if !self.shows_analyzer() {
            return;
        }
        let of = &self.analyzer;
        let (Some(known), Some(picked)) = (&of.known, &of.picked) else { return };
        if !known.has(picked) {
            return;
        }
        let pad = |p: PadRef| known.board.footprints[p.part as usize].pads[p.pad as usize].position;
        let places = match picked {
            Place::Antenna(name) => {
                known.antenna(name).map(|a| (a.at, "Analyzer")).into_iter().collect()
            }
            Place::Way(a, None) => vec![(pad(*a), "Analyzer")],
            Place::Way(a, Some(b)) => vec![(pad(*a), "In"), (pad(*b), "Out")],
        };
        let light = self.ui.light;
        let dot = |(at, name): (Pt, &str)| (self.shown_at(at), light, Some(name.to_owned()));
        let dots = places.into_iter().map(dot).collect();
        self.mark(Marks { dots, lines: Vec::new() });
    }

    pub(crate) fn show_analyzer(&mut self, area: Area) {
        if area.w <= 0.0 || !self.shows_analyzer() {
            return;
        }
        self.dock(area);
        let mut of = std::mem::take(&mut self.analyzer);
        let pressed = of.show(&mut self.ui, area);
        self.analyzer = of;
        match pressed {
            None => {}
            Some(Pressed::Close) => self.analyzer_or_not(),
            Some(Pressed::Pick(place)) => {
                self.select(Vec::new());
                let of = &mut self.analyzer;
                (of.picked, of.selection) = (Some(place), Vec::new());
            }
            Some(Pressed::Again) => {
                if let Some(place) = self.analyzer.picked.clone() {
                    self.analyzer.forget(&place);
                }
            }
            Some(Pressed::Overtones) => self.look_at_overtones(),
            Some(Pressed::Band(name, band)) => {
                let of = &mut self.analyzer;
                of.bands.retain(|b| b.0 != name);
                of.forget(&Place::Antenna(name.clone()));
                of.bands.push((name, band));
            }
            Some(Pressed::Go(part)) => {
                self.select(vec![Target::Part(part)]);
                // It is still about the antenna.
                if let Some(doc) = &self.doc {
                    self.analyzer.selection.clone_from(&doc.selection);
                }
                self.zoom_to_selection();
            }
            Some(Pressed::File { is_maker }) => {
                self.analyzer.asks_maker = is_maker;
                let folder = self.doc.as_ref().and_then(|d| d.path.parent()).map(PathBuf::from);
                self.requests.push(Request::ChooseMeasured(folder));
            }
            Some(Pressed::NoFile { is_maker: false }) => self.analyzer.measured = None,
            Some(Pressed::NoFile { is_maker: true }) => {
                if let Some((place, _)) = self.analyzer.maker.take() {
                    self.analyzer.forget(&place);
                }
            }
        }
    }
}

/// What parts would make of it, in the green of what carries current.
fn better() -> Color {
    theme::surface(Surface::Ink(Ink::Wire, None)).on_panel()
}

/// The ohms between the ends of a coil over frequency. They are highest where it rings.
fn ringing(ui: &mut Ui, at: Area, y: &mut f32, shown: &[Shown]) {
    let line = |s: &Shown| -> Vec<[f64; 2]> {
        let all = s.trace.hertz.iter().zip(&s.trace.back);
        all.map(|(&f, &v)| [f, impedance(v, 50.0).magnitude()]).collect()
    };
    let Some(first) = shown.first() else { return };
    let trace = line(first);
    let (Some(&[from, _]), Some(&[to, _])) = (trace.first(), trace.last()) else { return };
    let all = shown.iter().flat_map(line).filter(|p| (from..=to).contains(&p[0]));
    let most = all.map(|p| p[1]).fold(1.0, f64::max);
    let each = plot::step(most, 4.5);
    let levels = (0..).map(|i| each * f64::from(i)).take_while(|v| *v <= 1.02 * most);
    let along = plot::step(to - from, 5.0);
    let places = (0..).map(|i| ((from / along).ceil() + f64::from(i)) * along);
    let mut ticks: Vec<(f64, String)> =
        places.take_while(|f| *f < to).map(|f| (f, plain(f / 1e6))).collect();
    if let Some((_, words)) = ticks.last_mut() {
        words.push_str(" MHz");
    }
    let plot = Plot {
        words: "Ohms between its ends",
        trace,
        more: shown[1..].iter().map(|s| (line(s), s.color)).collect(),
        band: Some([NFC.from, NFC.to]),
        along: [from, to],
        up: [0.0, 1.08 * most],
        ticks,
        levels: levels.map(|v| (v, format!("{v:.0}"), theme::PANEL_EDGE)).collect(),
        limit: None,
        dot: None,
    };
    plot.show(ui, at, y, |f, v| format!("{}: {v:.0} ohms", giga(f)));
}

/// A plot of decibels over frequency. Gives the frequency under the pointer.
fn curve(
    ui: &mut Ui,
    at: Area,
    y: &mut f32,
    (words, is_back): (&str, bool),
    shown: &[Shown],
    band: Option<[f64; 2]>,
) -> Option<f64> {
    let line = |s: &Shown| -> Vec<[f64; 2]> {
        s.trace.hertz.iter().zip(&s.trace.back).map(|(&f, &v)| [f, decibels(v)]).collect()
    };
    let first = shown.first()?;
    let trace = line(first);
    let along = [trace.first()?[0], trace.last()?[0]];
    let all = shown.iter().flat_map(|s| line(s)).filter(|p| (along[0]..=along[1]).contains(&p[0]));
    let lowest =
        all.map(|p| p[1]).fold(0.0, f64::min).clamp(-40.0, if is_back { -15.0 } else { -6.0 });
    let step = plot::step(-lowest, 4.5);
    let count = (-lowest / step).floor() as i32;
    let levels = (0..=count).map(|i| {
        let d = -step * f64::from(i);
        (d, if i == 0 { "0 dB".to_owned() } else { format!("{d:.0}") }, theme::PANEL_EDGE)
    });
    let each = plot::step(along[1] - along[0], 5.0);
    let places = (1..).map(|i| (along[0] / each).floor() * each + f64::from(i) * each);
    let places: Vec<f64> = places.take_while(|f| *f < along[1]).collect();
    let digits = match each {
        e if e < 0.99e8 => 2,
        e if e < 0.99e9 => 1,
        _ => 0,
    };
    let last = places.len().saturating_sub(1);
    let ticks = places.iter().enumerate().map(|(i, f)| {
        let unit = if i == last { " GHz" } else { "" };
        (*f, format!("{:.digits$}{unit}", f / 1e9))
    });
    let plot = Plot {
        words,
        trace,
        more: shown[1..].iter().map(|s| (line(s), s.color)).collect(),
        band,
        along,
        up: [lowest * 1.04, 0.5],
        ticks: ticks.collect(),
        levels: levels.collect(),
        limit: is_back.then(|| ("90 % gets in".to_owned(), -10.0, theme::CONTROL)),
        dot: None,
    };
    plot.show(ui, at, y, |f, d| {
        let part = 10f64.powf(d / 10.0);
        let part = 100.0 * if is_back { 1.0 - part } else { part };
        let what = if is_back { "gets in" } else { "gets through" };
        format!("{}: {part:.0} % {what}", giga(f))
    })
}

impl Analyzer {
    fn show(&mut self, ui: &mut Ui, area: Area) -> Option<Pressed> {
        let mut pressed = None;
        let mut rest = area;
        let mut top = rest.cut_top(40.0).inset(14.0, 5.0);
        if ui.icon_button("close analyzer", top.cut_right(30.0), Icon::Close, false) {
            pressed = Some(Pressed::Close);
        }
        ui.text(top, Side::Left, "Network analyzer", text(theme::BODY, theme::TEXT).semibold());
        let (body, small) = (text(theme::BODY, theme::TEXT), text(theme::SMALL, theme::QUIET));
        let mut here = None;
        self.hear(ui);
        let of = &mut *self;
        ui.scrolled("analyzer", rest, |ui, at| {
            let mut y = at.y;
            let inner = |y: f32| Area::new(at.x + 14.0, y, at.w - 28.0, 1e4);
            let says = |ui: &mut Ui, y: &mut f32, words: &str| {
                *y += ui.paragraph(inner(*y), words, STEP, small) + GAP;
            };
            let Some(known) = of.known.clone() else {
                says(ui, &mut y, "Looking for antennas on the board.");
                return y - at.y;
            };
            // A single one needs no list.
            let others = known.antennas.len() > 1 || !matches!(of.picked, Some(Place::Antenna(_)));
            for a in known.antennas.iter().filter(|_| others) {
                let place = Place::Antenna(a.name.clone());
                let is_on = of.picked.as_ref() == Some(&place);
                let row = Area::new(at.x, y, at.w, theme::ROW);
                y += theme::ROW;
                let r = ui.sense(id(("antenna", &a.name)), row);
                if is_on || r.hovered {
                    ui.fill(row, 0.0, if is_on { theme::PRESSED } else { theme::HOVER });
                }
                if is_on {
                    ui.fill(Area { w: 3.0, ..row }, 0.0, ui.light);
                }
                if r.clicked && !is_on {
                    pressed = Some(Pressed::Pick(place));
                }
                let row = row.inset(14.0, 0.0);
                ui.text(row, Side::Left, &a.name, if is_on { body.semibold() } else { body });
                ui.text(row, Side::Right, a.band.map_or("", |b| b.name), small);
            }
            if others && !known.antennas.is_empty() {
                y += GAP;
            }
            let Some(picked) = &of.picked.clone() else {
                says(ui, &mut y, "There is no antenna on this board. A module that has its own was measured by its maker. Keep its end free of copper.");
                says(ui, &mut y, "Click a pad to see what comes back there, and a second one with Shift for what gets through.");
                return y - at.y;
            };
            let title = Area { h: 24.0, ..inner(y) };
            ui.text(title, Side::Left, &known.title(picked), text(theme::TITLE, theme::TEXT).semibold());
            y += 28.0;
            let own = match picked {
                Place::Antenna(name) => known.antenna(name),
                Place::Way(..) => None,
            };
            let coil = own.filter(|a| matches!(a.what, What::Coil(_)));
            if let Some(a) = coil {
                of.chip_field(ui, Area { h: theme::BUTTON, ..inner(y) }, &a.name);
                y += theme::BUTTON + GAP;
            }
            let of = &*of;
            if let Some(a) = own.filter(|_| coil.is_none()) {
                let now = of.band(picked).or(a.band).map_or(USUAL[0], |b| b.from);
                let bands = Band::all().into_iter().filter(|b| b.from >= LEAST);
                let whole = inner(y).inset(-6.0, 0.0);
                let mut row = Area { h: theme::BUTTON, ..whole };
                for (band, label) in bands.zip(BANDS) {
                    let w = ui.width(label, body) + 12.0;
                    // A narrow panel has two rows of them.
                    if w > row.w {
                        row = Area { y: row.bottom(), h: theme::BUTTON, ..whole };
                    }
                    let place = row.cut_left(w);
                    let is_on = band.from == now;
                    if ui.button(&format!("band {label}"), place, label, is_on) && !is_on {
                        pressed = Some(Pressed::Band(a.name.clone(), band));
                    }
                }
                y = row.bottom() + GAP;
            }

            let seen = of.answer();
            if let Some(r) = of.running.as_ref().filter(|r| r.place == *picked) {
                let s = r.since.elapsed().as_secs();
                let words = match r.is_slow {
                    true => format!("Following the waves through the antenna: {s} s. It takes 15 to 60."),
                    false => "Measuring".to_owned(),
                };
                says(ui, &mut y, &words);
            }
            let Some(seen) = seen else { return y - at.y };
            if seen.is_old {
                says(ui, &mut y, "The board was changed since.");
                let place = Area { h: theme::BUTTON, w: 150.0, ..inner(y) };
                if ui.side_button("measure again", place, "Calculate again") {
                    pressed = Some(Pressed::Again);
                }
                y += theme::BUTTON + GAP;
            }
            let answer = match &seen.answer {
                Ok(a) => a,
                Err(e) => {
                    says(ui, &mut y, &format!("This can't be measured: {e}."));
                    return y - at.y;
                }
            };
            let color = if answer.head.1 { theme::TEXT } else { theme::WARNING };
            let style = text(theme::BODY, color).medium();
            y += ui.paragraph(inner(y), &answer.head.0, 20.0, style) + GAP;
            says(ui, &mut y, &answer.said.join(" "));

            let screen = Area { x: at.x + 14.0, w: at.w - 28.0, ..at };
            if let Some(through) = &answer.through {
                let back = through.iter().map(|d| Complex::from(10f64.powf(d / 20.0))).collect();
                let trace = Trace { hertz: answer.now.hertz.clone(), back };
                let measured = of.measured.as_ref().filter(|m| m.values.ports() > 1);
                let measured = measured.map(|m| Trace::of(&m.values, 1));
                let mut shown = vec![Shown { trace: &trace, color: theme::TEXT, is_dots: false }];
                shown.extend(measured.iter().map(|trace| Shown { trace, color: theme::QUIET, is_dots: true }));
                here = curve(ui, screen, &mut y, ("Gets through", false), &shown, None);
            }
            let measured = of.measured.as_ref().map(|m| Trace::of(&m.values, 0));
            let mut shown = vec![Shown { trace: &answer.now, color: theme::TEXT, is_dots: false }];
            let light = better();
            shown.extend(answer.better.iter().map(|trace| Shown { trace, color: light, is_dots: false }));
            shown.extend(measured.iter().map(|trace| Shown { trace, color: theme::QUIET, is_dots: true }));
            if answer.is_coil {
                ringing(ui, screen, &mut y, &shown);
            } else {
                let words = ("Comes back", true);
                here = curve(ui, screen, &mut y, words, &shown, answer.band).or(here);
            }
            let key = |ui: &mut Ui, y: &mut f32, color: Color, words: &str| {
                let mut row = Area { h: STEP, ..inner(*y) };
                *y += STEP;
                let mark = row.cut_left(22.0);
                ui.fill(Area { y: mark.y + 8.0, w: 14.0, h: 2.5, ..mark }, 1.0, color);
                ui.text(row, Side::Left, words, small);
            };
            if shown.len() > 1 {
                key(ui, &mut y, theme::TEXT, "Now");
                if answer.better.is_some() {
                    let words = match answer.is_coil {
                        true => "With the right capacitor",
                        false => "With the parts below",
                    };
                    key(ui, &mut y, light, words);
                }
                if let Some(m) = &of.measured {
                    key(ui, &mut y, theme::QUIET, &format!("Measured, {}", m.name));
                }
                y += GAP;
            }

            if !answer.fixes.is_empty() {
                ui.text(Area { h: 22.0, ..inner(y) }, Side::Left, "Parts to fit", body.semibold());
                y += 24.0;
            }
            for (i, (part, words)) in answer.fixes.iter().enumerate() {
                let row = Area::new(at.x, y, at.w, theme::ROW);
                y += theme::ROW;
                if let Some(part) = part {
                    let r = ui.sense(id(("matching part", i)), row);
                    if r.hovered {
                        ui.fill(row, 0.0, theme::HOVER);
                    }
                    if r.clicked {
                        pressed = Some(Pressed::Go(*part));
                    }
                }
                ui.text(row.inset(14.0, 0.0), Side::Left, words, body);
            }
            y += if answer.fixes.is_empty() { 0.0 } else { GAP };
            answer.after.iter().for_each(|w| says(ui, &mut y, w));

            if !answer.is_coil {
            let side = (at.w - 60.0).min(230.0);
            let round = Area::new(at.x + (at.w - side) / 2.0, y + 4.0, side, side);
            let place = here.or(of.here).filter(|_| here.is_some());
            smith(ui, round, &shown, answer.band, place);
            y += side + 8.0;
            let words = match place.and_then(|f| Some((f, answer.now.at(f)?))) {
                Some((f, back)) => {
                    let z = impedance(back, 50.0);
                    let sign = if z.im < 0.0 { '−' } else { '+' };
                    format!("{}: {:.0} {sign} j{:.0} ohms", giga(f), z.re, z.im.abs())
                }
                None => "Impedance in ohms. The middle is a perfect match.".to_owned(),
            };
            says(ui, &mut y, &words);
            }

            if known.is_slow(picked) && !seen.is_old {
                ui.text(Area { h: 22.0, ..inner(y) }, Side::Left, "Overtones", body.semibold());
                y += 24.0;
                says(ui, &mut y, "A chip makes its frequency two and three times over, too, and the antenna sends that.");
                match of.overtones.as_ref().filter(|o| o.place == *picked) {
                    None => {
                        let place = Area { h: theme::BUTTON, ..inner(y) };
                        if ui.side_button("overtones", place, "How much of that goes out") {
                            pressed = Some(Pressed::Overtones);
                        }
                        y += theme::BUTTON + GAP;
                    }
                    Some(o) => match &o.said {
                        None => {
                            let s = o.since.elapsed().as_secs();
                            says(ui, &mut y, &format!("Following the waves: {s} s. It takes 15 to 60."));
                        }
                        Some(Ok(all)) => all.iter().for_each(|w| says(ui, &mut y, &format!("{w}.").replace("..", "."))),
                        Some(Err(e)) => says(ui, &mut y, &format!("This can't be told: {e}.")),
                    },
                }
            }
            if !answer.sure.is_empty() {
                ui.text(Area { h: 22.0, ..inner(y) }, Side::Left, "How sure this is", body.semibold());
                y += 24.0;
                answer.sure.iter().for_each(|w| says(ui, &mut y, w));
            }
            let mut file = |ui: &mut Ui, y: &mut f32, has: bool, is_maker: bool| {
                let (name, label) = match (has, is_maker) {
                    (false, false) => ("lay over", "Lay a measured file over it…"),
                    (true, false) => ("lay over", "Take the measured file away"),
                    (false, true) => ("maker file", "Take the maker's file…"),
                    (true, true) => ("maker file", "Without the maker's file"),
                };
                let place = Area { h: theme::BUTTON, ..inner(*y) };
                *y += theme::BUTTON + GAP;
                if ui.side_button(name, place, label) {
                    pressed = Some(match has {
                        true => Pressed::NoFile { is_maker },
                        false => Pressed::File { is_maker },
                    });
                }
            };
            let is_bought = own.is_some() && coil.is_none() && !known.is_slow(picked);
            if is_bought {
                file(ui, &mut y, of.maker.as_ref().is_some_and(|m| m.0 == *picked), true);
            }
            file(ui, &mut y, of.measured.is_some(), false);
            y - at.y
        });
        self.here = here;
        pressed
    }
}
