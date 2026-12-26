//! Pad numbers and net names, written on the copper once it is large enough on screen.

use crate::app::{App, DIMMED};
use crate::document::Target;
use crate::names;
use crate::theme::{self, Color, Over};
use crate::ui::Area;
use ecad_board::{Layer, NetId};
use ecad_geom::{Pt, Rect, pt, round};
use ecad_scene::{Source, Surface};
use std::collections::HashSet;

/// Letters below this size are not worth reading, in points.
const SMALLEST: f32 = 9.0;
const LARGEST: f32 = 26.0;
/// Height of a net's name on a track, times the track's width.
const FILL: f64 = 0.72;
const INK: Color = Color::of([1.0, 1.0, 1.0, 0.92]);
const DARK: Color = Color::of([0.1, 0.07, 0.08, 0.95]);

struct Label {
    at: [f32; 2],
    along: [f32; 2],
    text: String,
    size: f32,
    net: NetId,
    /// On something selected, which is drawn in a light colour.
    lit: bool,
}

impl App {
    pub(crate) fn labels(&mut self) {
        if self.shows_live() {
            // Those of probes are enough.
            return;
        }
        let mut labels = Vec::new();
        self.pad_labels(&mut labels);
        self.track_labels(&mut labels);
        let shown = self.focus();
        let (usual, lit) = if theme::is_dark(Over::Board) { (INK, DARK) } else { (DARK, INK) };
        for l in labels {
            // While some nets are shown, the names of others step back too.
            let dim = !shown.is_empty() && !shown.contains(&l.net);
            // What is selected is lighter than the rest on a dark ground, and darker on a light one.
            let ink = if dim {
                usual.fade(DIMMED)
            } else if l.lit {
                lit
            } else {
                usual
            };
            self.ui.label(l.at, l.along, &l.text, l.size, ink);
        }
    }

    /// The part of the board that is on screen.
    fn seen(&self) -> Rect {
        let [w, h] = self.camera.size();
        let corner = |p| {
            let [x, y] = self.camera.to_board(p);
            pt(round(x), round(y))
        };
        Rect::of([corner([0.0, 0.0]), corner([w, h])])
    }

    /// The copper layer that is not hidden by any other.
    fn top_copper(&self) -> Option<Layer> {
        let doc = self.doc.as_ref()?;
        let paints = doc.paints(self.camera.flipped());
        paints.iter().rev().find_map(|p| match p.surface {
            Surface::Layer(l) if l.is_copper() => Some(l),
            _ => None,
        })
    }

    /// A letter size in whole steps, so that few different ones are drawn.
    fn letter_size(&self, wanted: f64) -> Option<f32> {
        let k = self.ui.scale;
        let size = (wanted as f32 / k).min(LARGEST);
        (size >= SMALLEST).then(|| (size * k).floor())
    }

    fn pad_labels(&self, out: &mut Vec<Label>) {
        let (Some(doc), Some(top)) = (&self.doc, self.top_copper()) else { return };
        let (scale, seen) = (self.camera.scale(), self.seen());
        let selected: HashSet<Target> = doc.selection.iter().copied().collect();
        let moving = self.moving.as_ref().filter(|m| !m.copy);
        let least = (SMALLEST * self.ui.scale) as f64 / scale;
        for n in doc.wide_pads.iter().take_while(|n| n.width as f64 >= least) {
            let moves = moving.filter(|m| m.targets.contains(&Target::Part(n.index.0)));
            if moves.is_some_and(|m| !m.steps.is_empty()) {
                continue;
            }
            let by = moves.map_or(pt(0, 0), |m| m.by);
            if moves.is_some() || n.bounds.touches(&seen) {
                let fp = &doc.board.footprints[n.index.0 as usize];
                let p = &fp.pads[n.index.1 as usize];
                if !p.layers.contains(top) {
                    continue;
                }
                let copper = p.stack.on(top);
                let mut size = [copper.size.x as f64 * scale, copper.size.y as f64 * scale];
                if size[0].min(size[1]) < (SMALLEST * self.ui.scale) as f64 {
                    continue;
                }
                let at = (p.position + by).vec() + copper.offset.vec().rotated(p.angle);
                if !seen.contains(at.round()) {
                    continue;
                }
                let (mut sin, mut cos) = p.angle.sin_cos();
                if cos == 0.0 {
                    // A quarter turn only swaps the sides.
                    size.swap(0, 1);
                    (sin, cos) = (0.0, 1.0);
                }
                // Letters run along the pad, and are never upside down.
                let mut along = [cos * self.camera.side(), -sin];
                if size[1] > size[0] * 1.15 {
                    size.swap(0, 1);
                    along = [sin * self.camera.side(), cos];
                }
                let along = upright(along);
                let net = short(doc.net_name(p.net));
                let (f, i) = n.index;
                let lit = selected.contains(&Target::Part(f))
                    || doc.pad_item(f, i).is_some_and(|i| selected.contains(&Target::Item(i)));
                let place = self.camera.to_screen([at.x, at.y]);
                let two = !net.is_empty() && size[1] > (SMALLEST * 2.6 * self.ui.scale) as f64;
                let height = size[1] * if two { 0.38 } else { 0.6 };
                let mut line = |text: &str, wanted: f64, shift: f64| {
                    let letters = names::read(text).text.chars().count().max(1) as f64;
                    let fits = wanted.min(size[0] * 0.92 / (letters * 0.62));
                    if let Some(size) = self.letter_size(fits) {
                        // Down is a quarter turn from the direction of the text.
                        let at = [
                            (place[0] - along[1] as f64 * shift) as f32,
                            (place[1] + along[0] as f64 * shift) as f32,
                        ];
                        out.push(Label { at, along, text: text.to_owned(), size, net: p.net, lit });
                    }
                };
                if two {
                    line(&p.number, height, -size[1] * 0.2);
                    line(net, height * 0.8, size[1] * 0.22);
                } else {
                    line(&p.number, height, 0.0);
                }
            }
        }
    }

    fn on_pad(&self, layer: Layer, at: [f32; 2]) -> bool {
        let Some(doc) = &self.doc else { return false };
        let [x, y] = self.camera.to_board(at.map(f64::from));
        let mut found = false;
        doc.index.near(&doc.scene, Surface::Layer(layer), pt(round(x), round(y)), 0.0, |h| {
            found |= matches!(doc.item(h.item).source, Source::Pad { .. });
        });
        found
    }

    fn track_labels(&self, out: &mut Vec<Label>) {
        let (Some(doc), Some(top)) = (&self.doc, self.top_copper()) else { return };
        let (scale, seen) = (self.camera.scale(), self.seen());
        let k = self.ui.scale;
        let [w, h] = self.camera.size().map(|v| v as f32);
        let screen = Area::new(0.0, 0.0, w, h);
        let selected: HashSet<Target> = doc.selection.iter().copied().collect();
        let least = (SMALLEST * k) as f64 / FILL / scale;
        for n in doc.wide_tracks.iter().take_while(|n| n.width as f64 >= least) {
            if !n.bounds.touches(&seen) {
                continue;
            }
            let t = &doc.board.tracks[n.index.0 as usize];
            if t.layer != top {
                continue;
            }
            let Some(size) = self.letter_size(t.width as f64 * scale * FILL) else { continue };
            let on = |p: Pt| self.camera.to_screen([p.x as f64, p.y as f64]).map(|v| v as f32);
            let Some((a, b)) = inside(on(t.start), on(t.end), screen) else { continue };
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let length = dx.hypot(dy);
            let name = short(doc.net_name(t.net));
            let item = doc.first_track + n.index.0;
            let moves = self.moving.as_ref().filter(|m| !m.copy);
            let is_moved = |items: &[u32]| items.binary_search(&item).is_ok();
            if moves.is_some_and(|m| is_moved(&m.items))
                || self.ghost().is_some_and(|g| is_moved(g.hidden))
            {
                continue;
            }
            let lit = selected.contains(&Target::Item(item));
            let width = names::read(name).text.chars().count() as f32 * size * 0.62;
            if name.is_empty() || length < width + 8.0 * k {
                continue;
            }
            let along = upright([(dx / length) as f64, (dy / length) as f64]);
            // Pads have names of their own, so stay off them.
            let half = width / 2.0 / length;
            let place = [0.5, 0.25, 0.75].into_iter().find_map(|t| {
                if t < half || t > 1.0 - half {
                    return None;
                }
                let point = |t: f32| [a[0] + dx * t, a[1] + dy * t];
                let free = [t - half, t, t + half].into_iter().all(|t| !self.on_pad(top, point(t)));
                free.then(|| point(t))
            });
            if let Some(at) = place {
                out.push(Label { at, along, text: name.to_owned(), size, net: t.net, lit });
            }
        }
    }
}

/// The last part of a net's path, which is what people call it.
fn short(net: &str) -> &str {
    net.rsplit('/').next().unwrap_or(net)
}

fn upright([x, y]: [f64; 2]) -> [f32; 2] {
    // Text that stands reads from the bottom up.
    let turned = x < -1e-6 || (x.abs() <= 1e-6 && y > 0.0);
    let s = if turned { -1.0 } else { 1.0 };
    [(x * s) as f32, (y * s) as f32]
}

/// The part of a line inside a box.
fn inside(a: [f32; 2], b: [f32; 2], area: Area) -> Option<([f32; 2], [f32; 2])> {
    let d = [b[0] - a[0], b[1] - a[1]];
    let (low, high) = ([area.x, area.y], [area.right(), area.bottom()]);
    let (mut from, mut to) = (0.0f32, 1.0f32);
    for i in 0..2 {
        if d[i].abs() < 1e-6 {
            if a[i] < low[i] || a[i] > high[i] {
                return None;
            }
            continue;
        }
        let (t, u) = ((low[i] - a[i]) / d[i], (high[i] - a[i]) / d[i]);
        from = from.max(t.min(u));
        to = to.min(t.max(u));
    }
    let at = |t: f32| [a[0] + d[0] * t, a[1] + d[1] * t];
    (from < to).then(|| (at(from), at(to)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_cut_at_the_edge() {
        let area = Area::new(0.0, 0.0, 100.0, 100.0);
        let cut = inside([-50.0, 50.0], [50.0, 50.0], area);
        assert_eq!(cut, Some(([0.0, 50.0], [50.0, 50.0])));
        assert_eq!(inside([-50.0, 0.0], [0.0, 151.0], area), None);
        assert_eq!(inside([10.0, -5.0], [10.0, -1.0], area), None);
    }

    #[test]
    fn text_is_never_upside_down() {
        assert_eq!(upright([-1.0, 0.0]), [1.0, 0.0]);
        assert_eq!(upright([0.0, 1.0]), [0.0, -1.0]);
        assert_eq!(upright([0.6, -0.8]), [0.6, -0.8]);
    }
}
