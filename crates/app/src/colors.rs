//! The page with colours to choose from, for the window and for the design in it. Each choice is
//! seen at once.

use crate::app::{App, Request};
use crate::input::Key;
use crate::prefs::Prefs;
use crate::theme::{self, Color, Shade};
use crate::ui::{Area, Side, Ui, id, text};
use ecad_board::Layer;
use ecad_render::look::Look;
use ecad_scene::{Ink, Surface};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The colours that boards and schematics are drawn in.
#[derive(Clone, PartialEq, Eq, Default, Debug)]
pub enum Paints {
    /// Those that go with the window.
    #[default]
    Window,
    KiCad,
    /// A colour file of KiCad.
    File(PathBuf),
}

impl Paints {
    /// As it is kept in the preferences.
    pub(crate) fn write(&self) -> String {
        match self {
            Paints::Window => String::new(),
            Paints::KiCad => "design kicad\n".to_owned(),
            // Never two lines, whatever a folder is called.
            Paints::File(p) => match p.to_str().filter(|p| !p.contains('\n')) {
                Some(p) => format!("design file {p}\n"),
                None => String::new(),
            },
        }
    }

    pub(crate) fn read(value: &str) -> Paints {
        match value.strip_prefix("file ") {
            Some(path) => Paints::File(path.into()),
            None if value == "kicad" => Paints::KiCad,
            None => Paints::Window,
        }
    }
}

/// A colour file and what it says.
#[derive(Clone)]
pub(crate) struct Found {
    path: PathBuf,
    look: Arc<Look>,
}

/// The page, while it is open.
pub(crate) struct Colors {
    found: Vec<Found>,
    /// Those in use before, for Escape.
    before: (Shade, Paints),
}

/// Where the app and KiCad keep colour files.
#[derive(Clone, Default)]
pub struct Places {
    /// Our own folder, which gets a copy of what somebody opens.
    pub own: Option<PathBuf>,
    pub others: Vec<PathBuf>,
}

impl Places {
    /// Those of this computer.
    pub fn here() -> Places {
        let own = crate::recent::own_file("colors", "XDG_CONFIG_HOME", ".config");
        let dir = |name| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
        let home = |at: &str| dir("HOME").map(|h| h.join(at));
        let bases = if cfg!(windows) {
            [
                dir("APPDATA").map(|d| d.join("kicad")),
                dir("USERPROFILE").map(|d| d.join("Documents/KiCad")),
            ]
        } else if cfg!(target_os = "macos") {
            [home("Library/Preferences/kicad"), home("Documents/KiCad")]
        } else {
            let own = |name, usual| dir(name).or_else(|| home(usual)).map(|d| d.join("kicad"));
            [own("XDG_CONFIG_HOME", ".config"), own("XDG_DATA_HOME", ".local/share")]
        };
        let mut others = Vec::new();
        // Each version of KiCad has a folder, the newest one comes first.
        for base in bases.into_iter().flatten() {
            let mut versions: Vec<PathBuf> = inside(&base).filter(|p| p.is_dir()).collect();
            versions.sort_by(|a, b| b.cmp(a));
            others.extend(
                versions.iter().flat_map(|v| [v.join("colors"), v.join("3rdparty/colors")]),
            );
        }
        Places { own, others }
    }

    /// All colour files, each name once.
    fn look_around(&self) -> Vec<Found> {
        let mut out: Vec<Found> = Vec::new();
        let folders = self.own.iter().chain(&self.others);
        for folder in folders {
            // Themes that KiCad's own shop brings lie in a folder of their own.
            let deeper =
                inside(folder).filter(|p| p.is_dir()).flat_map(|p| inside(&p).collect::<Vec<_>>());
            let mut files: Vec<PathBuf> =
                inside(folder).chain(deeper).filter(|p| is_colors(p)).collect();
            files.sort();
            for path in files.into_iter().take(MOST) {
                let Some(look) =
                    read(&path).ok().filter(|l| !out.iter().any(|f| f.look.name == l.name))
                else {
                    continue;
                };
                out.push(Found { path, look: Arc::new(look) });
            }
        }
        out.truncate(MOST);
        out
    }

    /// Puts a copy into our folder, so that the colours stay when a download is thrown away.
    fn keep(&self, path: &Path) -> Option<PathBuf> {
        let own = self.own.as_ref()?;
        if path.starts_with(own) {
            return None;
        }
        let text = std::fs::read(path).ok()?;
        std::fs::create_dir_all(own).ok()?;
        let stem = path.file_stem()?.to_str()?;
        for n in 1..100 {
            let name = if n == 1 { format!("{stem}.json") } else { format!("{stem} {n}.json") };
            let to = own.join(name);
            match std::fs::read(&to) {
                Ok(there) if there == text => return Some(to),
                // Others of the same name stay.
                Ok(_) => {}
                Err(_) => return std::fs::write(&to, &text).ok().map(|()| to),
            }
        }
        None
    }
}

/// So many files are offered at most.
const MOST: usize = 60;
const CARD: [f32; 2] = [112.0, 100.0];
const GAP: f32 = 10.0;
const HIGH: f32 = 68.0;

fn inside(folder: &Path) -> impl Iterator<Item = PathBuf> + use<> {
    std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path())
}

/// Whether a file may hold colours.
pub(crate) fn is_colors(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("json"))
}

/// Whether there are colours in a file.
pub(crate) fn holds_colors(path: &Path) -> bool {
    is_colors(path) && read(path).is_ok()
}

fn read(path: &Path) -> Result<Look, String> {
    // Nothing that holds colours is that large.
    let size = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    if size > 1 << 20 {
        return Err("This file is too large to hold colours".to_owned());
    }
    let mut look = Look::read(&std::fs::read_to_string(path).map_err(|e| e.to_string())?)?;
    if look.name == Look::kicad().name
        && let Some(stem) = path.file_stem()
    {
        // KiCad calls the file of its user so, and leaves the name inside to them.
        look.name = stem.to_string_lossy().into_owned();
    }
    Ok(look)
}

impl App {
    /// Draws everything in the colours of the preferences from now on.
    pub(crate) fn dress(&mut self) {
        let shade = self.prefs.shade;
        let look = match &self.prefs.paints {
            Paints::Window => Ok(shade.look()),
            Paints::KiCad => Ok(Look::kicad()),
            Paints::File(path) => read(path),
        };
        self.look = Arc::new(look.unwrap_or_else(|e| {
            self.tell(format!("The colours of the design could not be read: {e}"), true);
            shade.look()
        }));
        self.wear();
    }

    /// Other windows of a test may have other colours, so each says which it wears.
    pub(crate) fn wear(&self) {
        theme::wear(self.prefs.shade, self.look.clone());
    }

    pub(crate) fn open_colors(&mut self) {
        self.palette = None;
        self.prefs_open = false;
        let before = (self.prefs.shade, self.prefs.paints.clone());
        self.colors = Some(Colors { found: self.color_places.look_around(), before });
    }

    /// Colours that somebody opened, or dropped on the window.
    pub(crate) fn open_color_file(&mut self, path: &Path) {
        match read(path) {
            Ok(look) => {
                let path = self.color_places.keep(path).unwrap_or(path.to_owned());
                self.set_colors(self.prefs.shade, Paints::File(path));
                self.open_colors();
                self.tell(format!("The design has the colours of \"{}\" now", look.name), false);
            }
            Err(e) => self.tell(e, true),
        }
    }

    fn set_colors(&mut self, shade: Shade, paints: Paints) {
        self.set_prefs(Prefs { shade, paints, ..self.prefs.clone() });
        self.requests.push(Request::Prefs);
    }

    /// Lies at the right, so that the design shows what it looks like.
    pub(crate) fn show_colors(&mut self, window: Area) {
        let Some(page) = self.colors.take() else { return };
        self.ui.covered = true;
        let mut close = false;
        let mut back = false;
        for k in std::mem::take(&mut self.ui.input.keys) {
            close |= k == Key::Enter;
            back |= k == Key::Escape;
        }
        let w = (3.0 * CARD[0] + 2.0 * GAP + 44.0).min(window.w - 16.0);
        let across = (((w - 44.0 + GAP) / (CARD[0] + GAP)) as usize).max(1);
        let mut all = vec![
            (Paints::Window, "As the window".to_owned(), Arc::new(self.prefs.shade.look())),
            (Paints::KiCad, "KiCad".to_owned(), Arc::new(Look::kicad())),
        ];
        all.extend(
            page.found
                .iter()
                .map(|f| (Paints::File(f.path.clone()), f.look.name.clone(), f.look.clone())),
        );
        // One that is in use and lies elsewhere.
        if !all.iter().any(|a| a.0 == self.prefs.paints) {
            all.push((self.prefs.paints.clone(), self.look.name.clone(), self.look.clone()));
        }
        let rows = |n: usize| n.div_ceil(across) as f32 * (CARD[1] + GAP);
        let wanted = 60.0 + 26.0 + rows(Shade::ALL.len()) + 34.0 + rows(all.len()) + 40.0 + 58.0;
        let h = wanted.min(window.h - 16.0);
        let area = Area::new(window.right() - w - 8.0, (window.h - h).max(16.0) / 2.0, w, h);
        let around = self.ui.sense(id("around the colours"), window);
        close |= around.clicked && !self.ui.hovers(area);
        self.ui.panel(area);
        let mut rest = area.inset(22.0, 16.0);
        let head = text(theme::BODY, theme::TEXT).semibold();
        let title = text(theme::TITLE, theme::TEXT).semibold();
        self.ui.text(rest.cut_top(28.0), Side::Left, "Colours", title);
        let mut foot = rest.cut_bottom(theme::BUTTON);
        rest.cut_bottom(12.0);
        close |= self.ui.main_button("Done", foot.cut_right(76.0));
        foot.cut_right(8.0);
        let label = "Open a colour file…";
        let open = Area { w: 160.0f32.min(foot.w), ..foot };
        if self.ui.side_button("open colours", open, label) {
            self.requests.push(Request::ChooseColors);
        }

        let (mut shade, mut paints) = (self.prefs.shade, self.prefs.paints.clone());
        let now = (shade, paints.clone());
        self.ui.scrolled("colours", rest, |ui, at| {
            let mut y = at.y + 4.0;
            let place = |i: usize, y: f32| {
                let x = at.x + (i % across) as f32 * (CARD[0] + GAP);
                Area::new(x, y + (i / across) as f32 * (CARD[1] + GAP), CARD[0], CARD[1])
            };
            ui.text(Area::new(at.x, y, at.w, 20.0), Side::Left, "Window", head);
            y += 26.0;
            for (i, s) in Shade::ALL.into_iter().enumerate() {
                if card(ui, place(i, y), s.name(), now.0 == s, |ui, a| window_sample(ui, a, s)) {
                    shade = s;
                }
            }
            y += rows(Shade::ALL.len()) + 4.0;
            ui.text(Area::new(at.x, y, at.w, 20.0), Side::Left, "Schematic and board", head);
            y += 26.0;
            for (i, (p, name, look)) in all.iter().enumerate() {
                if card(ui, place(i, y), name, now.1 == *p, |ui, a| design_sample(ui, a, look)) {
                    paints = p.clone();
                }
            }
            y += rows(all.len());
            let note = "Colour files of KiCad on this computer are found by themselves.";
            let small = text(theme::SMALL, theme::QUIET);
            y += ui.paragraph(Area::new(at.x, y, at.w, 1e3), note, 17.0, small);
            y - at.y
        });
        if back {
            (shade, paints) = page.before.clone();
        }
        if (shade, &paints) != (now.0, &now.1) {
            self.set_colors(shade, paints);
        }
        if !close && !back {
            self.colors = Some(page);
        }
    }
}

/// A picture with its name below. Gives `true` if it is clicked.
fn card(ui: &mut Ui, area: Area, name: &str, on: bool, draw: impl FnOnce(&mut Ui, Area)) -> bool {
    let r = ui.sense(id(("colours", name)), area);
    let mut words = area;
    let picture = words.cut_top(HIGH);
    let edge = if on || r.hovered { theme::TEXT } else { theme::CONTROL };
    let rim = if on { 2.0 } else { 1.0 };
    ui.frame(picture.inset(-rim, -rim), theme::SMALL_RADIUS + rim, edge, edge);
    ui.clipped(picture, |ui| draw(ui, picture));
    let style = text(theme::SMALL, if on { theme::TEXT } else { theme::QUIET });
    words.cut_top(6.0);
    let mut shown = name.to_owned();
    while ui.width(&shown, style) > area.w && shown.pop().is_some() {
        shown.truncate(shown.trim_end_matches(['…', ' ']).len());
        shown.push('…');
        if shown.chars().count() < 3 {
            break;
        }
        let end = shown.char_indices().rev().nth(1).map_or(0, |(i, _)| i);
        shown.replace_range(end.., "…");
    }
    let style = if on { style.semibold() } else { style };
    ui.text(words.cut_top(18.0), Side::Center, &shown, style);
    r.clicked
}

/// A small window: its bar, panels at both sides, and the main button.
fn window_sample(ui: &mut Ui, area: Area, shade: Shade) {
    let [ground, panel, control, words, quiet] = shade.sample();
    let look = shade.look();
    ui.fill(area, 0.0, Color::of(look.board));
    let mut rest = area;
    ui.fill(rest.cut_top(13.0), 0.0, panel);
    ui.fill(rest.cut_top(1.0), 0.0, ground);
    let left = rest.cut_left(30.0);
    ui.fill(left, 0.0, panel);
    ui.fill(rest.cut_left(1.0), 0.0, ground);
    for i in 0..4 {
        let color = if i == 0 { words } else { quiet };
        ui.fill(Area::new(left.x + 6.0, left.y + 8.0 + 10.0 * i as f32, 17.0, 3.0), 1.5, color);
    }
    ui.fill(Area::new(area.x + 6.0, area.y + 5.0, 26.0, 3.0), 1.5, words);
    ui.fill(Area::new(area.right() - 30.0, area.y + 3.0, 25.0, 7.0), 2.0, words);
    ui.fill(Area::new(area.right() - 62.0, area.y + 6.5, 24.0, 1.0), 0.0, control);
    let of = |l| own(look.color(Surface::Layer(l)));
    let y = rest.y + rest.h / 2.0;
    ui.line([rest.x + 8.0, y + 10.0], [rest.x + 30.0, y + 10.0], 4.0, of(Layer::F_CU));
    ui.line([rest.x + 30.0, y + 10.0], [rest.x + 48.0, y - 8.0], 4.0, of(Layer::F_CU));
    ui.line([rest.x + 48.0, y - 8.0], [rest.right() - 8.0, y - 8.0], 4.0, of(Layer::F_CU));
}

/// Half a page with a resistor, and half a board with tracks.
fn design_sample(ui: &mut Ui, area: Area, look: &Look) {
    let ink = |i| own(look.color(Surface::Ink(i, None)));
    let layer = |l| own(look.color(Surface::Layer(l)));
    let mut board = area;
    let page = board.cut_left(area.w / 2.0);
    ui.fill(page, 0.0, Color::of(look.page));
    ui.fill(board, 0.0, Color::of(look.board));
    let (x, y) = (page.x + page.w / 2.0, page.y);
    let wire = ink(Ink::Wire);
    ui.line([page.x, y + 14.0], [x, y + 14.0], 1.5, wire);
    ui.line([x, y + 14.0], [x, y + 22.0], 1.5, wire);
    let body = Area::new(x - 5.0, y + 22.0, 10.0, 22.0);
    ui.fill(body, 0.0, Color::of(look.color(Surface::Ink(Ink::BodyFill, None))));
    for (a, b) in [
        ([0.0, 0.0], [1.0, 0.0]),
        ([1.0, 0.0], [1.0, 1.0]),
        ([1.0, 1.0], [0.0, 1.0]),
        ([0.0, 1.0], [0.0, 0.0]),
    ] {
        let at = |p: [f32; 2]| [body.x + p[0] * body.w, body.y + p[1] * body.h];
        ui.line(at(a), at(b), 1.5, ink(Ink::Body));
    }
    ui.line([x, y + 44.0], [x, y + 54.0], 1.5, wire);
    ui.line([x, y + 54.0], [page.right(), y + 54.0], 1.5, wire);
    ui.fill(Area::new(x - 2.5, y + 11.5, 5.0, 5.0), 2.5, ink(Ink::Junction));
    ui.fill(Area::new(x + 9.0, y + 26.0, 13.0, 3.0), 1.5, ink(Ink::Reference));
    ui.fill(Area::new(x + 9.0, y + 33.0, 10.0, 3.0), 1.5, ink(Ink::Value));

    let (l, r) = (board.x + 9.0, board.right() - 11.0);
    ui.line([l, y + 54.0], [l + 18.0, y + 36.0], 4.0, layer(Layer::B_CU));
    ui.line([l + 18.0, y + 36.0], [r, y + 36.0], 4.0, layer(Layer::B_CU));
    ui.line([l, y + 16.0], [l + 12.0, y + 16.0], 4.0, layer(Layer::F_CU));
    ui.line([l + 12.0, y + 16.0], [r, y + 54.0 - 16.0 + 12.0], 4.0, layer(Layer::F_CU));
    for (x, y) in [(l, y + 16.0), (l, y + 54.0), (r, y + 36.0), (r, y + 50.0)] {
        ui.fill(Area::new(x - 5.0, y - 5.0, 10.0, 10.0), 5.0, layer(Layer::F_CU));
        ui.fill(Area::new(x - 2.0, y - 2.0, 4.0, 4.0), 2.0, Color::of(look.board));
    }
    let silk = layer(Layer::F_SILK);
    ui.line([l + 14.0, y + 8.0], [r + 5.0, y + 8.0], 1.5, silk);
    ui.line([r + 5.0, y + 8.0], [r + 5.0, y + 24.0], 1.5, silk);
}

/// Without letting anything through.
fn own([r, g, b, _]: [f32; 4]) -> Color {
    Color::of([r, g, b, 1.0])
}
