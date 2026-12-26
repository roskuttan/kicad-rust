//! What tracks should measure: compares the impedance along fast signals with the wanted one, and
//! says how wide a track should be before it is drawn.

use crate::Advisor;
use crate::around;
use crate::picture::Piece;
use crate::signal::{DELAY, FLAW, Net, Path};
use crate::text::{capital, number, size};
use ecad_board::{Layer, NetId};
use ecad_geom::{MM, Nm, Rect};
use ecad_guide::{Basis, Fix, Level, Mark, Tip};
use ecad_intent::{Source, Wanted};
use ecad_roles::NetKind;
use ecad_sexpr::NodeId;
use ecad_shape::Tree;
use ecad_signal::Place;
use ecad_signal::current::Bar;
use ecad_stackup::Purpose;

/// How much warmer than the board a supply track may get, in degrees.
pub(crate) const WARMING: f64 = 10.0;
/// The widest track worth proposing.
const WIDEST: Nm = 3 * MM;
/// The widest gap of a pair. Some classes have millimetres there so that nobody takes it.
const FARTHEST: Nm = MM;

/// The sizes to draw a track with.
#[derive(Clone, PartialEq, Debug)]
pub struct Sizing {
    pub width: Nm,
    /// Between the lines of a pair.
    pub gap: Option<Nm>,
    pub reason: Reason,
}

/// Gaps of a pair to choose from.
const GAPS: [Nm; 9] = [90_000, 100_000, 125_000, 150_000, 175_000, 200_000, 250_000, 300_000, 350_000];
/// A gap that every maker gets right.
const EASY: Nm = 150_000;
/// How far off the impedance of a line may be, as makers do not promise more either.
const NEAR: f64 = 0.1;

/// Sizes that give a line the impedance it wants on a layer.
#[derive(Clone, PartialEq, Debug)]
pub struct Fit {
    pub width: Nm,
    /// Between the lines of a pair.
    pub gap: Option<Nm>,
    /// What it really is, between the lines for a pair.
    pub ohms: f64,
    /// In picoseconds for each millimetre.
    pub delay: f64,
    /// The nearest plane.
    pub over: Option<Layer>,
}

impl Fit {
    /// For people, such as "0.121 mm with 0.125 mm between the lines".
    pub fn size(&self) -> String {
        let mm = |nm: Nm| f64::from(nm) / 1e6;
        let gap = self.gap.map(|g| format!(" with {:.3} mm between the lines", mm(g)));
        format!("{:.3} mm{}", mm(self.width), gap.unwrap_or_default())
    }
}

/// Where sizes come from.
#[derive(Clone, PartialEq, Debug)]
pub enum Reason {
    /// The net class, as nothing asks for more.
    Class,
    /// The board has sizes for this impedance and layer in its settings.
    Profile,
    /// A rule with this name asks for it.
    Rule(String),
    /// They give this impedance over the ground or supply on `over`.
    Ohms { ohms: f64, bus: &'static str, over: Option<Layer> },
    /// The supply can give this current, which warms such a track by so many degrees.
    Amps { amps: f64, degrees: f64 },
}

impl Reason {
    /// In a few words. `name` gives the names of layers.
    pub fn says(&self, name: impl Fn(Layer) -> String) -> String {
        match self {
            Reason::Class => "From the net class".to_owned(),
            Reason::Profile => "From the impedance table of the board".to_owned(),
            Reason::Rule(name) => format!("From the rule {name}"),
            Reason::Ohms { ohms, bus, over } => {
                let over = over.map_or(String::new(), |l| format!(" over {}", name(l)));
                match *bus {
                    "signal" => format!("{ohms} Ω{over}"),
                    bus => format!("{ohms} Ω for {bus}{over}"),
                }
            }
            Reason::Amps { amps, degrees } => format!("{amps} A warm it by {degrees} °C"),
        }
    }
}

/// A place along a path.
pub(crate) struct Step {
    pub length: f64,
    pub ohms: f64,
    /// To the other line of the pair.
    gap: Option<Nm>,
    /// The path it is on.
    path: usize,
}

impl Advisor {
    /// The width for a new track of a net on a layer, and the gap for a pair.
    ///
    /// Works before anything is poured: then the layer next to it counts as ground. The first
    /// question about a layer can take a tenth of a second, the next ones are remembered.
    pub fn sizes(&self, net: NetId, layer: Layer) -> Sizing {
        let Some(ruled) = self.ruled.get(&(net, layer)) else {
            return self.sizes_without(None, net, layer);
        };
        let mut sizing = match ruled.width.best {
            Some(width) => {
                let gap = ruled.gap.best.unwrap_or(self.room.sizes(net).pair_gap);
                let gap = self.intent.net(net).partner.map(|_| gap);
                Sizing { width, gap, reason: Reason::Rule(ruled.name.clone()) }
            }
            None => self.sizes_without(ruled.gap.best, net, layer),
        };
        let width = ruled.width.clamp(sizing.width);
        let gap = sizing.gap.map(|g| ruled.gap.clamp(g));
        if (width, gap) != (sizing.width, sizing.gap) {
            sizing = Sizing { width, gap, reason: Reason::Rule(ruled.name.clone()) };
        }
        sizing
    }

    /// The sizes without regard to rules about widths, for a pair with this gap.
    fn sizes_without(&self, gap: Option<Nm>, net: NetId, layer: Layer) -> Sizing {
        let mut class = *self.room.sizes(net);
        class.pair_gap = gap.unwrap_or(class.pair_gap);
        let it = self.intent.net(net);
        let is_pair = it.partner.is_some();
        let (width, gap) =
            if is_pair { (class.pair_width, Some(class.pair_gap)) } else { (class.width, None) };
        let plain = Sizing { width, gap, reason: Reason::Class };
        if let Some(&(width, gap)) = self.profiles.get(&(net, layer)) {
            return Sizing { width, gap: is_pair.then_some(gap), reason: Reason::Profile };
        }
        if it.kind == NetKind::Supply || it.amps.is_some() {
            let Some(amps) = &it.amps else { return plain };
            let bar = Bar {
                width: 1.0,
                thickness: self.lines.stack.thickness(layer),
                is_inner: !matches!(layer, Layer::F_CU | Layer::B_CU),
            };
            // In steps of 0.05 mm, as people do.
            let needed = (bar.width_for(amps.amps, WARMING) * 20.0).ceil() * 50_000.0;
            let reason = Reason::Amps { amps: amps.amps, degrees: WARMING };
            return Sizing { width: width.max(needed as Nm), gap: None, reason };
        }
        let Some(wanted) = &it.ohms else { return plain };
        let ohms = wanted.ohms.ohms;
        let Some(place) = self.usual_place(net, layer) else { return plain };
        let over = [place.front, place.back].into_iter().flatten();
        let over = over.min_by(|a, b| {
            let to = |l: &Layer| self.lines.stack.distance(layer, *l).unwrap_or(f64::MAX);
            to(a).total_cmp(&to(b))
        });
        let reason = Reason::Ohms { ohms, bus: it.bus.needs().name, over };
        let range = self.least_width..=WIDEST;
        if !is_pair {
            let width = self.lines.width_for(&place, ohms, range);
            return width.map_or(plain, |width| Sizing { width, gap: None, reason });
        }
        // Lines far wider than the gap between them hardly couple, and lines at the least width
        // need a wider gap.
        let is_near = |gap: &Nm| *gap <= FARTHEST;
        for gap in [class.pair_gap, class.clearance].into_iter().filter(is_near) {
            let width = self.lines.pair_width_for(&place, ohms, gap, range.clone());
            if let Some(width) = width.filter(|&w| w <= 4 * gap.max(MM / 5)) {
                return Sizing { width, gap: Some(gap), reason };
            }
        }
        let narrow = self.least_width;
        let gap = self.lines.pair_gap_for(&place, ohms, narrow, class.clearance..=FARTHEST);
        gap.map_or(plain, |gap| Sizing { width: narrow, gap: Some(gap), reason })
    }

    /// Whether tracks go on a copper layer, as it is no plane.
    pub fn has_tracks(&self, layer: Layer) -> bool {
        let Some(i) = self.picture.place(layer) else { return false };
        let is_outer = i == 0 || i + 1 == self.picture.layers.len();
        let is_plane = match self.picture.is_plane.contains(&true) {
            true => self.picture.is_plane[i],
            false => self.planned[i] != Purpose::Tracks,
        };
        is_outer || !is_plane
    }

    /// The sizes that give a net `ohms` on a layer, whatever its class says now. `None` if the layer
    /// is a plane, or if no usual track comes within ten per cent there. `least` are the smallest
    /// width and gap.
    ///
    /// The gap of a pair is as wide as its lines or 0.15 mm. With a smaller one, the least error in
    /// it changes the impedance; a wider one takes room and makes the lines wider.
    pub fn fit(&self, net: NetId, layer: Layer, ohms: f64, least: [Nm; 2]) -> Option<Fit> {
        let place = self.usual_place(net, layer).filter(|_| self.has_tracks(layer))?;
        let over = [place.front, place.back].into_iter().flatten().min_by(|a, b| {
            let to = |l: &Layer| self.lines.stack.distance(layer, *l).unwrap_or(f64::MAX);
            to(a).total_cmp(&to(b))
        });
        let widths = least[0]..=WIDEST;
        let is_near = |is: &f64| (is / ohms - 1.0).abs() <= NEAR;
        if self.intent.net(net).partner.is_none() {
            let width = self.lines.width_for(&place, ohms, widths).unwrap_or(least[0]);
            let line = self.lines.single(&place, width)?;
            let fit = Fit { width, gap: None, ohms: line.ohms, delay: line.delay, over };
            return Some(fit).filter(|f| is_near(&f.ohms));
        }
        let width = |gap: &Nm| self.lines.pair_width_for(&place, ohms, *gap, widths.clone());
        let gaps = GAPS.into_iter().filter(|&g| g >= least[1]);
        let mut fits = gaps.filter_map(|gap| Some((width(&gap)?, gap)));
        let best = fits.find(|&(width, gap)| gap >= width.min(EASY));
        let (width, gap) = best.unwrap_or((least[0], (2 * least[0]).max(least[1])));
        let pair = self.lines.pair(&place, width, gap)?;
        let fit = Fit { width, gap: Some(gap), ohms: pair.differential, delay: pair.delay, over };
        Some(fit).filter(|f| is_near(&f.ohms))
    }

    /// The planes that a new track on a layer has around it.
    fn usual_place(&self, net: NetId, layer: Layer) -> Option<Place> {
        let layers = &self.picture.layers;
        let i = self.picture.place(layer)?;
        let is_plane = |l: &usize| self.picture.is_plane[*l];
        let around = |is_plane: &dyn Fn(&usize) -> bool| {
            ((0..i).rev().find(is_plane), (i + 1..layers.len()).find(is_plane))
        };
        let (mut front, mut back) = around(&is_plane);
        if front.is_none() && back.is_none() {
            (front, back) = around(&|l| self.planned.get(*l).is_some_and(|p| *p != Purpose::Tracks));
        }
        if front.is_none() && back.is_none() {
            front = i.checked_sub(1);
            back = (i + 1 < layers.len()).then_some(i + 1);
        }
        // With two layers, ground is poured around the tracks as well.
        let beside =
            (layers.len() == 2 || self.picture.is_plane[i]).then(|| self.room.sizes(net).clearance);
        let at = |l: Option<usize>| l.map(|l| layers[l]);
        Some(Place {
            layer,
            front: at(front),
            back: at(back),
            beside: beside.map(|b| snap(b, 1.12)),
        })
    }

    fn ohms(&self, place: &Place, width: Nm, gap: Option<Nm>, is_pair: bool) -> Option<f64> {
        match gap {
            Some(gap) => Some(self.lines.pair(place, width, snap(gap, 1.06))?.differential),
            None => Some(self.lines.single(place, width)?.ohms * if is_pair { 2.0 } else { 1.0 }),
        }
    }

    /// The impedance along the tracks of a net, one place after the other.
    pub(crate) fn steps(&self, net: &Net<'_>, paths: &[Path], wanted: f64) -> Option<Vec<Step>> {
        let mut along = Vec::new();
        let pieces = net.partner.map_or(&[][..], |p| p.pieces);
        let boxes: Vec<Rect> = pieces.iter().map(|p| Rect::of([p.a, p.b])).collect();
        let tree = Tree::new(&boxes);
        for (number, path) in paths.iter().enumerate() {
            let place = path.around.place(&self.picture);
            let count = (path.run.length / 0.5).ceil().clamp(1.0, 400.0) as usize;
            let length = path.run.length / count as f64;
            let width = path.run.width;
            let ruled = self.ruled.get(&(net.net, path.run.layer));
            let ruled = ruled.filter(|r| r.width.is_met_by(width));
            // Farther apart, the two hardly see each other.
            let most = 3 * width.max(MM / 5);
            for i in 0..count {
                let (at, _) = around::at_place(&path.run.points, (i as f64 + 0.5) * length)?;
                let mut gap = None;
                tree.visit(&Rect::of([at]).grown(most + 3 * width), |i| {
                    let p = &pieces[i];
                    if p.layer == path.around.layer {
                        let here = p.distance(at) as Nm - (p.width + width) / 2;
                        gap = Some(gap.map_or(here, |g: Nm| g.min(here)));
                    }
                    true
                });
                let gap = gap.filter(|&g| g > 0 && g < most);
                let follows_rule = ruled
                    .is_some_and(|r| gap.map_or(net.partner.is_none(), |g| r.gap.is_met_by(g)));
                let ohms = match follows_rule {
                    true => wanted,
                    false => self.ohms(&place, width, gap, net.partner.is_some())?,
                };
                along.push(Step { length, ohms, gap, path: number });
            }
        }
        Some(along)
    }

    /// Compares the impedance along a net with the wanted one. Tells it for the positive line of a
    /// pair only.
    pub(crate) fn mismatch(&self, net: &Net<'_>, paths: &[Path]) -> Option<Tip> {
        let it = self.intent.net(net.net);
        let wanted = it.ohms.as_ref()?;
        if it.partner.is_some() && (!it.is_positive || net.partner.is_none())
            || self.guesses_stack()
        {
            return None;
        }
        let ohms = &wanted.ohms;
        let steps = self.steps(net, paths, ohms.ohms)?;
        // Pins and fan-outs always have short breaks of a few millimetres.
        let window = (it.bus.needs().edge / (2.0 * DELAY)).max(5.0);
        let along: Vec<(f64, f64)> = steps.iter().map(|s| (s.length, s.ohms)).collect();
        let worst = worst_stretch(&along, ohms.ohms, window)?;
        let bound = if worst.ohms > ohms.ohms { ohms.to } else { ohms.from };
        let allowed = ((bound - ohms.ohms) / (bound + ohms.ohms)).abs();
        if worst.part <= FLAW.max(allowed * 1.1) {
            return None;
        }
        let whose = match &wanted.source {
            Source::Class(name) => format!("The net class {name}"),
            Source::Bus(bus) => capital(bus.needs().name),
        };
        let mut says =
            format!("{whose} wants {} to {} Ω.", number(ohms.from, 0), number(ohms.to, 0));
        let better = self.better(net, paths, &steps, wanted, worst.at);
        let sizes = better.as_ref().map(|b| (b.width, b.gap)).or_else(|| {
            let s = self.sizes(net.net, paths[steps[worst.at].path].run.layer);
            matches!(s.reason, Reason::Ohms { .. }).then_some((s.width, s.gap))
        });
        if let Some((width, gap)) = sizes {
            let layer = paths[steps[worst.at].path].run.layer.name();
            says += &match gap {
                Some(gap) => format!(
                    " On {layer}, tracks {} wide with {} between them have it.",
                    size(width),
                    size(gap)
                ),
                None => format!(" On {layer}, a track {} wide has it.", size(width)),
            };
        }
        let who = match net.partner {
            Some(p) => format!("{} and {} have", self.name(net.net), self.name(p.net)),
            None => format!("{} has", self.name(net.net)),
        };
        let [is, wanted] = [worst.ohms, ohms.ohms].map(|v| number(v, 0));
        let title = format!("{who} {is} Ω instead of {wanted} Ω");
        let run = &paths[steps[worst.at].path].run;
        let tip = Tip::new("impedance", Level::Advice, title).says(says).basis(Basis::Calculated);
        let tip = tip.lesson(if net.partner.is_some() { "pairs" } else { "impedance" });
        let own = paths.iter().flat_map(|p| p.run.tracks.clone());
        let tip = tip.about(own).marks(vec![Mark::line(run.points.clone()).on(run.layer)]);
        Some(Tip { fix: better.and_then(|b| b.fix), ..tip })
    }

    /// The width that would be right where the worst of it is, with the middles of the tracks where
    /// they are.
    fn better(
        &self,
        net: &Net<'_>,
        paths: &[Path],
        steps: &[Step],
        wanted: &Wanted,
        worst: usize,
    ) -> Option<Better> {
        let right = |number: usize| {
            let path = &paths[number];
            let place = path.around.place(&self.picture);
            let ohms = wanted.ohms.ohms;
            let least = self.least_width;
            if net.partner.is_none() {
                let width = self.lines.width_for(&place, ohms, least..=WIDEST)?;
                return Some((width, None));
            }
            let mut gaps: Vec<Nm> =
                steps.iter().filter(|s| s.path == number).filter_map(|s| s.gap).collect();
            gaps.sort_unstable();
            let apart = gaps.get(gaps.len() / 2)? + path.run.width;
            let most = apart - self.room.sizes(net.net).clearance;
            let width = (most > least)
                .then(|| self.lines.pair_width_at(&place, ohms, apart, least..=most))??;
            Some((width, Some(apart - width)))
        };
        let (width, gap) = right(steps[worst].path)?;
        let mut better = Better { width, gap, fix: None };
        // The same change for all of the net that is as wrong as this.
        let first = &paths[steps[worst].path];
        let alike = |p: &&Path| p.run.layer == first.run.layer && p.run.width == first.run.width;
        let mut pieces: Vec<Piece> = Vec::new();
        let mut nodes: Vec<NodeId> = Vec::new();
        let mut nets = vec![net.net];
        for path in paths.iter().filter(alike) {
            nodes.extend(&path.run.tracks);
            pieces.extend(path.run.points.windows(2).map(|p| Piece {
                net: net.net,
                layer: path.around.layer,
                a: p[0],
                b: p[1],
                width: path.run.width,
            }));
        }
        if let Some(partner) = net.partner {
            nets.push(partner.net);
            let alike = |t: &&Piece| t.layer == first.around.layer && t.width == first.run.width;
            pieces.extend(partner.pieces.iter().filter(alike));
            let tracks = &self.picture.tracks[partner.net.0 as usize];
            let alike =
                tracks.iter().filter(|t| t.layer == first.run.layer && t.width == first.run.width);
            nodes.extend(alike.map(|t| t.node));
        }
        let fits = |p: &Piece| self.room.takes_width(p, first.run.layer, width, &nets);
        if width < first.run.width || pieces.iter().all(fits) {
            let label =
                format!("Make {} {} wide", if gap.is_some() { "both" } else { "it" }, size(width));
            better.fix = Some(Fix::board(&label, move |e| {
                nodes.iter().try_for_each(|&n| e.set_width(n, width))
            }));
        }
        Some(better)
    }
}

struct Better {
    width: Nm,
    gap: Option<Nm>,
    /// Only if there is room for it.
    fix: Option<Fix>,
}

/// Rounds in even ratios, so that what is about the same is calculated once.
pub(crate) fn snap(length: Nm, ratio: f64) -> Nm {
    let unit = 10_000.0;
    let steps = (f64::from(length.max(10_000)) / unit).ln() / ratio.ln();
    (unit * ratio.powf(steps.round()) / 1000.0).round() as Nm * 1000
}

struct Worst {
    /// Of the signal, thrown back.
    part: f64,
    ohms: f64,
    /// The step in the middle of it.
    at: usize,
}

/// How much of a signal a stretch with the wrong impedance throws back, and the impedance there.
///
/// An edge of `window` length (there and back) sees the mean over that length.
fn worst_stretch(along: &[(f64, f64)], wanted: f64, window: f64) -> Option<Worst> {
    let thrown = |ohms: f64| (ohms - wanted) / (ohms + wanted);
    let mut best: Option<Worst> = None;
    let (mut start, mut length, mut sum) = (0, 0.0, 0.0);
    for (i, &(step, ohms)) in along.iter().enumerate() {
        length += step;
        sum += step * thrown(ohms);
        while start < i && length - along[start].0 >= window {
            length -= along[start].0;
            sum -= along[start].0 * thrown(along[start].1);
            start += 1;
        }
        let part: f64 = (sum / window.max(length)).abs();
        if best.as_ref().is_none_or(|b| part > b.part) {
            let mean = sum / length;
            let ohms = wanted * (1.0 + mean) / (1.0 - mean);
            best = Some(Worst { part, ohms, at: (start + i) / 2 });
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_flaws_matter_less() {
        // 120 instead of 90 ohms throws back 14 %.
        let long = worst_stretch(&[(1.0, 120.0); 100], 90.0, 40.0).unwrap();
        assert!((long.part - 30.0 / 210.0).abs() < 1e-9 && (long.ohms - 120.0).abs() < 1e-6);
        let short = worst_stretch(&[(1.0, 120.0); 10], 90.0, 40.0).unwrap();
        assert!((short.part - 30.0 / 210.0 / 4.0).abs() < 1e-9);
        let mut mixed = vec![(1.0, 90.0); 50];
        mixed.extend([(1.0, 60.0); 40]);
        let worst = worst_stretch(&mixed, 90.0, 40.0).unwrap();
        assert!((worst.part - 0.2).abs() < 1e-9 && (worst.ohms - 60.0).abs() < 1e-6);
        assert!((50..90).contains(&worst.at));
    }

    #[test]
    fn rounds_in_even_ratios() {
        for v in [90_000, 150_000, 201_000, 1_300_000] {
            assert!((f64::from(snap(v, 1.06)) / f64::from(v) - 1.0).abs() < 0.035);
        }
        assert_eq!(snap(198_000, 1.06), snap(200_000, 1.06));
    }
}
