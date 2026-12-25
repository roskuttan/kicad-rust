//! What a board is made of, from the front to the back.

use ecad_board::{Board, Layer};
use ecad_geom::{MM, Nm, parse_mm};
use ecad_sexpr::NodeId;

const COPPER: Nm = 35_000;
const MASK: Nm = 10_000;
const NOT_SPECIFIED: &str = "Not specified";
const NORMAL_COLORS: [&str; 6] = ["Green", "Red", "Blue", "Black", "White", "Yellow"];

/// Colors that board houses do not know by name.
const MASK_COLORS: [(&str, [u8; 3]); 2] =
    [("Purple", [80, 0, 80]), ("User defined", [128, 128, 128])];
const CORE_COLORS: [(&str, [u8; 3]); 6] = [
    ("FR4 natural", [109, 116, 75]),
    ("PTFE natural", [252, 252, 250]),
    ("Polyimide", [205, 130, 0]),
    ("Phenolic natural", [92, 17, 6]),
    ("Aluminum", [213, 213, 213]),
    ("User defined", [128, 128, 128]),
];

/// One sheet of material. Cores and prepregs can be made of several.
#[derive(Clone, Default)]
pub struct Sheet {
    pub thickness: Nm,
    material: String,
    color: String,
    pub permittivity: f64,
    pub loss: f64,
}

#[derive(Clone)]
pub struct Level {
    /// `None` between copper layers.
    pub layer: Option<Layer>,
    pub kind: String,
    pub sheets: Vec<Sheet>,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum EdgeConnector {
    #[default]
    None,
    Plain,
    Bevelled,
}

pub struct Stackup {
    pub levels: Vec<Level>,
    pub finish: String,
    pub controlled_impedance: bool,
    pub edge_connector: EdgeConnector,
    pub edge_plating: bool,
    /// Whether the board describes exactly the layers it has, or none.
    pub complete: bool,
}

impl Level {
    fn new(layer: Option<Layer>) -> Level {
        let (kind, sheet) = match layer {
            None => {
                let material = "FR4".to_owned();
                let sheet = Sheet { material, permittivity: 4.5, loss: 0.02, ..Sheet::default() };
                ("core", sheet)
            }
            Some(l) if l.is_copper() => ("copper", Sheet { thickness: COPPER, ..Sheet::default() }),
            Some(Layer::F_MASK | Layer::B_MASK) => {
                ("soldermask", Sheet { thickness: MASK, permittivity: 3.3, ..Sheet::default() })
            }
            Some(Layer::F_PASTE | Layer::B_PASTE) => ("solderpaste", Sheet::default()),
            _ => ("silkscreen", Sheet { permittivity: 1.0, ..Sheet::default() }),
        };
        Level { layer, kind: kind.to_owned(), sheets: vec![sheet] }
    }

    pub fn material(&self, sheet: &Sheet) -> Option<String> {
        // Whether to name it depends on the first sheet alone.
        specified(&self.sheets[0].material).then(|| sheet.material.clone())
    }

    /// In the form that Gerber job files use.
    pub fn color(&self, sheet: &Sheet) -> Option<String> {
        let color = sheet.color.as_str();
        if !specified(color) {
            return None;
        }
        let rgb = |[r, g, b]: [u8; 3]| format!("R{r}G{g}B{b}");
        if let Some(hex) = color.strip_prefix('#') {
            let part = |i| hex.get(i..i + 2).and_then(|h| u8::from_str_radix(h, 16).ok());
            return Some(rgb([0, 2, 4].map(|i| part(i).unwrap_or(0))));
        }
        let special: &[_] = if self.layer.is_none() { &CORE_COLORS } else { &MASK_COLORS };
        let known = special.iter().find(|(name, _)| *name == color);
        let known = known.filter(|_| !NORMAL_COLORS.contains(&color));
        Some(known.map_or(color.to_owned(), |(_, c)| rgb(*c)))
    }
}

fn specified(value: &str) -> bool {
    !value.is_empty() && !value.eq_ignore_ascii_case(NOT_SPECIFIED)
}

impl Stackup {
    pub fn new(board: &Board) -> Stackup {
        let doc = &board.doc;
        let setup = doc.find(doc.root(), "setup");
        let node = setup.and_then(|n| doc.find(n, "stackup"));
        let word = |name| {
            let n = node.and_then(|n| doc.find(n, name)).and_then(|n| doc.arg(n, 0))?;
            Some(doc.text(n).into_owned())
        };
        let usual = usual(board);
        let listed = node.map(|n| read(board, n));
        let (levels, complete) = match listed {
            Some(listed) => matched(usual, &listed),
            // Without any setup, KiCad has nothing to say about thickness.
            None => (usual, setup.is_some()),
        };
        Stackup {
            levels,
            complete,
            finish: word("copper_finish").unwrap_or("None".to_owned()),
            controlled_impedance: word("dielectric_constraints").is_some_and(|w| w == "yes"),
            edge_plating: word("edge_plating").is_some_and(|w| w == "yes"),
            edge_connector: match word("edge_connector").as_deref() {
                Some("yes") => EdgeConnector::Plain,
                Some("bevelled") => EdgeConnector::Bevelled,
                _ => EdgeConnector::None,
            },
        }
    }
}

/// The layers the board has, with everything as it usually is.
fn usual(board: &Board) -> Vec<Level> {
    let has = |layer| board.layers.iter().any(|l| l.layer == layer);
    let copper: Vec<_> = crate::copper_layers(board).collect();
    let masks = [Layer::F_MASK, Layer::B_MASK].into_iter().filter(|&l| has(l)).count();
    let solid = COPPER * copper.len() as Nm + MASK * masks as Nm;
    let between = (board.thickness - solid) / (copper.len() as Nm - 1).max(1);
    let mut levels = Vec::new();
    let outside = |levels: &mut Vec<Level>, layer, kind: &str| {
        if has(layer) {
            levels.push(Level { kind: kind.to_owned(), ..Level::new(Some(layer)) });
        }
    };
    outside(&mut levels, Layer::F_SILK, "Top Silk Screen");
    outside(&mut levels, Layer::F_PASTE, "Top Solder Paste");
    outside(&mut levels, Layer::F_MASK, "Top Solder Mask");
    for (i, &layer) in copper.iter().enumerate() {
        if i > 0 {
            let mut level = Level::new(None);
            level.sheets[0].thickness = between;
            levels.push(level);
        }
        levels.push(Level::new(Some(layer)));
    }
    outside(&mut levels, Layer::B_MASK, "Bottom Solder Mask");
    outside(&mut levels, Layer::B_PASTE, "Bottom Solder Paste");
    outside(&mut levels, Layer::B_SILK, "Bottom Silk Screen");
    levels
}

fn read(board: &Board, node: NodeId) -> Vec<Level> {
    let doc = &board.doc;
    let mut levels: Vec<Level> = Vec::new();
    for n in doc.find_all(node, "layer") {
        let name = doc.arg(n, 0).map(|a| doc.text(a)).unwrap_or_default();
        let layer = Layer::from_name(&name).filter(|l| l.name() == name);
        if layer.is_some() && levels.iter().any(|l| l.layer == layer) {
            // Old versions could write everything twice.
            break;
        }
        let mut level = Level::new(layer);
        for a in doc.args(n).skip(1) {
            let Some(head) = doc.head(a) else {
                if doc.raw(a) == "addsublayer" {
                    level.sheets.push(Sheet { permittivity: 1.0, ..Sheet::default() });
                }
                continue;
            };
            let Some(value) = doc.arg(a, 0).map(|v| doc.text(v).into_owned()) else { continue };
            let Some(sheet) = level.sheets.last_mut() else { continue };
            let number = value.parse().unwrap_or(0.0);
            match head {
                "type" => level.kind = value,
                "thickness" => sheet.thickness = parse_mm(&value).unwrap_or(0),
                "material" => sheet.material = value,
                "color" => sheet.color = value,
                "epsilon_r" => sheet.permittivity = number,
                "loss_tangent" => sheet.loss = number,
                _ => {}
            }
        }
        levels.push(level);
    }
    levels
}

/// Takes from `listed` what the board has, and tells whether that was all of it.
fn matched(usual: Vec<Level>, listed: &[Level]) -> (Vec<Level>, bool) {
    // Those between copper layers belong together by their order.
    fn keys(levels: &[Level]) -> Vec<(Option<Layer>, usize)> {
        let mut count = 0;
        let key = |l: &Level| {
            count += usize::from(l.layer.is_none());
            (l.layer, if l.layer.is_none() { count } else { 0 })
        };
        levels.iter().map(key).collect()
    }
    let (wanted, given) = (keys(&usual), keys(listed));
    let mut complete = given.iter().all(|k| wanted.contains(k));
    let pick = |(level, key)| match given.iter().position(|k| *k == key) {
        Some(i) => listed[i].clone(),
        None => {
            complete = false;
            level
        }
    };
    (usual.into_iter().zip(wanted).map(pick).collect(), complete)
}

/// In millimetres, to a tenth of a micrometre.
pub fn mm(length: Nm) -> f64 {
    let text = format!("{:.4}", length as f64 * (1.0 / MM as f64));
    text.parse().unwrap_or(0.0)
}

/// Material and thickness of what is between the copper layers, from the front to the back.
pub fn between_copper(board: &Board) -> Vec<(String, Nm)> {
    let mut out: Vec<(String, Nm)> = Vec::new();
    let mut inside = false;
    for level in Stackup::new(board).levels {
        if level.layer.is_some_and(|l| l.is_copper()) {
            out.push((String::new(), 0));
            inside = true;
        } else if let (true, None, Some(last)) = (inside, level.layer, out.last_mut()) {
            for sheet in &level.sheets {
                if last.0.is_empty() {
                    last.0.clone_from(&sheet.material);
                }
                last.1 += sheet.thickness;
            }
        }
    }
    // Nothing comes after the last copper.
    out.pop();
    out
}
