//! Colours and sizes of the interface. Sizes are in points: pixels at a scale of 1.

/// Red, green, blue and opacity, as on screen.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Color(pub [f32; 4]);

impl Color {
    pub const CLEAR: Color = Color([0.0; 4]);

    pub const fn hex(rgb: u32) -> Color {
        let [_, r, g, b] = rgb.to_be_bytes();
        Color([r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, 1.0])
    }

    /// The same colour at a part of its opacity.
    pub fn fade(self, by: f32) -> Color {
        let Color([r, g, b, a]) = self;
        Color([r, g, b, a * by])
    }

    pub fn mix(self, other: Color, t: f32) -> Color {
        Color(std::array::from_fn(|i| self.0[i] + (other.0[i] - self.0[i]) * t))
    }
}

pub const PANEL: Color = Color::hex(0x171B22);
pub const PANEL_EDGE: Color = Color::hex(0x2B323D);
pub const FIELD: Color = Color::hex(0x0F1318);
pub const HOVER: Color = Color::hex(0x232A34);
pub const PRESSED: Color = Color::hex(0x2C3541);
pub const TEXT: Color = Color::hex(0xE8EBEF);
pub const QUIET: Color = Color::hex(0x98A2B0);
pub const FAINT: Color = Color::hex(0x667080);
pub const ACCENT: Color = Color::hex(0x63E6BE);
pub const ON_ACCENT: Color = Color::hex(0x0B1512);
pub const ERROR: Color = Color::hex(0xFF7B72);
pub const WARNING: Color = Color::hex(0xFFC46B);

pub const MARGIN: f32 = 12.0;
pub const PADDING: f32 = 12.0;
pub const RADIUS: f32 = 10.0;
pub const SMALL_RADIUS: f32 = 6.0;
pub const ROW: f32 = 28.0;
pub const TITLE: f32 = 15.0;
pub const BODY: f32 = 13.0;
pub const SMALL: f32 = 11.5;
