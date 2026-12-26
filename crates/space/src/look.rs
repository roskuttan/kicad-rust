use ecad_board::{Board, Layer};

/// Colours of the board itself, as sRGB. The last number says how much it hides, 1 for all.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Look {
    /// Front and back.
    pub mask: [[f32; 4]; 2],
    pub silk: [[f32; 4]; 2],
    /// Copper that lies open.
    pub finish: [f32; 4],
    pub copper: [f32; 4],
    pub paste: [f32; 4],
    pub body: [f32; 4],
    /// Whether there is any solder mask, front and back.
    pub has_mask: [bool; 2],
}

const fn rgb(r: u8, g: u8, b: u8, a: f32) -> [f32; 4] {
    [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, a]
}

const MASK: f32 = 0.83;

/// The names that KiCad offers, as such boards look when they come from the factory. Green and black
/// are measured in a photo.
const MASKS: [(&str, [f32; 4]); 16] = [
    ("Green", rgb(3, 78, 48, MASK)),
    ("Light Green", rgb(91, 168, 12, MASK)),
    ("Saturated Green", rgb(13, 104, 11, MASK)),
    ("Red", rgb(152, 14, 20, MASK)),
    ("Light Red", rgb(210, 40, 14, MASK)),
    ("Red/Orange", rgb(239, 53, 41, MASK)),
    ("Blue", rgb(6, 48, 132, MASK)),
    ("Light Blue 1", rgb(54, 79, 116, MASK)),
    ("Light Blue 2", rgb(61, 85, 130, MASK)),
    ("Green/Blue", rgb(21, 70, 80, MASK)),
    ("Black", rgb(11, 13, 16, MASK)),
    ("White", rgb(226, 227, 224, MASK)),
    ("Purple", rgb(52, 14, 84, MASK)),
    ("Light Purple", rgb(119, 31, 91, MASK)),
    ("Yellow", rgb(200, 158, 8, MASK)),
    ("User defined", rgb(128, 128, 128, MASK)),
];
const SILKS: [(&str, [f32; 4]); 7] = [
    ("Green", rgb(20, 51, 36, 1.0)),
    ("Red", rgb(181, 19, 21, 1.0)),
    ("Blue", rgb(2, 59, 162, 1.0)),
    ("Black", rgb(11, 11, 11, 1.0)),
    ("White", rgb(245, 245, 245, 1.0)),
    ("Purple", rgb(32, 2, 53, 1.0)),
    ("Yellow", rgb(194, 195, 0, 1.0)),
];
const BODIES: [(&str, [f32; 4]); 5] = [
    ("FR4 natural", rgb(109, 116, 75, 0.9)),
    ("PTFE natural", rgb(252, 252, 250, 0.9)),
    ("Polyimide", rgb(205, 130, 0, 0.7)),
    ("Phenolic natural", rgb(92, 17, 6, 0.9)),
    ("Aluminum", rgb(213, 213, 213, 1.0)),
];
const COPPER: [f32; 4] = rgb(184, 115, 50, 1.0);
const GOLD: [f32; 4] = rgb(191, 156, 59, 1.0);
const SILVER: [f32; 4] = rgb(213, 213, 213, 1.0);
const TIN: [f32; 4] = rgb(176, 176, 176, 1.0);

/// The colours that every maker has, by the names that KiCad knows, and how they look.
pub fn usual_masks() -> impl Iterator<Item = (&'static str, [f32; 4])> {
    let usual = ["Green", "Red", "Yellow", "Blue", "White", "Black", "Purple"];
    usual.into_iter().filter_map(|u| MASKS.iter().find(|m| m.0 == u).copied())
}

impl Look {
    pub fn new(board: &Board) -> Look {
        let doc = &board.doc;
        let setup = doc.find(doc.root(), "setup");
        let stackup = setup.and_then(|n| doc.find(n, "stackup"));
        let word = |node, name| Some(doc.text(doc.arg(doc.find(node, name)?, 0)?).into_owned());
        // The colour of a layer, or of what lies between the copper.
        let color = |layer: Option<Layer>| {
            let named =
                |n: &_| doc.arg(*n, 0).is_some_and(|a| Layer::from_name(&doc.text(a)) == layer);
            word(doc.find_all(stackup?, "layer").find(named)?, "color")
        };
        let mask = |layer| known(&MASKS, color(Some(layer)), MASKS[0].1);
        let silk = |layer| known(&SILKS, color(Some(layer)), rgb(240, 240, 240, 1.0));
        let finish = stackup.and_then(|n| word(n, "copper_finish")).unwrap_or_default();
        let finish = finish.to_ascii_lowercase();
        let finish = match finish.as_str() {
            f if f.ends_with("osp") => COPPER,
            f if f.starts_with("hal") || f.starts_with("hasl") || f.ends_with("hal") => TIN,
            f if f.ends_with("tin") || f.ends_with("nickel") => TIN,
            f if f.ends_with("silver") => SILVER,
            _ => GOLD,
        };
        let has = |layer| board.layers.iter().any(|l| l.layer == layer);
        Look {
            mask: [mask(Layer::F_MASK), mask(Layer::B_MASK)],
            silk: [silk(Layer::F_SILK), silk(Layer::B_SILK)],
            finish,
            copper: COPPER,
            paste: rgb(140, 142, 146, 1.0),
            body: known(&BODIES, color(None), rgb(110, 115, 77, 0.9)),
            has_mask: [has(Layer::F_MASK), has(Layer::B_MASK)],
        }
    }
}

fn known(names: &[(&str, [f32; 4])], name: Option<String>, usual: [f32; 4]) -> [f32; 4] {
    let Some(name) = name else { return usual };
    if let Some(hex) = name.strip_prefix('#') {
        let part = |i| Some(u8::from_str_radix(hex.get(i..i + 2)?, 16).ok()? as f32 / 255.0);
        if let (Some(r), Some(g), Some(b)) = (part(0), part(2), part(4)) {
            return [r, g, b, part(6).unwrap_or(usual[3])];
        }
    }
    names.iter().find(|(n, _)| n.eq_ignore_ascii_case(&name)).map_or(usual, |n| n.1)
}
