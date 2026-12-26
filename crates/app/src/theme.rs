//! Colours and sizes of the interface. Sizes are in points: pixels at a scale of 1.
//!
//! A person chooses the colours. So `TEXT` and its like are only names, and what stands behind them
//! is looked up when something is drawn.

use ecad_render::look::{self, Look};
use ecad_scene::Surface;
use std::cell::{Cell, RefCell};
use std::sync::Arc;

/// A colour of its own, or one of those that a theme gives.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Color(Kind);

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    /// Red, green, blue and opacity, as on screen.
    Own([f32; 4]),
    Tone(Tone),
    /// That of a layer, or of something on a page, without letting anything through.
    Of(Surface),
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Tone {
    Ground,
    Panel,
    PanelEdge,
    Control,
    Field,
    Hover,
    Pressed,
    Text,
    Quiet,
    Faint,
    Ink,
    Error,
    Warning,
    Core,
    Hatch,
    Mask,
    Board,
    Page,
}

impl Color {
    pub const CLEAR: Color = Color::of([0.0; 4]);

    pub const fn of(rgba: [f32; 4]) -> Color {
        Color(Kind::Own(rgba))
    }

    pub const fn hex(rgb: u32) -> Color {
        let [_, r, g, b] = rgb.to_be_bytes();
        Color::of([r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, 1.0])
    }

    /// Red, green, blue and opacity, as it is on screen now.
    pub fn rgba(self) -> [f32; 4] {
        match self.0 {
            Kind::Own(c) => c,
            Kind::Of(s) => {
                let [r, g, b, _] = paint(s);
                [r, g, b, 1.0]
            }
            Kind::Tone(t) => NOW.with_borrow(|now| match t {
                Tone::Board => now.look.board,
                Tone::Page => now.look.page,
                Tone::Ground if OVER.get().is_some() => now.back(),
                t => now.tones()[t as usize],
            }),
        }
    }

    /// The same colour at a part of its opacity.
    pub fn fade(self, by: f32) -> Color {
        let [r, g, b, a] = self.rgba();
        Color::of([r, g, b, a * by])
    }

    pub fn mix(self, other: Color, t: f32) -> Color {
        let (a, b) = (self.rgba(), other.rgba());
        Color::of(std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t))
    }

    /// Contrast to another colour, 1 to 21. Text needs 4.5, signs and edges of fields need 3.
    pub fn contrast(self, other: Color) -> f32 {
        look::contrast(self.rgba(), other.rgba())
    }

    /// The same colour, lighter or darker if it could not be read on another one.
    pub fn on(self, back: Color) -> Color {
        let [r, g, b, _] = self.rgba();
        Color::of(look::readable([r, g, b, 1.0], back.rgba(), 4.5))
    }

    pub fn on_panel(self) -> Color {
        self.on(PANEL)
    }

    /// What is written on a field of this colour.
    pub fn ink(self) -> Color {
        if self.contrast(INK) >= self.contrast(TEXT) { INK } else { TEXT }
    }
}

const fn tone(t: Tone) -> Color {
    Color(Kind::Tone(t))
}

// The interface has no colour of its own, so that the only colours on screen are those of the
// design. What is active is lit in the colour of the layer one works on: see `Ui::light`.

/// Behind plots and drawings, and the seams between panels. For what is drawn over a design it is
/// what lies behind that.
pub const GROUND: Color = tone(Tone::Ground);
pub const PANEL: Color = tone(Tone::Panel);
/// Lines inside panels, and the edge of windows over the design. Only for order: what can be
/// used has a `CONTROL` edge, or none.
pub const PANEL_EDGE: Color = tone(Tone::PanelEdge);
/// Edge of fields and buttons.
pub const CONTROL: Color = tone(Tone::Control);
/// Where one types.
pub const FIELD: Color = tone(Tone::Field);
pub const HOVER: Color = tone(Tone::Hover);
pub const PRESSED: Color = tone(Tone::Pressed);
pub const TEXT: Color = tone(Tone::Text);
pub const QUIET: Color = tone(Tone::Quiet);
pub const FAINT: Color = tone(Tone::Faint);
/// Written on fields in the colour of `TEXT`.
pub const INK: Color = tone(Tone::Ink);
pub const ERROR: Color = tone(Tone::Error);
pub const WARNING: Color = tone(Tone::Warning);
/// The cut through a board: what it is made of, the lines across it, and solder mask.
pub const CORE: Color = tone(Tone::Core);
pub const HATCH: Color = tone(Tone::Hatch);
pub const MASK: Color = tone(Tone::Mask);
/// Behind a board, and behind a page of a schematic.
pub const BOARD: Color = tone(Tone::Board);
pub const PAGE: Color = tone(Tone::Page);
/// The stone in the logo. For nothing else.
pub const STONE: Color = Color::hex(0xF24A1D);
/// Behind the drawings of lessons.
pub const LESSON: Color = Color::hex(0x1A1A19);
pub const LESSON_LIT: Color = Color::hex(0x2A2A28);

/// In the order of `Tone`.
type Tones = [[f32; 4]; Tone::Board as usize];

const fn tones(all: [u32; Tone::Board as usize]) -> Tones {
    let mut out = [[0.0; 4]; Tone::Board as usize];
    let mut i = 0;
    while i < all.len() {
        let [_, r, g, b] = all[i].to_be_bytes();
        out[i] = [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, 1.0];
        i += 1;
    }
    out
}

const DARK: Tones = tones([
    0x121211, 0x282826, 0x474642, 0x7A7770, 0x1A1A19, 0x353532, 0x44433F, 0xF1EFE8, 0xBCB9B0,
    0xA4A198, 0x161615, 0xFF8A70, 0xF5C04A, 0x3B3D2F, 0x56594A, 0x3E5B4B,
]);
const LIGHT: Tones = tones([
    0xDAD7CF, 0xF3F1EC, 0xCFCBC1, 0x827F76, 0xFFFFFF, 0xE8E5DE, 0xDBD7CD, 0x1B1A18, 0x4C4A44,
    0x5F5C55, 0xFAF9F6, 0xA8280F, 0x7D5200, 0xDDDCC6, 0xC3C3A8, 0x7FA48F,
]);
const STRONG: Tones = tones([
    0x000000, 0x0A0A0A, 0x8C8C8C, 0xD8D8D8, 0x000000, 0x2C2C2C, 0x3C3C3C, 0xFFFFFF, 0xEDEDED,
    0xDCDCDC, 0x000000, 0xFFA08C, 0xFFD25E, 0x1E2014, 0x8A8E70, 0x5C8A70,
]);

/// The colours of the window.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Shade {
    #[default]
    Dark,
    Light,
    Strong,
}

impl Shade {
    pub const ALL: [Shade; 3] = [Shade::Dark, Shade::Light, Shade::Strong];

    pub fn name(self) -> &'static str {
        match self {
            Shade::Dark => "Dark",
            Shade::Light => "Light",
            Shade::Strong => "High contrast",
        }
    }

    /// As it is kept in a file.
    pub fn code(self) -> &'static str {
        match self {
            Shade::Dark => "dark",
            Shade::Light => "light",
            Shade::Strong => "strong",
        }
    }

    /// The colours for a design that go with it.
    pub fn look(self) -> Look {
        match self {
            Shade::Dark => Look::dark(),
            Shade::Light => Look::light(),
            Shade::Strong => Look::strong(),
        }
    }

    /// Some of its colours, to show it beside others: the ground, a panel, the edge of a button,
    /// words, and quiet words.
    pub(crate) fn sample(self) -> [Color; 5] {
        let all = [Tone::Ground, Tone::Panel, Tone::Control, Tone::Text, Tone::Quiet];
        all.map(|t| Color::of(self.tones()[t as usize]))
    }

    fn tones(self) -> &'static Tones {
        match self {
            Shade::Dark => &DARK,
            Shade::Light => &LIGHT,
            Shade::Strong => &STRONG,
        }
    }
}

struct Theme {
    shade: Shade,
    look: Arc<Look>,
}

/// What something is drawn over, if it is not a panel.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Over {
    Board,
    Page,
    /// The drawing of a lesson. Its boards and tracks are made for a dark ground, so it always has one.
    Lesson,
}

thread_local! {
    // Only the thread of the window draws.
    static NOW: RefCell<Theme> =
        RefCell::new(Theme { shade: Shade::Dark, look: Arc::new(Look::dark()) });
    static OVER: Cell<Option<Over>> = const { Cell::new(None) };
}

impl Theme {
    fn back(&self) -> [f32; 4] {
        match OVER.get() {
            Some(Over::Board) => self.look.board,
            Some(Over::Page) => self.look.page,
            Some(Over::Lesson) => DARK[Tone::Field as usize],
            None => self.shade.tones()[Tone::Ground as usize],
        }
    }

    /// A window may be light while the design in it is dark. What is drawn over a design, such as
    /// names and marks, goes with the design.
    fn tones(&self) -> &'static Tones {
        if OVER.get().is_none() {
            return self.shade.tones();
        }
        match (look::is_dark(self.back()), self.shade) {
            (true, Shade::Strong) => &STRONG,
            (true, _) => &DARK,
            (false, _) => &LIGHT,
        }
    }
}

/// From now on everything on this thread is drawn in these colours.
pub fn wear(shade: Shade, look: Arc<Look>) {
    NOW.set(Theme { shade, look });
}

/// What is drawn from now on lies over a design, or on panels again.
pub fn over(what: Option<Over>) {
    OVER.set(what);
}

pub fn look() -> Arc<Look> {
    NOW.with_borrow(|now| now.look.clone())
}

/// The colour of a layer, or of something on a page.
pub const fn surface(s: Surface) -> Color {
    Color(Kind::Of(s))
}

/// The same as it is drawn in the picture of a design, where one sees through most layers.
pub fn paint(s: Surface) -> [f32; 4] {
    NOW.with_borrow(|now| now.look.color(s))
}

/// Behind a board in 3D: the greys of the window, a little lighter in the middle.
pub fn space() -> [[f32; 3]; 2] {
    match NOW.with_borrow(|now| now.shade) {
        Shade::Dark => [[0.172, 0.172, 0.165], [0.071, 0.071, 0.067]],
        Shade::Light => [[0.953, 0.945, 0.925], [0.760, 0.745, 0.710]],
        // Not black, as many boards and parts are.
        Shade::Strong => [[0.24; 3], [0.15; 3]],
    }
}

/// Whether what lies behind the design is dark, or else light.
pub fn is_dark(over: Over) -> bool {
    NOW.with_borrow(|now| match over {
        Over::Board => look::is_dark(now.look.board),
        Over::Page => look::is_dark(now.look.page),
        Over::Lesson => true,
    })
}

pub const PADDING: f32 = 12.0;
/// Corners of windows over the design. Docked panels have none.
pub const RADIUS: f32 = 5.0;
/// Corners of buttons, fields and rows.
pub const SMALL_RADIUS: f32 = 3.0;
pub const ROW: f32 = 26.0;
/// Buttons and fields.
pub const BUTTON: f32 = 28.0;
pub const LARGE: f32 = 22.0;
pub const TITLE: f32 = 16.5;
pub const BODY: f32 = 14.0;
pub const SMALL: f32 = 12.5;

#[cfg(test)]
mod tests {
    use super::*;

    fn in_each(check: impl Fn(Shade)) {
        for shade in Shade::ALL {
            wear(shade, Arc::new(shade.look()));
            check(shade);
        }
    }

    #[test]
    fn everything_can_be_read() {
        in_each(|shade| {
            let least = if shade == Shade::Strong { 7.0 } else { 4.5 };
            for ink in [TEXT, QUIET, FAINT, ERROR, WARNING] {
                for back in [PANEL, HOVER, FIELD] {
                    let c = ink.contrast(back);
                    assert!(c >= least, "{shade:?}, {ink:?} on {back:?}: {c}");
                }
            }
            for ink in [TEXT, QUIET] {
                assert!(ink.contrast(PRESSED) >= least, "{shade:?} {ink:?}");
            }
            assert!(CONTROL.contrast(PANEL) >= 3.0, "{shade:?}");
            assert!(STONE.contrast(PANEL) >= 3.0, "{shade:?}");
            assert!(TEXT.contrast(CORE) >= 4.5 && INK.contrast(TEXT) >= 7.0);
            assert!(TEXT.contrast(GROUND) >= least);
        });
    }

    #[test]
    fn light_of_any_layer_can_be_read() {
        in_each(|shade| {
            for rgb in [0xE2574C, 0x4C8DE2, 0x1D8A4E, 0x000000, 0x2B4C9B, 0xFFFFFF, 0x808080] {
                let light = Color::hex(rgb).on_panel();
                assert!(light.contrast(PANEL) >= 4.5, "{shade:?} {rgb:x}");
                assert!(light.contrast(light.ink()) >= 4.5, "{shade:?} {rgb:x}");
            }
        });
    }

    #[test]
    fn marks_go_with_the_design_and_not_with_the_window() {
        // KiCad's boards are dark and its pages are light, whatever the window is.
        for shade in Shade::ALL {
            wear(shade, Arc::new(Look::kicad()));
            for (place, back) in [(Over::Board, BOARD), (Over::Page, PAGE)] {
                over(Some(place));
                for ink in [TEXT, QUIET, ERROR, WARNING] {
                    assert!(ink.contrast(back) >= 4.5, "{ink:?} over a {place:?}");
                }
                assert_eq!(GROUND.rgba(), back.rgba());
                over(None);
            }
            assert!(TEXT.contrast(PANEL) >= 4.5);
        }
    }
}
