//! From an antenna on a board to the fields around it.

use crate::find::Antenna;
use ecad_advice::Advisor;
use ecad_board::{Board, Layer, NetId};
use ecad_fields::{Area, Copper, Far, Flat, Post, Run};
use ecad_geom::{MM, Nm, Pt, Rect, pt};
use ecad_poly::{Corners, Fit, PolySet, Polygon, simplify_ring};
use ecad_rules::Item;
use ecad_shape::item::Outlines;
use ecad_shape::polygon::Curves;
use ecad_signal::loss::Surface;
use ecad_sim::Complex;
use ecad_wave::Line;
use ecad_wave::dense::exp;
use ecad_wave::touchstone::{impedance, reflection};
use std::f64::consts::PI;

/// A wall of a case beside the board, such as its lid.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Case {
    /// From the board to the wall, in millimetres.
    pub away: f64,
    pub thickness: f64,
    pub permittivity: f64,
    pub loss: f64,
}

impl Case {
    /// Of the plastic that most cases are made of (ABS).
    pub fn plastic(away: f64, thickness: f64) -> Case {
        Case { away, thickness, permittivity: 2.8, loss: 0.01 }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Options {
    /// The frequencies of interest, in hertz.
    pub from: f64,
    pub to: f64,
    /// The steps of the grid at the antenna, in millimetres. `None` for what its copper needs.
    pub step: Option<f64>,
    /// Beside the front and the back of the board.
    pub case: [Option<Case>; 2],
    pub surface: Surface,
    /// Where to tell what goes out into the air, in hertz. That takes some more time.
    pub listen: Vec<f64>,
}

/// An antenna with the board around it, ready to be calculated.
pub struct Model {
    pub flat: Flat,
    options: Options,
    line: Option<Line>,
    before: f64,
    /// What was left out or is only about right.
    pub remarks: Vec<String>,
}

/// What a network analyzer sees of an antenna.
#[derive(Clone, Debug)]
pub struct Seen {
    pub hertz: Vec<f64>,
    /// What comes back where the antenna begins, against 50 ohms.
    pub back: Vec<Complex>,
    pub cells: usize,
    pub steps: usize,
    /// How much of the signal was not followed to its end, in decibels.
    pub left: f64,
    /// What goes out into the air, for the frequencies of [`Options::listen`].
    pub far: Vec<Far>,
}

const OHMS: f64 = 50.0;
/// How exactly curves are followed.
const ERROR: Nm = 10_000;
/// How much of the board around the antenna counts, as part of the longest wave.
const REACH: f64 = 0.35;
/// Of the resistance of copper at 2.4 GHz, on both of its sides.
const ROUGH: f64 = 1.3;

const LIGHT: f64 = 2.997_924_58e11;

pub(crate) fn mm(v: Nm) -> f64 {
    f64::from(v) / f64::from(MM)
}

pub(crate) fn nm(v: f64) -> Nm {
    (v * f64::from(MM)).round() as Nm
}

pub(crate) fn areas(set: &PolySet) -> Vec<Area> {
    let ring = |r: &Vec<Pt>| r.iter().map(|p| [mm(p.x), mm(p.y)]).collect();
    let one = |p: &Polygon| Area { outline: ring(&p.outline), holes: p.holes.iter().map(ring).collect() };
    set.polygons.iter().map(one).collect()
}

pub(crate) fn rectangle(r: Rect) -> PolySet {
    Polygon::new(vec![r.min, pt(r.max.x, r.min.y), r.max, pt(r.min.x, r.max.y)]).into()
}

impl Model {
    pub fn new(advisor: &Advisor, board: &Board, antenna: &Antenna, options: Options) -> Result<Model, String> {
        let layers = advisor.layers();
        let stack = &advisor.lines.stack;
        let outlines = Outlines::without_rules(board, ERROR);
        let curves = Curves { max_error: ERROR, fit: Fit::Inside };
        let mut remarks = Vec::new();
        // The heights of the copper, from the back up.
        let below: Vec<f64> = stack.between.iter().map(|b| b.height()).collect();
        let height = |layer: usize| below[layer.min(below.len())..].iter().sum::<f64>();
        let outline = ecad_shape::closed::board_area(board, ERROR).area;
        if outline.is_empty() {
            return Err("the board has no closed outline".to_owned());
        }
        let feed = &antenna.feed;
        let own_part = antenna.part.map(|p| &board.footprints[p as usize]);
        let is_own_part = |i: &Item| {
            own_part.is_some_and(|p| i.footprint().is_some_and(|f| std::ptr::eq(f, p)))
        };
        // What belongs to the antenna, on each layer.
        let mut own: Vec<PolySet> = vec![PolySet::new(); layers.len()];
        for &s in &antenna.own {
            let s = &antenna.wiring.stretches[s];
            let layer = layers.iter().position(|l| *l == s.place.layer).unwrap_or(0);
            own[layer].append(track(s.points[0], s.sizes[0], feed.at, feed.along, curves));
        }
        for (l, &layer) in layers.iter().enumerate() {
            for i in outlines.on(layer) {
                let is_own = match i {
                    Item::Shape(_, _) => is_own_part(&i),
                    Item::Pad(_, p) => is_own_part(&i) && p.net == antenna.net && outlines.has_copper(i, layer),
                    Item::Zone(_, z) => z.net == antenna.net,
                    _ => false,
                };
                if is_own {
                    own[l].append(outlines.polygons(i, layer, 0, Fit::Inside));
                }
            }
            own[l].simplify();
        }
        let all = own.iter().filter(|o| !o.is_empty()).map(PolySet::bounds).fold(Rect::EMPTY, Rect::union);
        let longest = LIGHT / options.from;
        let whole = outline.bounds();
        let around = all.grown(nm((REACH * longest).min(500.0)));
        let is_cut = !around.contains(whole.min) || !around.contains(whole.max);
        let window = rectangle(around);
        let mut insulation = outline;
        insulation.intersect(&window);
        if is_cut {
            let r = insulation.bounds();
            let size = [r.max.x - r.min.x, r.max.y - r.min.y].map(|v| mm(v).round());
            remarks.push(format!("Of this large board, {} by {} mm around the antenna count", size[0], size[1]));
        }
        let narrowest = narrowest(&own, feed.width);
        let widest = LIGHT / options.to / 60.0;
        let step = options.step.unwrap_or_else(|| (0.6 * narrowest).clamp(0.2, 0.5).min(widest));
        let mut copper = Vec::new();
        let mut has_ground = false;
        for (l, &layer) in layers.iter().enumerate() {
            let mut rest = PolySet::new();
            for i in outlines.on(layer) {
                let net = match i {
                    Item::Pad(..) | Item::Via(_) if !outlines.has_copper(i, layer) => continue,
                    Item::Pad(_, p) => p.net,
                    Item::Track(t) => t.net,
                    Item::Via(v) => v.net,
                    Item::Zone(_, z) => z.net,
                    Item::Shape(_, _) if !is_own_part(&i) => NetId::NONE,
                    _ => continue,
                };
                if net != antenna.net {
                    let all = outlines.polygons(i, layer, 0, Fit::Inside);
                    if all.bounds().touches(&around) {
                        rest.append(all);
                    }
                }
            }
            rest.intersect(&window);
            has_ground |= rest.area() > 25.0 * f64::from(MM).powi(2);
            // Narrow gaps between tracks, pads and areas are none for these waves.
            let narrow = nm(0.4 * step.max(0.4));
            let mut joined = rest.clone();
            joined.inflate_joined(narrow, Corners::ChamferAcute, ERROR);
            joined.inflate(-narrow, Corners::ChamferAcute, ERROR);
            let mut room = own[l].clone();
            room.inflate_joined(nm(0.35), Corners::ChamferAcute, ERROR);
            joined.subtract(&room);
            rest.union(&joined);
            tidy(&mut rest, step);
            let mut all = own[l].clone();
            all.append(rest);
            all.simplify();
            if !all.is_empty() {
                copper.push(Copper { height: height(l), areas: areas(&all) });
            }
        }
        if !has_ground {
            return Err("there is no copper area for it to work against; are the areas filled?".to_owned());
        }
        let mut posts = Vec::new();
        let place = |layer: Layer| layers.iter().position(|l| *l == layer);
        let mut post = |at: Pt, from: usize, to: usize| {
            if around.contains(at) {
                posts.push(Post { at: [mm(at.x), mm(at.y)], from: height(from), to: height(to) });
            }
        };
        for v in board.vias.iter().filter(|v| v.net != antenna.net) {
            if let (Some(a), Some(b)) = (place(v.top), place(v.bottom)) {
                post(v.position, a, b);
            }
        }
        for b in antenna.wiring.barrels.iter() {
            if own.iter().any(|o| o.contains(b.at)) {
                post(b.at, b.layers[0], b.layers[1]);
            }
        }
        for f in &board.footprints {
            for p in f.pads.iter().filter(|p| p.net != antenna.net) {
                if p.drill.is_some() && p.layers.contains(Layer::F_CU) && p.layers.contains(Layer::B_CU) {
                    post(p.position, 0, layers.len() - 1);
                }
            }
        }
        let top = height(0);
        let mut plies: Vec<ecad_fields::Layer> = Vec::new();
        for (i, b) in stack.between.iter().enumerate() {
            let thick = b.height();
            // As capacitors one after the other.
            let (series, losses) = b.sheets.iter().fold((0.0, 0.0), |(s, l), sheet| {
                (s + sheet.height / sheet.permittivity, l + sheet.height / sheet.permittivity * sheet.loss)
            });
            let (from, to) = (height(i + 1), height(i));
            let shape = areas(&insulation);
            plies.push(ecad_fields::Layer { shape, from, to, permittivity: thick / series, loss: losses / series });
        }
        for (case, is_front) in options.case.iter().zip([true, false]) {
            if let Some(c) = case {
                let (a, b) = (c.away, c.away + c.thickness);
                let (from, to) = if is_front { (top + a, top + b) } else { (-b, -a) };
                let r = insulation.bounds().grown(nm(2.0));
                let shape = areas(&rectangle(r));
                plies.push(ecad_fields::Layer { shape, from, to, permittivity: c.permittivity, loss: c.loss });
            }
        }
        // From the plane next to it up to the line.
        let plane = [feed.place.back, feed.place.front].into_iter().flatten().filter_map(place);
        let near = |l: &usize| nm((height(*l) - height(feed.layer)).abs());
        let plane = plane.min_by_key(near).ok_or("there is no ground under the line that leads to it")?;
        let inner = [0, 1].map(|d| mm([feed.at.x, feed.at.y][d]) - feed.along[d] * step / 3.0);
        let half = (feed.width / 2.0 - step / 3.0).max(0.0);
        let across = [feed.along[1].abs(), feed.along[0].abs()];
        let is_straight = across[0] < 0.02 || across[1] < 0.02;
        let half = if is_straight { across.map(|a| a * half) } else { [half / 2.0; 2] };
        let middle = (options.from * options.to).sqrt();
        // Sheets have two sides.
        let square = ROUGH * (PI * middle * 4e-7 * PI * options.surface.resistivity).sqrt() / 2.0;
        let flat = Flat {
            layers: plies,
            copper,
            posts,
            feeds: vec![ecad_fields::Feed {
                from: [inner[0], inner[1], height(plane)],
                to: [inner[0], inner[1], height(feed.layer)],
                half,
                ohms: OHMS,
            }],
            near: [[mm(all.min.x), mm(all.min.y)], [mm(all.max.x), mm(all.max.y)]],
            steps: [step, (3.0 * step).min(1.5).min(2.0 * widest)],
            hertz: [options.from, options.to],
            square,
        };
        let line = Line::of(&advisor.lines, &feed.place, &[nm(feed.width)], options.surface);
        Ok(Model { flat, options, line, before: feed.before, remarks })
    }

    /// Follows the fields until nothing is left of them. `goes_on` is asked now and then, with the time in the
    /// fields in seconds.
    pub fn solve(&self, goes_on: &mut dyn FnMut(f64) -> bool) -> Seen {
        let (from, to) = (self.options.from, self.options.to);
        let mut run = Run::new(&self.flat.scene(), 0, from, to);
        if !self.options.listen.is_empty() {
            run.listen(&self.options.listen);
        }
        run.settle(if self.options.listen.is_empty() { 40.0 } else { 30.0 }, goes_on);
        const COUNT: usize = 401;
        let hertz: Vec<f64> = (0..COUNT).map(|i| from + (to - from) * i as f64 / (COUNT - 1) as f64).collect();
        let answer = run.answer(&hertz);
        let back = hertz.iter().zip(&answer.out[0]).map(|(&f, &r)| self.at_antenna(f, r)).collect();
        Seen { hertz, back, cells: run.cells(), steps: answer.steps, left: answer.left, far: run.far() }
    }

    /// Takes the piece of line off again that lies between the feed and the antenna.
    fn at_antenna(&self, hertz: f64, back: Complex) -> Complex {
        let Some(line) = &self.line else { return back };
        let (ohms, turn) = line.at(hertz).single();
        let seen = impedance(back, OHMS);
        let own = (seen - ohms) / (seen + ohms);
        let way = turn * Complex::from(2.0 * self.before * 1e-3);
        let own = own * exp(way);
        let load = ohms * (Complex::from(1.0) + own) / (Complex::from(1.0) - own);
        reflection(load, OHMS)
    }
}

/// A piece of track. The one that the feed is on ends there.
fn track(ends: [Pt; 2], width: Nm, feed: Pt, along: [f64; 2], curves: Curves) -> PolySet {
    let far = |p: Pt| f64::from(p.x - feed.x) * along[0] + f64::from(p.y - feed.y) * along[1];
    let mut out = curves.track(ends[0], ends[1], width);
    let near = 3.0 * f64::from(width).max(f64::from(MM));
    let is_there = ends.iter().any(|&p| far(p) > -1000.0) && ecad_poly::Segment { a: ends[0], b: ends[1] }.distance_to(feed) < 2000;
    if is_there {
        // Beyond the feed, all is cut off.
        let side = [-along[1], along[0]];
        let at = |a: f64, s: f64| {
            pt(feed.x + (along[0] * a + side[0] * s) as Nm, feed.y + (along[1] * a + side[1] * s) as Nm)
        };
        let long = near + ends[0].distance(ends[1]);
        out.subtract(&Polygon::new(vec![at(0.0, -near), at(long, -near), at(long, near), at(0.0, near)]).into());
    }
    out
}

/// The narrowest piece of the antenna, in millimetres.
fn narrowest(own: &[PolySet], line: f64) -> f64 {
    let mut width: f64 = 1.0;
    for set in own.iter().filter(|s| !s.is_empty()) {
        let area = set.area();
        // How much is left of it when it gets narrower tells how wide most of it is.
        for tenth in [2, 3, 4, 6, 8] {
            let by = f64::from(tenth) / 10.0;
            let mut less = set.clone();
            less.inflate(-nm(by / 2.0), Corners::AllowAcute, ERROR);
            if less.area() < 0.12 * area {
                width = width.min(by);
                break;
            }
        }
    }
    width.max(line.min(0.3))
}

/// Takes away what is too small to matter: corners, holes and pieces.
fn tidy(set: &mut PolySet, step: f64) {
    let small = |r: &Vec<Pt>, size: f64| {
        let r = Rect::of(r.iter().copied());
        mm(r.max.x - r.min.x).max(mm(r.max.y - r.min.y)) < size
    };
    set.polygons.retain(|p| !small(&p.outline, 2.0 * step));
    for p in &mut set.polygons {
        p.holes.retain(|h| !small(h, 2.0 * step));
        for r in p.rings_mut() {
            *r = simplify_ring(r, nm(0.05 * step));
        }
    }
    set.simplify();
}
