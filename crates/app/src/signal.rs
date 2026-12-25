//! One signal on a page of its own, from its source to all that it reaches, however many sheets
//! it crosses. A click on a part goes to it in the schematic.

use crate::app::App;
use crate::camera::Camera;
use crate::document::{Document, Goal, Target};
use crate::gpu::Sample;
use crate::icons::Icon;
use crate::input::Key;
use crate::pages::{Owner, Pages};
use crate::theme;
use crate::ui::{Area, Side, id, text};
use ecad_geom::{Rect, pt};
use ecad_scene::{Ink, Scene, Source, Surface};
use ecad_schematic::Design;
use ecad_trace::{Signal, Trace};
use std::collections::BTreeSet;

const HEAD: f32 = 62.0;
const FOOT: f32 = 36.0;
/// Left free around the signal, in nanometres.
const AROUND: i32 = 6_000_000;
/// Pixels per nanometre, no matter how small it is.
const CLOSEST: f64 = 9e-6;
/// Pixels around the pointer.
const REACH: f64 = 4.0;

pub(crate) struct Followed {
    /// The page made for it.
    doc: Document,
    /// For each symbol on it, the part in the real design.
    parts: Vec<usize>,
    title: String,
    words: String,
    camera: Camera,
    /// Where it was drawn last.
    frame: Area,
    /// The picture has to be made again.
    fresh: bool,
    /// The symbol under the pointer.
    lit: Option<usize>,
    /// Where the pointer was while it moves the page.
    grab: Option<[f32; 2]>,
}

/// `U3`, `U3 and J1`, `U3, J1 and 4 more`.
fn list(all: &BTreeSet<String>) -> String {
    let names: Vec<&str> = all.iter().map(String::as_str).collect();
    match names[..] {
        [] => String::new(),
        [one] => one.to_owned(),
        [ref first @ .., last] if names.len() <= 4 => format!("{} and {last}", first.join(", ")),
        _ => format!("{} and {} more", names[..3].join(", "), names.len() - 3),
    }
}

/// Where it comes from, where it goes, and through what.
fn words(design: &Design, trace: &Trace) -> String {
    let nets = || trace.signals.iter().flat_map(|s: &Signal| &s.nets);
    let from: BTreeSet<String> =
        trace.signals.iter().filter_map(|s| Some(s.source.as_ref()?.reference.clone())).collect();
    let to = nets().flat_map(|n| &n.ends).map(|e| e.reference.clone());
    let to: BTreeSet<String> = to.filter(|r| !from.contains(r)).collect();
    let through = nets().flat_map(|n| &n.branches).flat_map(|b| &b.through);
    let through: BTreeSet<String> =
        through.map(|s| design.parts[s.near.part].reference.clone()).collect();
    let sheets: BTreeSet<usize> = trace.parts.iter().map(|&p| design.parts[p].sheet).collect();
    let mut out = match (from.is_empty(), to.is_empty()) {
        (false, false) => format!("From {} to {}", list(&from), list(&to)),
        (false, true) => format!("Only on {}", list(&from)),
        _ => list(&to),
    };
    if !through.is_empty() {
        out += &format!(", through {}", list(&through));
    }
    if sheets.len() > 1 {
        out += &format!(", on {} sheets", sheets.len());
    }
    out
}

impl Followed {
    fn new(pages: &Pages, trace: Trace) -> Followed {
        let mut names: Vec<&str> = Vec::new();
        for s in &trace.signals {
            names.extend(s.nets.first().map(|n| &*pages.nets.all[n.net].name));
        }
        let title = names.join(" and ");
        let words = words(&pages.design, &trace);
        Followed {
            doc: Document::schematic("signal.kicad_sch".into(), trace.design),
            parts: trace.parts,
            title,
            words,
            camera: Camera::new([1.0, 1.0]),
            frame: Area::default(),
            fresh: true,
            lit: None,
            grab: None,
        }
    }

    fn symbol(&self, i: usize) -> Target {
        let sheets = self.doc.pages.as_ref().map_or(0, |p| p.page().sheets.len());
        Target::Part((sheets + i) as u32)
    }

    fn bounds(&self) -> Rect {
        // Without the frame of the page. Wires never go further than a little beside the parts.
        let all: Vec<Target> = (0..self.parts.len()).map(|i| self.symbol(i)).collect();
        self.doc.bounds_of(&all).grown(AROUND)
    }

    fn at(&self, p: [f64; 2]) -> Option<usize> {
        let pages = self.doc.pages.as_ref()?;
        let [x, y] = self.camera.to_board(p);
        let found = self.doc.pick(pt(x as i32, y as i32), REACH / self.camera.scale(), false);
        found.into_iter().find_map(|t| {
            let part = match t {
                Target::Part(p) => p,
                Target::Item(i) => self.doc.part_of(i)?,
                Target::Net(_) => return None,
            };
            match pages.owner(part) {
                Owner::Symbol(s) => Some(s as usize),
                _ => None,
            }
        })
    }

    pub fn advance(&mut self, dt: f64) {
        self.camera.advance(dt);
    }

    pub fn is_moving(&self) -> bool {
        self.camera.moving()
    }

    /// What is to be drawn, once.
    pub fn new_scene(&mut self) -> Option<&Scene> {
        std::mem::take(&mut self.fresh).then_some(&self.doc.scene)
    }

    pub fn sample(&self, k: f32) -> Option<Sample> {
        if self.frame.w < 1.0 {
            return None;
        }
        let mut view = self.camera.view();
        view.thinnest = k;
        let mut paints = self.doc.paints(false);
        paints.retain(|p| !matches!(p.surface, Surface::Ink(Ink::Frame, _)));
        let corner = [(self.frame.x * k).round(), (self.frame.y * k).round()];
        Some(Sample { view, corner, paints })
    }
}

impl App {
    /// What can be followed: the signals on what is selected, or else under the pointer.
    fn signals(&self) -> (Vec<usize>, Option<String>) {
        let Some(doc) = &self.doc else { return Default::default() };
        let Some(pages) = &doc.pages else { return Default::default() };
        let chosen = match doc.selection.is_empty() {
            true => doc.hover.into_iter().collect(),
            false => doc.selection.clone(),
        };
        let mut nets = Vec::new();
        for t in chosen {
            match t {
                Target::Part(p) if matches!(pages.owner(p), Owner::Symbol(_)) => {
                    nets.extend(doc.part_items(p).map(|i| doc.item(i).net));
                }
                t => nets.push(doc.net_of(t)),
            }
        }
        let mut seen = BTreeSet::new();
        nets.retain(|n| n.0 > 0 && seen.insert(n.0));
        let first = nets.first().map(|n| doc.net_name(*n).to_owned());
        (nets.into_iter().map(|n| n.0 as usize - 1).collect(), first)
    }

    pub(crate) fn follow_signal(&mut self) {
        let (nets, first) = self.signals();
        let Some(pages) = self.doc.as_ref().and_then(|d| d.pages.as_ref()) else { return };
        let mut traces =
            nets.iter().filter_map(|&n| ecad_trace::trace(&pages.design, &pages.nets, n));
        let Some(trace) = traces.next() else {
            let text = match first {
                None => "Select a wire, a pin or a label to follow its signal".to_owned(),
                Some(name) => format!("{name} goes nearly everywhere. Select a signal to follow"),
            };
            return self.tell(text, false);
        };
        let followed = Followed::new(pages, trace);
        self.followed = Some(Box::new(followed));
        self.hover(None);
    }

    /// What the page of a signal says about it.
    pub fn signal_words(&self) -> Option<&str> {
        self.followed.as_ref().map(|f| &*f.words)
    }

    /// Where a part of it is on screen, in pixels.
    pub fn signal_part(&self, reference: &str) -> Option<[f64; 2]> {
        let f = self.followed.as_ref()?;
        let design = &self.doc.as_ref()?.pages.as_ref()?.design;
        let i = f.parts.iter().position(|&p| design.parts[p].reference == reference)?;
        let b = f.doc.bounds_of(&[f.symbol(i)]);
        let mid = [b.min.x, b.min.y].map(f64::from);
        let [x, y] =
            f.camera.to_screen([(mid[0] + b.max.x as f64) / 2.0, (mid[1] + b.max.y as f64) / 2.0]);
        let k = self.ui.scale;
        Some([x + (f.frame.x * k) as f64, y + (f.frame.y * k) as f64])
    }

    pub(crate) fn show_followed(&mut self, window: Area) {
        let Some(mut f) = self.followed.take() else { return };
        self.ui.covered = true;
        self.ui.fill(window, 0.0, theme::GROUND);
        let mut close = false;
        for key in std::mem::take(&mut self.ui.input.keys) {
            match key {
                Key::Escape => close = true,
                Key::Home => f.camera.fly(f.bounds(), [0.0; 4], CLOSEST * self.ui.scale as f64),
                _ => {}
            }
        }
        let mut rest = window;
        let mut head = rest.cut_top(HEAD);
        self.ui.fill(head, 0.0, theme::PANEL);
        let button = head.cut_right(HEAD).inset(15.0, 15.0);
        if self.ui.icon_button("leave the signal", button, Icon::Close, false) {
            close = true;
        }
        let mut words = head.inset(20.0, 11.0);
        let title = text(theme::TITLE, theme::TEXT).semibold();
        self.ui.text(words.cut_top(20.0), Side::Left, &f.title, title);
        let quiet = text(theme::BODY, theme::QUIET);
        self.ui.text(words, Side::Left, &f.words, quiet);

        let foot = rest.cut_bottom(FOOT).inset(20.0, 0.0);
        let k = self.ui.scale;
        let size = [(rest.w * k) as f64, (rest.h * k) as f64];
        f.camera.resize(size);
        if f.frame.w < 1.0 {
            f.camera.jump_near(f.bounds(), [0.0; 4], CLOSEST * k as f64);
        }
        f.frame = rest;
        let inside = |p: [f32; 2]| [((p[0] - rest.x) * k) as f64, ((p[1] - rest.y) * k) as f64];
        let r = self.ui.feel(id("signal"), rest);
        let pointer = self.ui.input.pointer;
        if let Some(p) = pointer.filter(|_| r.hovered && self.ui.input.scroll != 0.0) {
            let notches = self.ui.input.scroll as f64 / 60.0;
            f.camera.zoom(crate::app::NOTCH.powf(notches), inside(p));
        }
        match (pointer, f.grab) {
            (Some(p), Some(from)) if r.held => {
                let by = [p[0] - from[0], p[1] - from[1]];
                // A click may tremble a little.
                if f.lit.is_none() || by[0].abs().max(by[1].abs()) > 3.0 {
                    f.camera.pan(by.map(|v| (v * k) as f64));
                    (f.grab, f.lit) = (Some(p), None);
                }
            }
            (Some(p), _) if r.held && !r.clicked => f.grab = Some(p),
            _ => f.grab = None,
        }
        if !r.held && !r.clicked {
            f.lit = pointer.filter(|_| r.hovered).and_then(|p| f.at(inside(p)));
        }
        let parts = self.doc.as_ref().and_then(|d| d.pages.as_ref()).map(|p| &p.design);
        let real = f.lit.and_then(|i| Some((parts?, *f.parts.get(i)?)));
        let mut hint = "Click a part to go to it. The wheel zooms, dragging moves".to_owned();
        let mut goal = None;
        if let (Some((design, part)), Some(i)) = (real, f.lit) {
            let b = f.doc.bounds_of(&[f.symbol(i)]);
            let [a, z] = [b.min, b.max].map(|p| f.camera.to_screen([p.x as f64, p.y as f64]));
            let [a, z] = [a, z].map(|p| p.map(|v| v as f32 / k));
            let area = Area::new(rest.x + a[0], rest.y + a[1], z[0] - a[0], z[1] - a[1]);
            let area = area.inset(-6.0, -6.0).overlap(rest);
            self.ui.frame(area, theme::SMALL_RADIUS, theme::HOVER, theme::CONTROL);
            let p = &design.parts[part];
            let symbol = design.symbol(p);
            let value = symbol.fields.iter().find(|f| f.name == "Value");
            let value = value.map_or("", |f| &f.value);
            hint = format!("{}  {}", p.reference, value);
            if let Some(name) = design.sheets.get(p.sheet).map(|s| s.name.clone()) {
                hint +=
                    &format!("  on {}", if name.is_empty() { "the first sheet" } else { &name });
            }
            if r.clicked {
                goal = Some(Goal::There(p.sheet, Source::Node(symbol.node)));
            }
        }
        self.ui.text(foot, Side::Left, &hint, quiet);
        if let Some(goal) = goal {
            return self.go_to_all(vec![goal]);
        }
        if !close {
            self.followed = Some(f);
        }
    }
}
