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

impl Color {
    /// How bright it looks, 0 to 1.
    pub fn brightness(self) -> f32 {
        let line = |v: f32| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
        let [r, g, b, _] = self.0;
        0.2126 * line(r) + 0.7152 * line(g) + 0.0722 * line(b)
    }

    /// Contrast to another colour, 1 to 21. Text needs 4.5, signs and edges of fields need 3.
    pub fn contrast(self, other: Color) -> f32 {
        let (a, b) = (self.brightness(), other.brightness());
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    /// The same colour, brighter if it is too dark to be read on a panel.
    pub fn on_panel(self) -> Color {
        let [r, g, b, _] = self.0;
        let own = Color([r, g, b, 1.0]);
        let steps = (0..=10).map(|i| own.mix(Color::hex(0xFFFFFF), i as f32 / 10.0));
        steps.into_iter().find(|c| c.contrast(PANEL) >= 4.5).unwrap_or(TEXT)
    }

    /// What is written on a field of this colour.
    pub fn ink(self) -> Color {
        if self.contrast(INK) >= self.contrast(TEXT) { INK } else { TEXT }
    }
}

// The interface has no colour of its own, so that the only colours on screen are those of the
// design. What is active is lit in the colour of the layer one works on: see `Ui::light`.

/// Behind the design, and the seams between panels.
pub const GROUND: Color = Color::hex(0x121211);
pub const PANEL: Color = Color::hex(0x282826);
/// Lines inside panels, and the edge of windows over the design. Only for order: what can be
/// used has a `CONTROL` edge, or none.
pub const PANEL_EDGE: Color = Color::hex(0x474642);
/// Edge of fields and buttons.
pub const CONTROL: Color = Color::hex(0x7A7770);
/// Where one types.
pub const FIELD: Color = Color::hex(0x1A1A19);
pub const HOVER: Color = Color::hex(0x353532);
pub const PRESSED: Color = Color::hex(0x44433F);
pub const TEXT: Color = Color::hex(0xF1EFE8);
pub const QUIET: Color = Color::hex(0xBCB9B0);
pub const FAINT: Color = Color::hex(0xA4A198);
/// Written on light fields.
pub const INK: Color = Color::hex(0x161615);
pub const ERROR: Color = Color::hex(0xFF8A70);
pub const WARNING: Color = Color::hex(0xF5C04A);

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

    #[test]
    fn everything_can_be_read() {
        for ink in [TEXT, QUIET, FAINT, ERROR, WARNING] {
            for back in [PANEL, HOVER, FIELD] {
                let c = ink.contrast(back);
                assert!(c >= 4.5, "{ink:?} on {back:?}: {c}");
            }
        }
        for ink in [TEXT, QUIET] {
            assert!(ink.contrast(PRESSED) >= 4.5);
        }
        assert!(CONTROL.contrast(PANEL) >= 3.0);
    }

    #[test]
    fn light_of_any_layer_can_be_read() {
        for rgb in [0xE2574C, 0x4C8DE2, 0x1D8A4E, 0x000000, 0x2B4C9B, 0xFFFFFF] {
            let light = Color::hex(rgb).on_panel();
            assert!(light.contrast(PANEL) >= 4.5);
            assert!(light.contrast(light.ink()) >= 4.5);
        }
    }
}
