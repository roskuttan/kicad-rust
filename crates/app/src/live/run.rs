//! The running board on a thread of its own: it keeps up with the clock at the wall, takes what
//! hands do, and tells what is seen some sixty times a second.

use super::glass::Felt;
use super::scope::{SPAN, Seen, Track};
use super::wifi::Radio;
use crate::app::Wake;
use ecad_bench::{
    Bench, Feel, Hand, Live, Loose, Mark, Processor, Screen, Settings, Told, Touch, Turning, Wifi, Work,
    all_pins, filled, programs_near, Lack, Program, Python, program_changed,
};
use ecad_board::{Board, NetId};
use ecad_compute::Compute;
use ecad_intent::Intent;
use ecad_roles::{Drawn, Roles};
use ecad_rules::{NoShapes, Rules};
use ecad_schematic::Design;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

/// One picture, in seconds.
const FRAME: f64 = 1.0 / 60.0;
/// What the simulator may take of it, so that hands are answered soon.
const ROOM: f64 = 0.8 * FRAME;
/// How long an eye keeps what it saw, in seconds.
const EYE: f64 = 0.03;
/// Nobody presses a button for less, in seconds.
const TAP: f64 = 0.08;
/// How often the clock is told if nothing else happens, in seconds.
const CLOCK: f64 = 0.25;
/// Over how long the speed is measured, in seconds.
const PACED: f64 = 0.5;
/// How often the files of programs are looked at, in seconds.
const LOOKS: f64 = 1.0;
/// So many bytes of what a processor said are kept.
const SAID: usize = 4000;

/// What the window wants.
pub(crate) enum Order {
    Set(usize, f64),
    Tell(usize, Told),
    /// Makes a sensor feel something.
    Feel(usize, f64),
    /// Puts probes on these nets, and on no others.
    Watch(Vec<NetId>),
    /// Gives a processor a program. Without a part, the first one gets it.
    Load(Option<String>, PathBuf),
    /// Loads MicroPython for a processor, and starts what waits for it.
    Python(u32),
    /// Begins its program again.
    Restart(u32),
    /// Types something to its serial port.
    Say(u32, String),
    /// Changes the router around it.
    Wifi(Wifi),
    /// Lets this computer join the network that a chip opens.
    Visit(u32),
    /// Seconds on the board for each second at the wall. 0 stops it.
    Pace(f64),
}

/// How a board is to begin.
pub(crate) struct Start {
    pub board: Arc<Board>,
    pub design: Option<Design>,
    pub settings: Settings,
    pub pace: f64,
    /// Nets with a probe.
    pub probes: Vec<NetId>,
    /// What was set before the board was changed.
    pub hands: Vec<Kept>,
    /// Pins by part and number.
    pub pins: Vec<(String, String, Told)>,
    pub felt: Vec<Felt>,
    /// Where programs are looked for, and those that were chosen by hand.
    pub folder: Option<PathBuf>,
    pub programs: Vec<(Option<String>, PathBuf)>,
    pub wifi: Wifi,
}

/// Something that was set, by its name.
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Kept {
    pub part: Option<String>,
    pub touch: Touch,
    pub place: Option<u32>,
    pub net: Option<String>,
    pub value: f64,
}

/// A light as an eye sees it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Shine {
    pub part: u32,
    pub colour: [u8; 3],
    /// On average.
    pub amps: f64,
}

/// A processor with its program.
#[derive(Clone, PartialEq, Debug)]
pub struct Worker {
    pub is: Processor,
    /// The name of the file that its program is from.
    pub file: Option<String>,
    /// Why the last file was no good.
    pub trouble: Option<String>,
    /// MicroPython can be loaded for it, because its program needs it or it has none.
    pub python: Option<&'static Python>,
    pub is_loading: bool,
    /// What runs is MicroPython, which takes other ends of lines.
    pub is_python: bool,
    /// The end of what it said over its serial port.
    pub said: String,
}

/// The board at one moment.
#[derive(Clone, PartialEq, Default, Debug)]
pub struct Shown {
    /// Seconds since it was plugged in.
    pub time: f64,
    /// What it manages of the pace that is asked for, up to 1.
    pub speed: f64,
    pub hands: Vec<Hand>,
    pub pins: Vec<Loose>,
    pub workers: Vec<Worker>,
    pub lights: Vec<Shine>,
    /// Of each net. Not a number where nothing is known.
    pub volts: Vec<f32>,
    pub probes: Vec<(NetId, Seen)>,
    /// How near to the real ones its chips are.
    pub marks: Vec<Mark>,
    /// What displays show and sensors feel, by their parts.
    pub screens: Vec<(u32, Screen)>,
    pub feels: Vec<(u32, Feel)>,
    /// Motors, and how far they have turned.
    pub motors: Vec<Turning>,
    /// Chips that answer to the same address on a bus.
    pub clashes: Vec<(Vec<u32>, u8)>,
    /// What programs do wrong with chips, by their parts, as the ends of sentences.
    pub warnings: Vec<(u32, String)>,
    /// What is on the air, if a chip uses Wi-Fi.
    pub radio: Option<Radio>,
    /// Why it stopped.
    pub trouble: Option<String>,
}

impl Shown {
    pub fn volts(&self, net: NetId) -> Option<f64> {
        self.volts.get(net.0 as usize).filter(|v| v.is_finite()).map(|v| f64::from(*v))
    }

    /// Whether it looks the same but for the clock.
    fn looks_like(&self, other: &Shown) -> bool {
        let near = |a: f64, b: f64| (a - b).abs() <= 0.01 * a.abs().max(b.abs()) + 1e-6;
        let is_steady = |(a, b): (&f32, &f32)| (a - b).abs() < 2e-3 || a.is_nan() && b.is_nan();
        self.probes.is_empty()
            && other.probes.is_empty()
            && self.hands == other.hands
            && self.pins == other.pins
            && self.marks == other.marks
            && self.screens == other.screens
            && self.feels == other.feels
            && self.motors == other.motors
            && self.warnings == other.warnings
            && self.radio == other.radio
            && self.workers == other.workers
            && self.trouble == other.trouble
            && self
                .lights
                .iter()
                .zip(&other.lights)
                .all(|(a, b)| a.colour == b.colour && near(a.amps, b.amps))
            && self.volts.iter().zip(&other.volts).all(is_steady)
    }
}

/// The end of the thread that the window holds.
pub(crate) struct Table {
    orders: Sender<Order>,
    last: Arc<Mutex<Option<Shown>>>,
    thread: JoinHandle<()>,
}

impl Table {
    pub fn new(start: Start, compute: &Compute, wake: Wake) -> Table {
        let (orders, heard) = channel();
        let last = Arc::new(Mutex::new(None));
        let (own, pool) = (last.clone(), compute.pool.clone());
        let thread = std::thread::spawn(move || {
            let pace = start.pace;
            let out = Out { last: own, wake };
            match pool.install(|| Runner::new(start)) {
                Ok(mut runner) => runner.go_on(pace, &heard, &out),
                Err(trouble) => out.tell(Shown { trouble: Some(trouble), ..Shown::default() }),
            }
        });
        Table { orders, last, thread }
    }

    pub fn send(&self, order: Order) {
        // If the board has stopped, the window has been told why.
        drop(self.orders.send(order));
    }

    /// The board as it is now, if something is new.
    pub fn take(&self) -> Option<Shown> {
        self.last.lock().unwrap_or_else(PoisonError::into_inner).take()
    }

    pub fn has_stopped(&self) -> bool {
        self.thread.is_finished()
    }
}

/// Text as it is, and `<80>` for a byte that is no letter.
fn readable(raw: &[u8]) -> String {
    let mut out = String::new();
    for chunk in raw.utf8_chunks() {
        let plain = |c: &char| *c == '\n' || *c == '\t' || !c.is_control();
        for c in chunk.valid().chars().filter(|c| *c != '\r') {
            if plain(&c) { out.push(c) } else { out += &format!("<{:02x}>", c as u32) }
        }
        chunk.invalid().iter().for_each(|b| out += &format!("<{b:02x}>"));
    }
    out
}

struct Out {
    last: Arc<Mutex<Option<Shown>>>,
    wake: Wake,
}

impl Shown {
    /// Whether what is typed there goes to MicroPython.
    pub(super) fn takes_python(&self, what: super::Typed) -> bool {
        let is_it = |w: &Worker| what == super::Typed::Say(w.is.part) && w.is_python;
        self.workers.iter().any(is_it)
    }
}

impl Out {
    fn tell(&self, shown: Shown) {
        *self.last.lock().unwrap_or_else(PoisonError::into_inner) = Some(shown);
        (self.wake)();
    }
}

/// Where the program of a processor is from.
struct Source {
    part: u32,
    path: PathBuf,
    /// When the file was written that was tried last.
    written: Option<SystemTime>,
}

struct Runner {
    live: Live,
    /// The references of its parts.
    names: Vec<String>,
    folder: Option<PathBuf>,
    programs: Vec<Source>,
    /// In the order of [`Live::processors`].
    workers: Vec<Worker>,
    /// What each said last, as it came.
    raw: Vec<Vec<u8>>,
    looked: Instant,
    nets: usize,
    probes: Vec<(NetId, Track)>,
    lights: Vec<Shine>,
    /// When buttons were pressed, and which are let go again since.
    pressed: Vec<(usize, Instant, bool)>,
    /// MicroPython on its way, for a processor.
    loading: Vec<(u32, JoinHandle<Result<(), String>>)>,
    /// The part of a frame that is simulated at once, in seconds on the board.
    piece: f64,
}

impl Runner {
    fn new(start: Start) -> Result<Runner, String> {
        let own = Board::clone(&start.board);
        // Whoever changes the board next need not copy it.
        drop(start.board);
        let board = filled(own)?;
        let pins = all_pins(&board, start.design.as_ref());
        let roles = Roles::with_pins(&board, &Drawn::default(), &pins);
        let intent = Intent::of(&board, &roles, &Rules::load(&board, &NoShapes));
        let bench = Bench::new(&board, &roles, &intent, &start.settings);
        let (rest, most) = (bench.run(Work::Normal)?, bench.run(Work::Most)?);
        let story = bench.story(&rest, &most).ok();
        let mut live = bench.live(&rest, &most, story.as_ref())?;
        live.set_wifi(start.wifi);
        for kept in &start.hands {
            let is_it = |h: &Hand| {
                let part = h.part.map(|p| board.footprints[p as usize].reference());
                let net = h.net.map(|n| board.nets[n.0 as usize].as_str());
                part == kept.part.as_deref()
                    && net == kept.net.as_deref()
                    && (h.touch, h.place) == (kept.touch, kept.place)
            };
            if let Some(hand) = live.hands().iter().position(is_it) {
                live.set(hand, kept.value);
            }
        }
        for (part, number, told) in &start.pins {
            let is_it = |p: &Loose| {
                let own = &board.footprints[p.pad.part as usize];
                own.reference() == part && own.pads[p.pad.pad as usize].number == *number
            };
            if let Some(pin) = live.pins().iter().position(is_it) {
                live.tell(pin, *told);
            }
        }
        for (part, name, value) in &start.felt {
            let is_it = |(p, f): &(u32, Feel)| {
                board.footprints[*p as usize].reference() == part && f.name == *name
            };
            if let Some(which) = live.feels().iter().position(is_it) {
                live.feel(which, *value);
            }
        }
        let shine = |l: &ecad_bench::Light| Shine { part: l.part, colour: l.colour, amps: 0.0 };
        let worker = |is: Processor| Worker {
            python: Python::of(is.name),
            is,
            file: None,
            trouble: None,
            is_loading: false,
            is_python: false,
            said: String::new(),
        };
        let mut runner = Runner {
            lights: live.lights().iter().map(shine).collect(),
            names: board.footprints.iter().map(|f| f.reference().to_owned()).collect(),
            folder: start.folder,
            programs: Vec::new(),
            workers: live.processors().into_iter().map(worker).collect(),
            raw: vec![Vec::new(); live.processors().len()],
            looked: Instant::now(),
            live,
            nets: board.nets.len(),
            probes: Vec::new(),
            pressed: Vec::new(),
            loading: Vec::new(),
            piece: FRAME / 16.0,
        };
        runner.watch(start.probes);
        for (part, path) in start.programs {
            runner.load(part.as_deref(), &path);
        }
        runner.look_for_programs();
        Ok(runner)
    }

    fn watch(&mut self, nets: Vec<NetId>) {
        self.live.watch(&nets);
        let mut old = std::mem::take(&mut self.probes);
        let kept = |net: NetId| {
            let place = old.iter().position(|p| p.0 == net);
            place.map_or((net, Track::default()), |i| old.swap_remove(i))
        };
        self.probes = nets.into_iter().map(kept).collect();
        // They show something before the next step.
        let now = self.live.time();
        for (net, track) in &mut self.probes {
            track.add(now, self.live.volts(*net).unwrap_or(0.0));
        }
    }

    fn go_on(&mut self, mut pace: f64, orders: &Receiver<Order>, out: &Out) {
        let mut before = Instant::now();
        let mut told: Option<(Instant, Shown)> = None;
        // Seconds at the wall, those that were wanted on the board, and those that were done.
        let mut paced = (0.0, 0.0, 0.0);
        let mut speed = 1.0;
        loop {
            loop {
                match orders.try_recv() {
                    Ok(Order::Pace(new)) => (pace, paced) = (new, (0.0, 0.0, 0.0)),
                    Ok(order) => self.hear(order),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => return,
                }
            }
            self.let_go();
            self.take_python();
            if self.looked.elapsed().as_secs_f64() > LOOKS && !self.workers.is_empty() {
                self.look_for_programs();
            }
            let now = Instant::now();
            // After a pause the board doesn't make up for what it missed.
            let passed = (now - before).as_secs_f64().min(3.0 * FRAME);
            before = now;
            let goal = passed * pace;
            let result = self.advance(goal, passed, now);
            paced.0 += passed;
            paced.1 += goal;
            paced.2 += result.as_ref().map_or(0.0, |done| *done);
            if paced.0 > PACED {
                speed = if paced.1 > 0.0 { (paced.2 / paced.1).min(1.0) } else { 1.0 };
                paced = (0.0, 0.0, 0.0);
            }
            let shown = Shown { speed, trouble: result.err(), ..self.shown(pace) };
            let is_over = shown.trouble.is_some();
            let is_new = told.as_ref().is_none_or(|(when, last)| {
                !shown.looks_like(last) || pace > 0.0 && when.elapsed().as_secs_f64() > CLOCK
            });
            if is_new {
                out.tell(shown.clone());
                told = Some((now, shown));
            }
            if is_over {
                return;
            }
            let rest = FRAME - now.elapsed().as_secs_f64();
            std::thread::sleep(Duration::from_secs_f64(rest.max(0.0)));
        }
    }

    fn hear(&mut self, order: Order) {
        match order {
            Order::Set(hand, value) => {
                let is_button =
                    self.live.hands().get(hand).is_some_and(|h| h.touch == Touch::Button);
                if is_button && value >= 0.5 {
                    self.pressed.retain(|p| p.0 != hand);
                    self.pressed.push((hand, Instant::now(), false));
                } else if let Some(p) = self.pressed.iter_mut().find(|p| p.0 == hand) {
                    // A short click is a press all the same.
                    p.2 = true;
                    return;
                }
                self.live.set(hand, value);
            }
            Order::Tell(pin, told) => self.live.tell(pin, told),
            Order::Feel(which, value) => self.live.feel(which, value),
            Order::Watch(nets) => self.watch(nets),
            Order::Load(part, path) => self.load(part.as_deref(), &path),
            Order::Python(part) => self.load_python(part),
            Order::Restart(part) => {
                if let Some(i) = self.programs.iter().position(|p| p.part == part) {
                    self.programs[i].written = None;
                    self.renew(i);
                }
            }
            Order::Say(part, text) => self.live.say(part, text.as_bytes()),
            Order::Wifi(settings) => self.live.set_wifi(settings),
            Order::Visit(part) => drop(self.live.visit(Some(part))),
            Order::Pace(_) => {}
        }
    }

    /// Puts a program into the processor of that name, or into the first one.
    fn load(&mut self, part: Option<&str>, path: &Path) {
        let is_it = |w: &&Worker| part.is_none_or(|n| self.names[w.is.part as usize] == n);
        let Some(part) = self.workers.iter().find(is_it).map(|w| w.is.part) else { return };
        self.programs.retain(|p| p.part != part);
        self.programs.push(Source { part, path: path.to_owned(), written: None });
        self.renew(self.programs.len() - 1);
    }

    /// Reads the file of a program if it is another one than before. True if the program was good.
    fn renew(&mut self, i: usize) -> bool {
        let Source { part, path, written } = &mut self.programs[i];
        let now = program_changed(path);
        if now.is_some() && now == *written {
            return true;
        }
        *written = now;
        let place = self.workers.iter().position(|w| w.is.part == *part);
        let chip = place.map_or("", |at| self.workers[at].is.name);
        let program = Program::open(path, chip);
        let is_python = program.as_ref().is_ok_and(|p| p.is_python);
        let result = program.and_then(|p| self.live.begin(*part, &p).map_err(Lack::Other));
        let is_good = result.is_ok();
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
        if let Some(at) = place {
            let w = &mut self.workers[at];
            (w.trouble, w.python) = match result {
                Ok(()) => (None, None),
                Err(Lack::Other(why)) => (Some(why), None),
                Err(Lack::Python(python)) => {
                    let name = name.as_deref().unwrap_or("The program");
                    (Some(format!("{name} is written in Python, and that needs MicroPython.")), Some(python))
                }
            };
            if is_good {
                (w.file, w.is_python) = (name, is_python);
                w.said.clear();
                self.raw[at].clear();
            }
        }
        is_good
    }

    /// Loads MicroPython on another thread, as that takes a while.
    fn load_python(&mut self, part: u32) {
        let Some(w) = self.workers.iter_mut().find(|w| w.is.part == part) else { return };
        let Some(python) = w.python.filter(|_| !w.is_loading) else { return };
        w.is_loading = true;
        let load = || python.fetch().map(drop).map_err(|e| e.to_string());
        self.loading.push((part, std::thread::spawn(load)));
    }

    /// Starts what waited for MicroPython once it is there. Without a program it is one by itself.
    fn take_python(&mut self) {
        let is_there = |l: &mut (u32, JoinHandle<_>)| l.1.is_finished();
        for (part, done) in self.loading.extract_if(.., is_there).collect::<Vec<_>>() {
            let Some(at) = self.workers.iter().position(|w| w.is.part == part) else { continue };
            self.workers[at].is_loading = false;
            let result = done.join().unwrap_or_else(|_| Err("MicroPython can't be loaded.".into()));
            if let Err(why) = result {
                self.workers[at].trouble = Some(why);
                continue;
            }
            if let Some(i) = self.programs.iter().position(|p| p.part == part) {
                self.programs[i].written = None;
                self.renew(i);
            } else if let Some(path) = self.workers[at].python.and_then(Python::file) {
                self.programs.push(Source { part, path, written: None });
                self.renew(self.programs.len() - 1);
            }
        }
    }

    /// Takes programs that were made again since, and the newest one if there is none yet.
    fn look_for_programs(&mut self) {
        self.looked = Instant::now();
        for i in 0..self.programs.len() {
            self.renew(i);
        }
        if let ([w], Some(folder)) = (&self.workers[..], &self.folder)
            && w.file.is_none()
            && w.trouble.is_none()
        {
            let part = w.is.part;
            for path in programs_near(folder) {
                self.programs = vec![Source { part, path, written: None }];
                // One in Python stays, until its MicroPython is loaded.
                if self.renew(0) || self.workers[0].python.is_some() {
                    return;
                }
            }
            // That there is only something else is no reason to complain.
            self.programs.clear();
            let w = &mut self.workers[0];
            (w.trouble, w.python) = (None, Python::of(w.is.name));
        }
    }

    fn listen(&mut self) {
        let all = self.workers.iter_mut().zip(&mut self.raw);
        for ((w, raw), is) in all.zip(self.live.processors()) {
            let said = self.live.said(is.part);
            w.is = is;
            if said.is_empty() {
                continue;
            }
            raw.extend(said);
            raw.drain(..raw.len().saturating_sub(SAID));
            w.said = readable(raw);
        }
    }

    /// Lets go of the buttons that were pressed long enough.
    fn let_go(&mut self) {
        let live = &mut self.live;
        self.pressed.retain(|&(hand, since, is_over)| {
            let is_done = is_over && since.elapsed().as_secs_f64() >= TAP;
            if is_done {
                live.set(hand, 0.0);
            }
            !is_done
        });
    }

    /// Goes on by so many seconds, or as far as it gets in the time of one picture.
    fn advance(&mut self, goal: f64, passed: f64, since: Instant) -> Result<f64, String> {
        let mut done = 0.0;
        let mut sums = vec![0.0; self.lights.len()];
        while done < goal && since.elapsed().as_secs_f64() < ROOM {
            let piece = self.piece.min(goal - done);
            let start = Instant::now();
            self.live.run(piece)?;
            done += piece;
            sums.iter_mut().zip(self.live.lights()).for_each(|(sum, l)| *sum += l.amps * piece);
            let took = start.elapsed().as_secs_f64().max(1e-7);
            if piece == self.piece || took > ROOM / 4.0 {
                let k = (ROOM / 4.0 / took).clamp(0.2, 2.0);
                self.piece = (piece * k).clamp(1e-9, FRAME);
            }
            let seen = self.live.seen();
            for ((_, track), volts) in self.probes.iter_mut().zip(&seen.volts) {
                seen.times.iter().zip(volts).for_each(|(t, v)| track.add(*t, *v));
            }
        }
        if done > 0.0 {
            let new = 1.0 - (-passed / EYE).exp();
            for (light, sum) in self.lights.iter_mut().zip(sums) {
                light.amps += (sum / done - light.amps) * new;
            }
            // Lamps with several colours in them change theirs.
            let colours = self.live.lights().iter().map(|l| l.colour);
            self.lights.iter_mut().zip(colours).for_each(|(light, c)| light.colour = c);
        }
        Ok(done)
    }

    fn shown(&mut self, pace: f64) -> Shown {
        self.listen();
        let live = &self.live;
        let time = live.time();
        // While it stands, all that is kept can be seen.
        let span = SPAN * if pace > 0.0 { pace } else { 1.0 };
        let volts = |i: usize| live.volts(NetId(i as u32)).map_or(f32::NAN, |v| v as f32);
        Shown {
            time,
            speed: 1.0,
            hands: live.hands(),
            pins: live.pins(),
            workers: self.workers.clone(),
            lights: self.lights.clone(),
            volts: (0..self.nets).map(volts).collect(),
            probes: self
                .probes
                .iter_mut()
                .map(|(net, track)| {
                    track.forget(time - SPAN);
                    (*net, track.look(time, span))
                })
                .collect(),
            marks: live.marks(),
            screens: live.screens(),
            feels: live.feels(),
            motors: live.motors(),
            clashes: live.clashes(),
            warnings: live.warnings(),
            radio: live.has_wifi().then(|| Radio {
                settings: live.wifi().clone(),
                chips: live.wireless(),
                networks: live.networks(),
                wants: live.wanted().to_vec(),
            }),
            trouble: None,
        }
    }
}
