//! The colours of designs: the usual ones, and others to choose from.

use crate::Paint;
use ecad_board::Layer;
use ecad_scene::{Ink, Scene, Surface};
use std::collections::HashMap;

mod kicad;

pub const BACKGROUND: [f32; 4] = hex(0x121211, 1.0);

const fn hex(rgb: u32, alpha: f32) -> [f32; 4] {
    let [_, r, g, b] = rgb.to_be_bytes();
    [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, alpha]
}

const INNER: [u32; 8] =
    [0xD9A441, 0x3FB68B, 0xB07CE8, 0xE0739B, 0x57B8D9, 0x9BBF4A, 0xE58A4E, 0x7E8CF0];

pub fn color(s: Surface) -> [f32; 4] {
    match s {
        Surface::PlatedHoles => hex(0x121211, 1.0),
        Surface::BareHoles => hex(0x34332F, 1.0),
        Surface::Ink(_, Some(c)) => c.0.map(|v| v as f32 / 255.0),
        Surface::Ink(i, None) => ink(i),
        Surface::Layer(l) => match l {
            Layer::F_CU => hex(0xE2574C, 0.82),
            Layer::B_CU => hex(0x4C8DE2, 0.82),
            Layer::F_SILK => hex(0xF0EBDD, 0.95),
            Layer::B_SILK => hex(0xC7A8D8, 0.95),
            Layer::F_MASK => hex(0xB04A8F, 0.35),
            Layer::B_MASK => hex(0x2FA08F, 0.35),
            Layer::F_PASTE => hex(0xB9A1A1, 0.5),
            Layer::B_PASTE => hex(0x8FA9BD, 0.5),
            Layer::F_FAB => hex(0x9AA3AD, 0.7),
            Layer::B_FAB => hex(0x5D6F8A, 0.7),
            Layer::F_COURTYARD => hex(0xE879C6, 0.6),
            Layer::B_COURTYARD => hex(0x58D0D0, 0.6),
            Layer::EDGE => hex(0xF2D45C, 1.0),
            l => match l.copper_depth() {
                Some(depth) => hex(INNER[(depth as usize + 7) % INNER.len()], 0.75),
                None => hex(0x8A94A0, 0.6),
            },
        },
    }
}

/// The layers to show at first, from the bottom up, seen from the front or the back.
pub fn layers(scene: &Scene, from_back: bool) -> Vec<Paint> {
    let mut copper: Vec<Layer> = scene
        .sheets
        .iter()
        .filter_map(|s| match s.surface {
            Surface::Layer(l) if l.is_copper() => Some(l),
            _ => None,
        })
        .collect();
    copper.sort_by_key(|l| std::cmp::Reverse(l.copper_depth()));
    let (near, far) = if from_back {
        copper.reverse();
        (Layer::B_SILK, Layer::F_SILK)
    } else {
        (Layer::F_SILK, Layer::B_SILK)
    };
    let layer = |l| Surface::Layer(l);
    let mut order = vec![layer(far)];
    order.extend(copper.into_iter().map(layer));
    order.extend([Surface::PlatedHoles, Surface::BareHoles, layer(near), layer(Layer::EDGE)]);
    order.into_iter().map(|surface| Paint { surface, color: color(surface) }).collect()
}

pub const PAPER: [f32; 4] = hex(0xF7F5F0, 1.0);

fn ink(i: Ink) -> [f32; 4] {
    match i {
        Ink::Picture => [1.0; 4],
        Ink::Frame => hex(0x6B6F76, 1.0),
        Ink::SheetFill => hex(0xFFFFFF, 0.0),
        Ink::BodyFill => hex(0xFFF3C4, 1.0),
        Ink::NoteFill => hex(0xFFFFFF, 0.0),
        Ink::RuleArea => hex(0xC2413B, 1.0),
        Ink::Note => hex(0x2B4C9B, 1.0),
        Ink::Sheet | Ink::Body | Ink::Pin => hex(0x8C2F2B, 1.0),
        Ink::SheetName | Ink::Reference | Ink::Value => hex(0x0F6B70, 1.0),
        Ink::SheetFile | Ink::SheetPin | Ink::SheetLabel => hex(0x7A5C12, 1.0),
        Ink::SheetField | Ink::Field => hex(0x7B2E86, 1.0),
        Ink::Bus => hex(0x1F3C99, 1.0),
        Ink::Wire | Ink::Junction => hex(0x1D8A4E, 1.0),
        Ink::PinName => hex(0x0F6B70, 1.0),
        Ink::PinNumber => hex(0xA63A34, 1.0),
        Ink::LocalLabel => hex(0x23272E, 1.0),
        Ink::GlobalLabel => hex(0xA03030, 1.0),
        Ink::Flag => hex(0x55606E, 1.0),
        Ink::NoConnect => hex(0x1F3C99, 1.0),
        Ink::NotFitted => hex(0xDC2F35, 0.8),
    }
}

/// Everything on a page of a schematic, from the bottom up.
pub fn inks(scene: &Scene) -> Vec<Paint> {
    let mut surfaces: Vec<(Ink, Surface)> = scene
        .sheets
        .iter()
        .filter_map(|s| match s.surface {
            Surface::Ink(i, _) => Some((i, s.surface)),
            _ => None,
        })
        .collect();
    surfaces.sort_by_key(|(i, _)| *i);
    surfaces.into_iter().map(|(_, surface)| Paint { surface, color: color(surface) }).collect()
}

/// How light a colour looks, 0 to 1.
pub fn brightness([r, g, b, _]: [f32; 4]) -> f32 {
    let line = |v: f32| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
    0.2126 * line(r) + 0.7152 * line(g) + 0.0722 * line(b)
}

/// 1 to 21. Text needs 4.5, signs and lines need 3.
pub fn contrast(a: [f32; 4], b: [f32; 4]) -> f32 {
    let (a, b) = (brightness(a), brightness(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// The colour itself, or as much lighter or darker as it needs to stand out from what is behind it.
pub fn readable(color: [f32; 4], back: [f32; 4], least: f32) -> [f32; 4] {
    let end = if is_dark(back) { 1.0 } else { 0.0 };
    let at = |i: i32| {
        let t = i as f32 / 20.0;
        let [r, g, b, a] = color;
        let [r, g, b] = [r, g, b].map(|v| v + (end - v) * t);
        [r, g, b, a]
    };
    (0..20).map(at).find(|c| contrast(*c, back) >= least).unwrap_or(at(20))
}

pub fn is_dark(back: [f32; 4]) -> bool {
    brightness(back) < 0.18
}

/// The colours of a design: of boards and of the pages of schematics.
#[derive(Clone, PartialEq, Debug)]
pub struct Look {
    pub name: String,
    /// What is behind a board, and behind a page.
    pub board: [f32; 4],
    pub page: [f32; 4],
    layers: HashMap<Layer, [f32; 4]>,
    inks: HashMap<Ink, [f32; 4]>,
    bare_holes: [f32; 4],
}

impl Look {
    fn new(name: &str, board: u32, page: u32, bare: u32, ink: impl Fn(Ink) -> [f32; 4]) -> Look {
        Look {
            name: name.to_owned(),
            board: hex(board, 1.0),
            page: hex(page, 1.0),
            layers: HashMap::new(),
            inks: Ink::ALL.into_iter().map(|i| (i, ink(i))).collect(),
            bare_holes: hex(bare, 1.0),
        }
    }

    /// The one that goes by this name in commands.
    pub fn named(name: &str) -> Option<Look> {
        Some(match name {
            "dark" => Look::dark(),
            "light" => Look::light(),
            "contrast" => Look::strong(),
            "kicad" => Look::kicad(),
            _ => return None,
        })
    }

    /// Light things on a dark ground.
    pub fn dark() -> Look {
        Look::new("Dark", 0x121211, 0x121211, 0x34332F, dark_ink)
    }

    /// Dark things on paper.
    pub fn light() -> Look {
        let mut out = Look::new("Light", 0xF7F5F0, 0xF7F5F0, 0xCFCBC1, ink);
        // What lies further down gets lighter on paper, so copper begins darker.
        out.layers = [
            (Layer::F_CU, 0xCC352B, 0.86),
            (Layer::B_CU, 0x1F5FBF, 0.86),
            (Layer::F_SILK, 0x3B3A36, 0.95),
            (Layer::B_SILK, 0x7A5A8C, 0.95),
        ]
        .map(|(l, rgb, a)| (l, hex(rgb, a)))
        .into();
        out.stand_out(3.0)
    }

    /// For eyes that need it, or a room full of sun.
    pub fn strong() -> Look {
        let mut out = Look::new("High contrast", 0x000000, 0x000000, 0x4A4A4A, dark_ink);
        out.layers = [(Layer::F_SILK, 0xFFFFFF, 1.0)].map(|(l, rgb, a)| (l, hex(rgb, a))).into();
        out.stand_out(4.5)
    }

    /// Makes each layer and each line lighter or darker until it can be told from the ground.
    fn stand_out(mut self, least: f32) -> Look {
        for l in (0..Layer::COUNT).filter_map(Layer::from_index) {
            let color = self.color(Surface::Layer(l));
            self.layers.insert(l, readable(color, self.board, least));
        }
        for (i, color) in &mut self.inks {
            if !i.is_fill() && !matches!(i, Ink::Frame | Ink::Picture) {
                *color = readable(*color, self.page, least.max(4.5));
            }
        }
        self
    }

    pub fn color(&self, s: Surface) -> [f32; 4] {
        match s {
            Surface::Layer(l) => self.layers.get(&l).copied().unwrap_or_else(|| color(s)),
            // One looks through them.
            Surface::PlatedHoles => self.board,
            Surface::BareHoles => self.bare_holes,
            Surface::Ink(_, Some(c)) => {
                let c = c.0.map(|v| v as f32 / 255.0);
                // Somebody chose it for white paper.
                if is_dark(self.page) { on_dark(c) } else { c }
            }
            Surface::Ink(i, None) => self.inks.get(&i).copied().unwrap_or_else(|| ink(i)),
        }
    }

    fn painted(&self, mut paints: Vec<Paint>) -> Vec<Paint> {
        paints.iter_mut().for_each(|p| p.color = self.color(p.surface));
        paints
    }

    /// As [`layers`], in these colours.
    pub fn layers(&self, scene: &Scene, from_back: bool) -> Vec<Paint> {
        self.painted(layers(scene, from_back))
    }

    /// As [`inks`], in these colours.
    pub fn inks(&self, scene: &Scene) -> Vec<Paint> {
        self.painted(inks(scene))
    }
}

fn on_dark([r, g, b, a]: [f32; 4]) -> [f32; 4] {
    let light = 0.3 * r + 0.59 * g + 0.11 * b;
    let up = ((0.5 - light) / (1.0 - light)).max(0.0);
    [r + (1.0 - r) * up, g + (1.0 - g) * up, b + (1.0 - b) * up, a]
}

/// What the app draws schematics with.
fn dark_ink(i: Ink) -> [f32; 4] {
    let (rgb, alpha) = match i {
        Ink::Picture => (0xFFFFFF, 1.0),
        Ink::Frame => (0x5E5C55, 1.0),
        Ink::SheetFill => (0xB8B2A3, 0.05),
        Ink::BodyFill => (0x222120, 1.0),
        Ink::NoteFill => (0xFFFFFF, 0.0),
        Ink::RuleArea => (0xE0635C, 1.0),
        Ink::Note => (0x93A7BD, 1.0),
        Ink::Sheet => (0xBDB6A6, 1.0),
        Ink::Body | Ink::Pin => (0xBDB6A6, 1.0),
        Ink::SheetName | Ink::Reference => (0xF1EFE8, 1.0),
        Ink::Value => (0xD9B36C, 1.0),
        Ink::PinName => (0xD5D1C6, 1.0),
        Ink::SheetFile => (0x85827A, 1.0),
        Ink::SheetPin | Ink::SheetLabel => (0x9FE0BE, 1.0),
        Ink::SheetField | Ink::Field => (0x85827A, 1.0),
        Ink::Bus => (0x5AA0F2, 1.0),
        Ink::Wire | Ink::Junction => (0x58C48A, 1.0),
        Ink::PinNumber => (0x9A978E, 1.0),
        Ink::LocalLabel => (0x9FE0BE, 1.0),
        Ink::GlobalLabel => (0xFF9A7D, 1.0),
        Ink::Flag => (0x9A978E, 1.0),
        Ink::NoConnect => (0xFF9A7D, 1.0),
        Ink::NotFitted => (0xDC4B50, 0.8),
    };
    hex(rgb, alpha)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dark_ink_becomes_readable_and_light_ink_stays() {
        let light = |c: [f32; 4]| 0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2];
        assert!((light(on_dark([0.0, 0.0, 0.0, 1.0])) - 0.5).abs() < 0.01);
        assert!((light(on_dark([0.0, 0.0, 0.8, 1.0])) - 0.5).abs() < 0.01);
        assert_eq!(on_dark([1.0, 1.0, 0.0, 1.0]), [1.0, 1.0, 0.0, 1.0]);
    }

    #[test]
    fn all_lines_stand_out_from_the_ground() {
        for (look, least) in [(Look::light(), 3.0), (Look::strong(), 4.5)] {
            for l in (0..Layer::COUNT).filter_map(Layer::from_index) {
                let c = contrast(look.color(Surface::Layer(l)), look.board);
                assert!(c >= least, "{} on {}: {c}", l.name(), look.name);
            }
        }
        for look in [Look::dark(), Look::light(), Look::strong(), Look::kicad()] {
            for i in [Ink::Wire, Ink::Body, Ink::Pin, Ink::Reference, Ink::Value, Ink::LocalLabel] {
                let c = contrast(look.color(Surface::Ink(i, None)), look.page);
                assert!(c >= 3.0, "{i:?} on {}: {c}", look.name);
            }
        }
    }

    #[test]
    fn the_dark_look_is_the_usual_one() {
        let (look, l) = (Look::dark(), Surface::Layer(Layer::F_CU));
        assert_eq!((look.board, look.color(l)), (BACKGROUND, color(l)));
        assert_eq!(look.color(Surface::PlatedHoles), color(Surface::PlatedHoles));
    }
}
