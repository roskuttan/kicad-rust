//! The colours of KiCad, and the files that it and others keep colours in.

use super::{Look, hex, ink};
use crate::look;
use ecad_board::Layer;
use ecad_scene::{Ink, Surface};
use serde_json::Value;

/// The names of layers in such a file.
const LAYERS: [(&str, Layer); 20] = [
    ("f_silks", Layer::F_SILK),
    ("b_silks", Layer::B_SILK),
    ("f_mask", Layer::F_MASK),
    ("b_mask", Layer::B_MASK),
    ("f_paste", Layer::F_PASTE),
    ("b_paste", Layer::B_PASTE),
    ("f_adhes", Layer::F_ADHES),
    ("b_adhes", Layer::B_ADHES),
    ("f_fab", Layer::F_FAB),
    ("b_fab", Layer::B_FAB),
    ("f_crtyd", Layer::F_COURTYARD),
    ("b_crtyd", Layer::B_COURTYARD),
    ("dwgs_user", Layer::DWGS),
    ("cmts_user", Layer::CMTS),
    ("eco1_user", Layer::ECO1),
    ("eco2_user", Layer::ECO2),
    ("edge_cuts", Layer::EDGE),
    ("margin", Layer::MARGIN),
    // Older files call them so.
    ("f_courtyard", Layer::F_COURTYARD),
    ("b_courtyard", Layer::B_COURTYARD),
];

/// What a line on a page is called in such a file.
const INKS: [(&str, &[Ink]); 26] = [
    ("worksheet", &[Ink::Frame]),
    ("sheet_background", &[Ink::SheetFill]),
    ("component_body", &[Ink::BodyFill]),
    ("note_background", &[Ink::NoteFill]),
    ("rule_area", &[Ink::RuleArea]),
    ("note", &[Ink::Note]),
    ("sheet", &[Ink::Sheet]),
    ("sheet_name", &[Ink::SheetName]),
    ("sheet_filename", &[Ink::SheetFile]),
    ("sheet_fields", &[Ink::SheetField]),
    ("sheet_label", &[Ink::SheetPin]),
    ("bus", &[Ink::Bus]),
    ("wire", &[Ink::Wire]),
    ("component_outline", &[Ink::Body]),
    ("pin", &[Ink::Pin]),
    ("pin_name", &[Ink::PinName]),
    ("pin_number", &[Ink::PinNumber]),
    ("reference", &[Ink::Reference]),
    ("value", &[Ink::Value]),
    ("fields", &[Ink::Field]),
    ("label_local", &[Ink::LocalLabel]),
    ("label_global", &[Ink::GlobalLabel]),
    ("label_hier", &[Ink::SheetLabel]),
    ("netclass_flag", &[Ink::Flag]),
    ("no_connect", &[Ink::NoConnect]),
    ("junction", &[Ink::Junction]),
];

/// As KiCad 11 draws boards at first, read off what its `kicad-cli` plots. That leaves out what is behind
/// a board, so this one is only known by eye.
const BOARD: [(Layer, u32); 20] = [
    (Layer::F_CU, 0xC83434),
    (Layer::B_CU, 0x4D7FC4),
    (Layer::F_ADHES, 0x840084),
    (Layer::B_ADHES, 0x000084),
    (Layer::F_PASTE, 0xB4A09A),
    (Layer::B_PASTE, 0x00C2C2),
    (Layer::F_SILK, 0xF2EDA1),
    (Layer::B_SILK, 0xE8B2A7),
    (Layer::F_MASK, 0xD864FF),
    (Layer::B_MASK, 0x02FFEE),
    (Layer::DWGS, 0xC2C2C2),
    (Layer::CMTS, 0x5994DC),
    (Layer::ECO1, 0xB4DBD2),
    (Layer::ECO2, 0xD8C852),
    (Layer::EDGE, 0xD0D2CD),
    (Layer::MARGIN, 0xFF26E2),
    (Layer::F_COURTYARD, 0xFF26E2),
    (Layer::B_COURTYARD, 0x26E9FF),
    (Layer::F_FAB, 0xAFAFAF),
    (Layer::B_FAB, 0x585D84),
];

const INNER: [u32; 12] = [
    0x7FC87F, 0xCE7D2C, 0x4FCBCB, 0xDB628B, 0xA7A5C6, 0x28CCD9, 0xE8B2A7, 0xF2EDA1, 0x8DCB81, 0xED7C33,
    0x5BC3EB, 0xF76F8E,
];

/// Of the layers `User.1` and on, again and again.
const OWN: [u32; 4] = [0xC2C2C2, 0x5994DC, 0xB4DBD2, 0xD8C852];

impl Look {
    /// As KiCad looks when nobody changed it.
    pub fn kicad() -> Look {
        let mut out = Look::new("KiCad", 0x001023, 0xF5F4EF, 0x2A3A4C, page_ink);
        let own = (1..=8).filter_map(|n| Some((Layer::from_name(&format!("User.{n}"))?, OWN[(n - 1) % 4])));
        let board = BOARD.into_iter().chain(own).chain((1..).zip(INNER).filter_map(|(n, c)| Some((Layer::inner(n)?, c))));
        for (l, rgb) in board {
            let [r, g, b, _] = hex(rgb, 1.0);
            out.lay(l, [r, g, b, 1.0]);
        }
        out
    }

    /// Sets the colour of a layer. KiCad says how much one sees through it elsewhere than here, so
    /// a colour without that gets the usual one.
    fn lay(&mut self, l: Layer, [r, g, b, a]: [f32; 4]) {
        let usual = look::color(Surface::Layer(l))[3];
        self.layers.insert(l, [r, g, b, if a < 1.0 { a } else { usual }]);
    }

    /// A colour file of KiCad. What it leaves out is as in KiCad.
    pub fn read(text: &str) -> Result<Look, String> {
        let json: Value = serde_json::from_str(text).map_err(|e| format!("This is no colour file: {e}"))?;
        let mut out = Look::kicad();
        let mut found = 0;
        let mut take = |v: &Value| {
            let c = color(v.as_str()?);
            found += c.is_some() as u32;
            c
        };
        let (board, page) = (&json["board"], &json["schematic"]);
        out.board = take(&board["background"]).unwrap_or(out.board);
        for (name, l) in LAYERS {
            if let Some(c) = take(&board[name]) {
                out.lay(l, c);
            }
        }
        for l in (0..Layer::COUNT).filter_map(Layer::from_index) {
            let value = match l.copper_depth() {
                Some(_) => {
                    let name = l.name().trim_end_matches(".Cu").to_ascii_lowercase();
                    &board["copper"][name]
                }
                // Those of people are called `user_1`.
                None if l.is_user() => &board[l.name().to_ascii_lowercase().replace('.', "_")],
                None => continue,
            };
            if let Some(c) = take(value) {
                out.lay(l, c);
            }
        }
        out.page = take(&page["background"]).unwrap_or(out.page);
        for (name, inks) in INKS {
            if let Some(c) = take(&page[name]) {
                out.inks.extend(inks.iter().map(|i| (*i, c)));
            }
        }
        if let Some(c) = take(&page["dnp_marker"]) {
            out.inks.insert(Ink::NotFitted, c);
        }
        if found == 0 {
            return Err("This file holds no colours of KiCad".to_owned());
        }
        // Holes are only a little lighter or darker than what is behind the board.
        let end = if super::is_dark(out.board) { 1.0 } else { 0.0 };
        let [r, g, b] = [0, 1, 2].map(|i| out.board[i] + (end - out.board[i]) * 0.17);
        out.bare_holes = [r, g, b, 1.0];
        if let Some(name) = json["meta"]["name"].as_str().filter(|n| !n.trim().is_empty()) {
            out.name = name.trim().to_owned();
        }
        Ok(out)
    }
}

/// The usual colours of pages are close to those of KiCad already. Here they are the same.
fn page_ink(i: Ink) -> [f32; 4] {
    let rgb = match i {
        Ink::Frame | Ink::Sheet | Ink::Body | Ink::Pin | Ink::GlobalLabel => 0x840000,
        Ink::BodyFill => 0xFFFFC2,
        Ink::RuleArea => 0xFF0000,
        Ink::Note => 0x0000C2,
        Ink::SheetName | Ink::SheetPin | Ink::PinName | Ink::Reference | Ink::Value => 0x006464,
        Ink::SheetFile | Ink::SheetLabel => 0x725600,
        Ink::SheetField | Ink::Field => 0x840084,
        Ink::Bus | Ink::NoConnect => 0x000084,
        Ink::Wire | Ink::Junction => 0x009600,
        Ink::PinNumber => 0xA90000,
        Ink::LocalLabel => 0x0F0F0F,
        Ink::Picture | Ink::SheetFill | Ink::NoteFill | Ink::Flag | Ink::NotFitted => return ink(i),
    };
    hex(rgb, 1.0)
}

/// `rgb(200, 52, 52)`, `rgba(2, 255, 238, 0.400)` or `#C83434`.
fn color(text: &str) -> Option<[f32; 4]> {
    let text = text.trim();
    if let Some(digits) = text.strip_prefix('#') {
        let value = u32::from_str_radix(digits, 16).ok()?;
        return match digits.len() {
            6 => Some(hex(value, 1.0)),
            8 => Some(hex(value >> 8, (value & 0xFF) as f32 / 255.0)),
            _ => None,
        };
    }
    let inside = text.strip_prefix("rgba(").or(text.strip_prefix("rgb("))?.strip_suffix(')')?;
    let all: Vec<f32> = inside.split(',').map(|v| v.trim().parse().ok()).collect::<Option<_>>()?;
    let part = |v: f32| (v / 255.0).clamp(0.0, 1.0);
    match all[..] {
        [r, g, b] => Some([part(r), part(g), part(b), 1.0]),
        [r, g, b, a] => Some([part(r), part(g), part(b), a.clamp(0.0, 1.0)]),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_colour_file_is_read() {
        let text = r##"{
            "board": {
                "background": "rgb(255, 255, 255)",
                "copper": { "f": "rgb(1, 2, 3)", "in2": "rgba(4, 5, 6, 0.500)", "b": "nonsense" },
                "f_silks": "#0A0B0C",
                "user_3": "rgb(7, 8, 9)"
            },
            "meta": { "name": "Paper", "version": 5 },
            "schematic": { "background": "rgb(0, 0, 0)", "wire": "rgb(255, 255, 0)" }
        }"##;
        let look = Look::read(text).unwrap();
        let rgb = |s: Surface| look.color(s).map(|v| (v * 255.0).round() as u8);
        let layer = |l| rgb(Surface::Layer(l));
        assert_eq!((&*look.name, look.board, look.page), ("Paper", [1.0; 4], [0.0, 0.0, 0.0, 1.0]));
        assert_eq!(layer(Layer::F_CU)[..3], [1, 2, 3]);
        assert_eq!(layer(Layer::inner(2).unwrap()), [4, 5, 6, 128]);
        assert_eq!(layer(Layer::F_SILK)[..3], [10, 11, 12]);
        assert_eq!(layer(Layer::from_name("User.3").unwrap())[..3], [7, 8, 9]);
        // What cannot be read, or is not there, is as in KiCad.
        assert_eq!(layer(Layer::B_CU)[..3], [0x4D, 0x7F, 0xC4]);
        assert_eq!(rgb(Surface::Ink(Ink::Wire, None)), [255, 255, 0, 255]);
        assert_eq!(rgb(Surface::Ink(Ink::Bus, None)), [0, 0, 0x84, 255]);
    }

    #[test]
    fn other_files_are_refused() {
        for text in ["", "{", "[]", "{\"board\": 3}", "{\"schematic\": {\"wire\": \"green\"}}"] {
            assert!(Look::read(text).is_err(), "{text}");
        }
    }
}
