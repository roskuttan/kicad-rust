use crate::Color;
use ecad_board::Layer;
use ecad_scene::Surface;

/// The colour of a board's layer on white paper. On top of each other they can still be told apart.
pub fn color(s: Surface) -> Color {
    let (rgb, opacity) = match s {
        Surface::PlatedHoles | Surface::BareHoles => (0xFFFFFF, 1.0),
        Surface::Ink(..) => (0x000000, 1.0),
        Surface::Layer(l) => match l {
            Layer::F_CU => (0xC8372D, 0.8),
            Layer::B_CU => (0x2F6FC4, 0.8),
            Layer::F_SILK | Layer::B_SILK | Layer::EDGE => (0x1A1A1A, 1.0),
            Layer::F_MASK | Layer::B_MASK => (0x7A3E8E, 0.4),
            Layer::F_PASTE | Layer::B_PASTE => (0x7D7D7D, 0.5),
            Layer::F_FAB | Layer::B_FAB => (0x55606E, 1.0),
            Layer::F_COURTYARD | Layer::B_COURTYARD => (0xC04A9C, 0.8),
            l if l.is_copper() => {
                const INNER: [u32; 6] =
                    [0xB07A1C, 0x23886A, 0x7D4CC2, 0xB8476F, 0x2787A8, 0x6B8C1F];
                (INNER[(l.copper_depth().unwrap_or(1) as usize + 5) % INNER.len()], 0.8)
            }
            _ => (0x4A5560, 1.0),
        },
    };
    let [_, r, g, b] = u32::to_be_bytes(rgb).map(|v| f32::from(v) / 255.0);
    [r, g, b, opacity]
}
