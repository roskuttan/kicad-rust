//! The running board on a thread of its own: it keeps up with the clock at the wall, takes what
//! hands do, and tells what is seen some sixty times a second.

use super::scope::{SPAN, Seen, Track};
use crate::app::Wake;
use ecad_bench::{Bench, Hand, Live, Loose, Settings, Told, Touch, Work, all_pins, filled};
use ecad_board::{Board, NetId};
use ecad_compute::Compute;
use ecad_intent::Intent;
use ecad_roles::{Drawn, Roles};
use ecad_rules::{NoShapes, Rules};
use ecad_schematic::Design;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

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

/// What the window wants.
pub(crate) enum Order {
    Set(usize, f64),
    Tell(usize, Told),
    /// Puts probes on these nets, and on no others.
    Watch(Vec<NetId>),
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

/// The board at one moment.
#[derive(Clone, PartialEq, Default, Debug)]
pub struct Shown {
    /// Seconds since it was plugged in.
    pub time: f64,
    /// What it manages of the pace that is asked for, up to 1.
    pub speed: f64,
    pub hands: Vec<Hand>,
    pub pins: Vec<Loose>,
    pub lights: Vec<Shine>,
    /// Of each net. Not a number where nothing is known.
    pub volts: Vec<f32>,
    pub probes: Vec<(NetId, Seen)>,
    /// Chips that take current and do nothing else.
    pub idle: Vec<u32>,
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
            && self.trouble == other.trouble
            && self.lights.iter().zip(&other.lights).all(|(a, b)| near(a.amps, b.amps))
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

struct Out {
    last: Arc<Mutex<Option<Shown>>>,
    wake: Wake,
}

impl Out {
    fn tell(&self, shown: Shown) {
        *self.last.lock().unwrap_or_else(PoisonError::into_inner) = Some(shown);
        (self.wake)();
    }
}

struct Runner {
    live: Live,
    nets: usize,
    probes: Vec<(NetId, Track)>,
    lights: Vec<Shine>,
    idle: Vec<u32>,
    /// When buttons were pressed, and which are let go again since.
    pressed: Vec<(usize, Instant, bool)>,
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
        let idle = live.idle.clone();
        let shine = |l: &ecad_bench::Light| Shine { part: l.part, colour: l.colour, amps: 0.0 };
        let mut runner = Runner {
            lights: live.lights().iter().map(shine).collect(),
            live,
            nets: board.nets.len(),
            probes: Vec::new(),
            idle,
            pressed: Vec::new(),
            piece: FRAME / 16.0,
        };
        runner.watch(start.probes);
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
            Order::Watch(nets) => self.watch(nets),
            Order::Pace(_) => {}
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
        }
        Ok(done)
    }

    fn shown(&mut self, pace: f64) -> Shown {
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
            idle: self.idle.clone(),
            trouble: None,
        }
    }
}
