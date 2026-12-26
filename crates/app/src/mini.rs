//! Small drawings of boards and schematics, to know them again on the start screen.

use crate::app::App;
use crate::theme::{self, Color};
use crate::ui::{Area, Ui};
use ecad_board::{Board, Layer};
use ecad_geom::{Pt, Rect, pt};
use ecad_render::look;
use ecad_scene::{Bar, Ink, Scene, Surface};
use ecad_schematic::{Classes, Design, Nets};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::SystemTime;

/// More than this cannot be told apart at such a size.
const MOST: usize = 2500;
/// Strips that a board is filled with.
const STRIPS: usize = 90;
const BODY: Color = Color::hex(0x1C3A2E);

struct Stroke {
    center: [f32; 2],
    /// From the middle to the end.
    along: [f32; 2],
    across: f32,
    color: Color,
}

/// The longer side is 1, the middle is at 0, 0.
pub(crate) struct Mini {
    pub size: [f32; 2],
    /// A schematic, whose ink has to stand out from the ground.
    is_page: bool,
    strokes: Vec<Stroke>,
}

/// The drawings that were made, with the time of the file.
#[derive(Default)]
pub(crate) struct Minis {
    all: Vec<(PathBuf, Option<SystemTime>, Option<Arc<Mini>>)>,
    asked: Option<Receiver<(PathBuf, Option<Mini>)>>,
}

impl Mini {
    /// Reads a file and draws it. `None` if there is nothing to see.
    fn of(path: &Path) -> Option<Mini> {
        // The board says more than its schematic, once something is on it.
        let board = path.with_extension("kicad_pcb");
        if let Some(mini) = Board::open(&board).ok().and_then(|b| Mini::of_board(&b)) {
            return Some(mini);
        }
        let design = Design::load(&path.with_extension("kicad_sch")).ok()?;
        let nets = Nets::new(&design);
        let classes = Classes::new(&design, &nets);
        let scene = ecad_scene::build_page(&design, &classes, 0);
        let kinds = [Ink::Note, Ink::Sheet, Ink::Bus, Ink::Wire, Ink::Body, Ink::Pin];
        let bars = |i: Ink| of(&scene, Surface::Ink(i, None));
        let all: Vec<_> = kinds
            .into_iter()
            .map(|i| {
                (bars(i), theme::surface(Surface::Ink(i, None)))
            })
            .collect();
        let mut bounds = Rect::EMPTY;
        for b in all.iter().flat_map(|(bars, _)| *bars) {
            bounds.add(middle(b));
        }
        Mini::new(bounds, &all, None, 0.0016)
    }

    pub(crate) fn of_board(board: &Board) -> Option<Mini> {
        if board.footprints.is_empty() && board.tracks.is_empty() {
            return None;
        }
        let scene = ecad_scene::build(board);
        let layer = |l| of(&scene, Surface::Layer(l));
        let edge = layer(Layer::EDGE);
        let mut bounds = Rect::EMPTY;
        for b in edge {
            let along = pt(b.along[0] as i32, b.along[1] as i32);
            bounds.add(middle(b) + along);
            bounds.add(middle(b) - along);
        }
        if bounds.is_empty() {
            bounds = scene.bounds;
        }
        let color = |l| {
            let [r, g, b, _] = look::color(Surface::Layer(l));
            Color::of([r, g, b, 1.0])
        };
        let all = [
            (layer(Layer::B_CU), color(Layer::B_CU)),
            (layer(Layer::F_CU), color(Layer::F_CU)),
            (edge, color(Layer::EDGE).fade(0.8)),
        ];
        Mini::new(bounds, &all, Some(edge), 0.0)
    }

    fn new(
        bounds: Rect,
        all: &[(&[Bar], Color)],
        edge: Option<&[Bar]>,
        least: f32,
    ) -> Option<Mini> {
        if bounds.is_empty() {
            return None;
        }
        let (w, h) = bounds.size();
        let long = w.max(h).max(1) as f32;
        let at = [bounds.min.x as i64 + w / 2, bounds.min.y as i64 + h / 2];
        let place = |b: &Bar| [0, 1].map(|i| (b.center[i] as i64 - at[i]) as f32 / long);
        let mut strokes = Vec::new();
        if let Some(edge) = edge {
            let lines: Vec<_> = edge
                .iter()
                .map(|b| {
                    // Without the round ends, so that lines meet at their corners.
                    let far = b.along[0].hypot(b.along[1]).max(1.0);
                    let own = (far - b.radius).max(0.0) / far;
                    let ([x, y], along) = (place(b), b.along.map(|v| v * own / long));
                    [[x - along[0], y - along[1]], [x + along[0], y + along[1]]]
                })
                .collect();
            fill(&lines, h as f32 / long, &mut strokes);
        }
        let body = strokes.len();
        for (bars, color) in all {
            strokes.extend(bars.iter().map(|b| Stroke {
                center: place(b),
                along: b.along.map(|v| v / long),
                across: (b.across / long).max(least),
                color: *color,
            }));
        }
        if strokes.len() - body > MOST {
            // The largest are what one sees.
            let size = |s: &Stroke| s.along[0].hypot(s.along[1]).max(s.across);
            let mut sizes: Vec<f32> = strokes[body..].iter().map(size).collect();
            sizes.sort_by(|a, b| b.total_cmp(a));
            let least = sizes[MOST];
            let mut i = 0;
            strokes.retain(|s| {
                i += 1;
                i <= body || size(s) > least
            });
        }
        Some(Mini { size: [w as f32 / long, h as f32 / long], is_page: edge.is_none(), strokes })
    }

    /// Draws it as large as it fits into `area`.
    pub fn draw(&self, ui: &mut Ui, area: Area) {
        let [w, h] = self.size.map(|v| v.max(1e-3));
        let k = (area.w / w).min(area.h / h);
        let (x, y) = (area.x + area.w / 2.0, area.y + area.h / 2.0);
        ui.clipped(area, |ui| {
            for s in &self.strokes {
                let at = [x + s.center[0] * k, y + s.center[1] * k];
                // Pages take their colours from the theme, which may be for paper of another kind.
                let color = if self.is_page { s.color.on(theme::FIELD) } else { s.color };
                ui.bar(at, s.along.map(|v| v * k), s.across * k, color);
            }
        });
    }
}

fn middle(b: &Bar) -> Pt {
    pt(b.center[0], b.center[1])
}

fn of(scene: &Scene, surface: Surface) -> &[Bar] {
    scene.sheet(surface).map_or(&[], |s| &s.bars)
}

/// Fills what the lines enclose with strips.
fn fill(lines: &[[[f32; 2]; 2]], h: f32, out: &mut Vec<Stroke>) {
    let step = h / STRIPS as f32;
    for i in 0..STRIPS {
        let y = (i as f32 + 0.5) * step - h / 2.0;
        let mut cuts: Vec<f32> = lines
            .iter()
            .filter(|[a, b]| (a[1] <= y) != (b[1] <= y))
            .map(|[a, b]| a[0] + (b[0] - a[0]) * (y - a[1]) / (b[1] - a[1]))
            .collect();
        cuts.sort_by(f32::total_cmp);
        for pair in cuts.chunks_exact(2) {
            out.push(Stroke {
                center: [(pair[0] + pair[1]) / 2.0, y],
                along: [(pair[1] - pair[0]) / 2.0, 0.0],
                // A little more, so that no gap is seen between two.
                across: step * 0.56,
                color: BODY,
            });
        }
    }
}

impl App {
    /// The drawing of a file, or `None` while it is made or if there is none.
    pub(crate) fn mini(&self, path: &Path) -> Option<Arc<Mini>> {
        self.minis.all.iter().find(|m| m.0 == path)?.2.clone()
    }

    /// Has drawings made of what is on the start screen, one after the other.
    pub(crate) fn make_minis(&mut self) {
        if let Some(asked) = &self.minis.asked {
            match asked.try_recv() {
                Ok((path, mini)) => {
                    let time = time_of(&path);
                    self.minis.all.retain(|m| m.0 != path);
                    self.minis.all.push((path, time, mini.map(Arc::new)));
                    self.minis.asked = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => return,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.minis.asked = None,
            }
        }
        let known = |p: &PathBuf| self.minis.all.iter().any(|m| m.0 == *p && m.1 == time_of(p));
        let Some(path) = self.recent.iter().find(|p| !known(p)).cloned() else { return };
        let (send, asked) = channel();
        let wake = self.wake.clone();
        std::thread::spawn(move || {
            let mini = Mini::of(&path);
            if send.send((path, mini)).is_ok() {
                wake();
            }
        });
        self.minis.asked = Some(asked);
    }
}

/// When the board or the schematic was changed last.
fn time_of(path: &Path) -> Option<SystemTime> {
    let time = |e| std::fs::metadata(path.with_extension(e)).and_then(|m| m.modified()).ok();
    time("kicad_pcb").max(time("kicad_sch"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ring_is_filled_between_its_lines() {
        let square = |r: f32| {
            let c = [[-r, -r], [r, -r], [r, r], [-r, r]];
            (0..4).map(move |i| [c[i], c[(i + 1) % 4]])
        };
        let lines: Vec<_> = square(0.5).chain(square(0.25)).collect();
        let mut out = Vec::new();
        fill(&lines, 1.0, &mut out);
        let area: f32 = out.iter().map(|s| 2.0 * s.along[0] / STRIPS as f32).sum();
        assert!((area - 0.75).abs() < 0.02, "{area}");
    }
}
