//! Default colours.

use crate::Paint;
use ecad_board::Layer;
use ecad_scene::{Scene, Surface};

pub const BACKGROUND: [f32; 4] = hex(0x0E1116, 1.0);

const fn hex(rgb: u32, alpha: f32) -> [f32; 4] {
    let [_, r, g, b] = rgb.to_be_bytes();
    [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, alpha]
}

const INNER: [u32; 8] = [
    0xD9A441, 0x3FB68B, 0xB07CE8, 0xE0739B, 0x57B8D9, 0x9BBF4A, 0xE58A4E, 0x7E8CF0,
];

pub fn color(s: Surface) -> [f32; 4] {
    match s {
        Surface::PlatedHoles => hex(0x0E1116, 1.0),
        Surface::BareHoles => hex(0x26303B, 1.0),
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
    order.extend([
        Surface::PlatedHoles,
        Surface::BareHoles,
        layer(near),
        layer(Layer::EDGE),
    ]);
    order
        .into_iter()
        .map(|surface| Paint {
            surface,
            color: color(surface),
        })
        .collect()
}
