//! Which layer of ours each class and subclass is.

use crate::allegro::blocks::{Block, LayerName, On};
use crate::allegro::file::File;
use ecad_import::board::{Layer, LayerDef, LayerKind, LayerSet};
use ecad_import::{Level, Report};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// The classes of drawings.
pub mod class {
    pub const BOARD: u8 = 0x01;
    pub const VALUE: u8 = 0x02;
    pub const DEVICE: u8 = 0x03;
    pub const DRAWING_FORMAT: u8 = 0x04;
    pub const CHECK: u8 = 0x05;
    pub const COPPER: u8 = 0x06;
    pub const MANUFACTURING: u8 = 0x07;
    pub const ANALYSIS: u8 = 0x08;
    pub const PACKAGE: u8 = 0x09;
    pub const PACKAGE_KEEPIN: u8 = 0x0a;
    pub const PACKAGE_KEEPOUT: u8 = 0x0b;
    pub const PIN: u8 = 0x0c;
    pub const REFERENCE: u8 = 0x0d;
    pub const ROUTE_KEEPIN: u8 = 0x0e;
    pub const ROUTE_KEEPOUT: u8 = 0x0f;
    pub const TOLERANCE: u8 = 0x10;
    pub const PART_NUMBER: u8 = 0x11;
    pub const VIA: u8 = 0x12;
    pub const VIA_KEEPOUT: u8 = 0x13;
    pub const ANTI_COPPER: u8 = 0x14;
    pub const BOUNDARY: u8 = 0x15;
    pub const REGION: u8 = 0x16;
}

use class::*;

/// Subclasses that all designs have.
const FIXED: &[(u8, u8, &str, Option<Layer>)] = &[
    (BOARD, 0xe9, "CUTOUT", Some(Layer::EDGE)),
    (BOARD, 0xea, "DESIGN_OUTLINE", Some(Layer::EDGE)),
    (BOARD, 0xeb, "CONSTRAINT_AREA", None),
    (BOARD, 0xec, "OFF_GRID_AREA", None),
    (BOARD, 0xed, "SOLDERMASK_BOTTOM", Some(Layer::B_MASK)),
    (BOARD, 0xee, "SOLDERMASK_TOP", Some(Layer::F_MASK)),
    (BOARD, 0xef, "ASSEMBLY_DETAIL", None),
    (BOARD, 0xf0, "SILKSCREEN_BOTTOM", Some(Layer::B_SILK)),
    (BOARD, 0xf1, "SILKSCREEN_TOP", Some(Layer::F_SILK)),
    (BOARD, 0xf2, "SWITCH_AREA_BOTTOM", None),
    (BOARD, 0xf3, "SWITCH_AREA_TOP", None),
    (BOARD, 0xf4, "BOTH_ROOMS", None),
    (BOARD, 0xf5, "ROOM_BOTTOM", None),
    (BOARD, 0xf6, "ROOM_TOP", None),
    (BOARD, 0xf7, "PLACE_GRID_BOTTOM", None),
    (BOARD, 0xf8, "PLACE_GRID_TOP", None),
    (BOARD, 0xf9, "DIMENSION", Some(Layer::DWGS)),
    (BOARD, 0xfa, "TOOLING_CORNERS", None),
    (BOARD, 0xfb, "ASSEMBLY_NOTES", None),
    (BOARD, 0xfc, "PLATING_BAR", None),
    (BOARD, 0xfd, "OUTLINE", Some(Layer::EDGE)),
    (DRAWING_FORMAT, 0xf8, "ORIGIN", None),
    (DRAWING_FORMAT, 0xf9, "REVISION_DATA", None),
    (DRAWING_FORMAT, 0xfa, "REVISION_BLOCK", None),
    (DRAWING_FORMAT, 0xfb, "TITLE_DATA", None),
    (DRAWING_FORMAT, 0xfc, "TITLE_BLOCK", None),
    (DRAWING_FORMAT, 0xfd, "FORMAT_OUTLINE", None),
    (MANUFACTURING, 0xf0, "CROSS_SECTION", None),
    (MANUFACTURING, 0xf1, "NO_PROBE_BOTTOM", None),
    (MANUFACTURING, 0xf2, "NO_PROBE_TOP", None),
    (MANUFACTURING, 0xf3, "AUTOSILK_BOTTOM", Some(Layer::B_SILK)),
    (MANUFACTURING, 0xf4, "AUTOSILK_TOP", Some(Layer::F_SILK)),
    (MANUFACTURING, 0xf5, "PROBE_BOTTOM", None),
    (MANUFACTURING, 0xf6, "PROBE_TOP", None),
    (MANUFACTURING, 0xf7, "DRILL_FIGURE", None),
    (MANUFACTURING, 0xf8, "DRILL_LEGEND", None),
    (MANUFACTURING, 0xf9, "NO_GLOSS_INTERNAL", None),
    (MANUFACTURING, 0xfa, "NO_GLOSS_BOTTOM", None),
    (MANUFACTURING, 0xfb, "NO_GLOSS_TOP", None),
    (MANUFACTURING, 0xfc, "NO_GLOSS_ALL", None),
    (MANUFACTURING, 0xfd, "PHOTOPLOT_OUTLINE", None),
    (PACKAGE, 0xec, "PASTEMASK_BOTTOM", Some(Layer::B_PASTE)),
    (PACKAGE, 0xed, "PASTEMASK_TOP", Some(Layer::F_PASTE)),
    (PACKAGE, 0xee, "DFA_BOUND_BOTTOM", None),
    (PACKAGE, 0xef, "DFA_BOUND_TOP", None),
    (PACKAGE, 0xf1, "DISPLAY_BOTTOM", None),
    (PACKAGE, 0xf2, "DISPLAY_TOP", None),
    (PACKAGE, 0xf3, "SOLDERMASK_BOTTOM", Some(Layer::B_MASK)),
    (PACKAGE, 0xf4, "SOLDERMASK_TOP", Some(Layer::F_MASK)),
    (PACKAGE, 0xf5, "BODY_CENTER", None),
    (PACKAGE, 0xf6, "SILKSCREEN_BOTTOM", Some(Layer::B_SILK)),
    (PACKAGE, 0xf7, "SILKSCREEN_TOP", Some(Layer::F_SILK)),
    (PACKAGE, 0xfa, "PLACE_BOUND_BOTTOM", Some(Layer::B_COURTYARD)),
    (PACKAGE, 0xfb, "PLACE_BOUND_TOP", Some(Layer::F_COURTYARD)),
    (PACKAGE, 0xfc, "ASSEMBLY_BOTTOM", Some(Layer::B_FAB)),
    (PACKAGE, 0xfd, "ASSEMBLY_TOP", Some(Layer::F_FAB)),
];

pub const CUTOUT: On = On { class: BOARD, sub: 0xe9 };
pub const DESIGN_OUTLINE: On = On { class: BOARD, sub: 0xea };
pub const OUTLINE: On = On { class: BOARD, sub: 0xfd };
pub const PLACE_BOUND: [On; 2] =
    [On { class: PACKAGE, sub: 0xfb }, On { class: PACKAGE, sub: 0xfa }];
pub const AUTOSILK: [On; 2] =
    [On { class: MANUFACTURING, sub: 0xf4 }, On { class: MANUFACTURING, sub: 0xf3 }];

/// Texts that tell something about a part.
pub fn is_part_text(class: u8) -> bool {
    matches!(class, VALUE | DEVICE | REFERENCE | TOLERANCE | PART_NUMBER)
}

/// Things that the program draws for itself, and that say nothing about the board.
pub fn is_noise(on: On) -> bool {
    matches!(on.class, CHECK | ANALYSIS)
        || matches!(
            (on.class, on.sub),
            (PACKAGE, 0xf8 | 0xf9) | (BOARD, 0xf7 | 0xf8) | (DRAWING_FORMAT, 0xf8)
        )
}

/// The side of the texts of a part, if they are on the silkscreen or the assembly drawing.
pub fn text_place(sub: u8) -> Option<(TextPlace, bool)> {
    Some(match sub {
        0xf8 | 0xf9 => (TextPlace::Display, sub == 0xf8),
        0xfa | 0xfb => (TextPlace::Silk, sub == 0xfa),
        0xfc | 0xfd => (TextPlace::Assembly, sub == 0xfc),
        _ => return None,
    })
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum TextPlace {
    /// Only on the screen.
    Display,
    Assembly,
    Silk,
}

#[derive(Debug, Default)]
pub struct Layers {
    /// Those with copper, from top to bottom.
    copper: Vec<LayerName>,
    map: HashMap<On, Layer>,
    users: Vec<LayerDef>,
    /// Whether the openings of vias are on the films of the solder mask, top and bottom.
    pub via_openings: [Option<bool>; 2],
    /// Whether a film has what the program made of the silkscreen, top and bottom.
    pub autosilk: [bool; 2],
}

/// What a film is for, if it is for one of our layers.
fn film_layer(all: &HashSet<On>) -> Option<Layer> {
    let has = |class, sub| all.contains(&On { class, sub });
    let copper = |on: &On| matches!(on.class, COPPER | PIN | VIA) && on.sub < 0xe0;
    let assembly = [0xfc, 0xfd].iter().any(|s| has(REFERENCE, *s) || has(PACKAGE, *s));
    let mut found = Vec::new();
    for (layer, class_one, sub_one, others) in [
        (Layer::F_MASK, PIN, 0xfd, [(PACKAGE, 0xf4), (BOARD, 0xee), (VIA, 0xfd)]),
        (Layer::B_MASK, PIN, 0xfc, [(PACKAGE, 0xf3), (BOARD, 0xed), (VIA, 0xfc)]),
        (Layer::F_PASTE, PIN, 0xfb, [(PACKAGE, 0xed), (PIN, 0xfb), (VIA, 0xfb)]),
        (Layer::B_PASTE, PIN, 0xfa, [(PACKAGE, 0xec), (PIN, 0xfa), (VIA, 0xfa)]),
    ] {
        if has(class_one, sub_one) || others.iter().any(|(c, s)| has(*c, *s)) {
            found.push(layer);
        }
    }
    let silk = [
        (Layer::F_SILK, [(PACKAGE, 0xf7), (MANUFACTURING, 0xf4), (REFERENCE, 0xfb), (BOARD, 0xf1)]),
        (Layer::B_SILK, [(PACKAGE, 0xf6), (MANUFACTURING, 0xf3), (REFERENCE, 0xfa), (BOARD, 0xf0)]),
    ];
    let with_copper = all.iter().any(copper);
    if found.is_empty() && !with_copper && !assembly {
        let has = |(_, marks): &&(Layer, [(u8, u8); 4])| marks.iter().any(|(c, s)| has(*c, *s));
        found.extend(silk.iter().filter(has).map(|s| s.0));
    }
    match found[..] {
        [one] if !with_copper => Some(one),
        _ => None,
    }
}

/// The side in a name such as `SHIELD_TOP`, and the name without it.
fn sided(name: &str) -> Option<(String, bool)> {
    const WORDS: [(&str, bool); 5] =
        [("TOP", false), ("BOTTOM", true), ("BOT", true), ("BTM", true), ("BOTT", true)];
    let upper = name.to_uppercase();
    WORDS.iter().find_map(|(word, back)| {
        let start = upper.strip_prefix(word).filter(|r| r.starts_with(['_', '-', ' ', '.']));
        let end = upper.strip_suffix(word).filter(|r| r.ends_with(['_', '-', ' ', '.']));
        Some((start.or(end)?.trim_matches(['_', '-', ' ', '.']).to_owned(), *back))
    })
}

impl Layers {
    pub fn read(file: &File, report: &mut Report) -> Layers {
        let mut used: BTreeMap<On, usize> = BTreeMap::new();
        for on in file.blocks.iter().filter_map(Block::on) {
            *used.entry(on).or_default() += 1;
        }
        let films: Vec<HashSet<On>> = films(file);
        let mut on_films: BTreeMap<On, BTreeSet<Layer>> = BTreeMap::new();
        let mut made = BTreeSet::new();
        let mut via_openings = [None; 2];
        for film in &films {
            let Some(layer) = film_layer(film) else { continue };
            made.insert(layer);
            film.iter().for_each(|on| _ = on_films.entry(*on).or_default().insert(layer));
            let side = [Layer::F_MASK, Layer::B_MASK].iter().position(|m| *m == layer);
            if let Some(i) = side {
                let has = film.contains(&On { class: VIA, sub: [0xfd, 0xfc][i] });
                via_openings[i] = Some(via_openings[i].unwrap_or(false) || has);
            }
        }
        let autosilk = AUTOSILK
            .map(|on| on_films.get(&on).is_some_and(|l| l.len() == 1) && used.contains_key(&on));
        let mut l = Layers {
            copper: file.layer_names(COPPER).to_vec(),
            via_openings,
            autosilk,
            ..Layers::default()
        };
        // Newer files have a shape for the outline and still the old one, whose lines are often
        // left over.
        let old_outline = used.contains_key(&DESIGN_OUTLINE);
        let mut open: BTreeMap<String, (usize, Vec<On>)> = BTreeMap::new();
        let mut unused = BTreeSet::new();
        for (on, count) in &used {
            if matches!(on.class, COPPER..=COPPER | PACKAGE_KEEPIN | PACKAGE_KEEPOUT)
                || (ROUTE_KEEPIN..=ROUTE_KEEPOUT).contains(&on.class)
                || matches!(on.class, PIN | VIA | VIA_KEEPOUT | ANTI_COPPER | BOUNDARY | REGION)
                || is_noise(*on)
            {
                continue;
            }
            let fixed = FIXED.iter().find(|f| (f.0, f.1) == (on.class, on.sub));
            let usual = match text_place(on.sub).filter(|_| is_part_text(on.class)) {
                Some((place, back)) => usual_text(*on, place, back),
                None => fixed.and_then(|f| f.3),
            };
            let outer = |l: &Layer| !matches!(*l, Layer::EDGE);
            let films = on_films.get(on).filter(|_| on.class != DRAWING_FORMAT);
            let on_film = films.filter(|l| l.len() == 1).and_then(|l| l.first()).copied();
            let is_made = |l: &Layer| {
                let auto = match *l {
                    Layer::F_SILK => autosilk[0],
                    Layer::B_SILK => autosilk[1],
                    _ => false,
                };
                !made.contains(l) || auto
            };
            let layer = match usual {
                Some(Layer::EDGE) if *on == OUTLINE && old_outline => None,
                Some(Layer::EDGE) => Some(Layer::EDGE),
                _ if on_film.is_some() => on_film.filter(outer),
                Some(l) if is_made(&l) => Some(l),
                Some(l) => {
                    unused.insert(l.name());
                    is_part_text(on.class).then(|| fab(l.name().starts_with("B.")))
                }
                None => None,
            };
            if let Some(layer) = layer {
                l.map.insert(*on, layer);
                continue;
            }
            let name = l.name(file, *on, fixed.map(|f| f.2));
            let entry = open.entry(name).or_default();
            entry.0 += count;
            entry.1.push(*on);
        }
        for name in unused {
            let text = "Drawings that none of the films for manufacturing has are on layers of their own, or on the fabrication layer";
            report.item(Level::Info, text, name);
        }
        l.add_users(open, report);
        l
    }

    fn name(&self, file: &File, on: On, fixed: Option<&str>) -> String {
        let own = file.layer_names(on.class).get(usize::from(on.sub)).map(|l| l.name.trim());
        let name = own.filter(|n| !n.is_empty()).or(fixed);
        name.map_or_else(|| format!("CLASS_{:X}_{:X}", on.class, on.sub), str::to_owned)
    }

    /// Gives layers for users to all other names, those with two sides next to each other.
    fn add_users(&mut self, open: BTreeMap<String, (usize, Vec<On>)>, report: &mut Report) {
        const MOST: usize = 45;
        struct Own {
            /// For both sides, if it has some.
            names: Vec<String>,
            count: usize,
            on: Vec<(On, usize)>,
        }
        let mut all: Vec<Own> = Vec::new();
        let mut pairs: BTreeMap<String, usize> = BTreeMap::new();
        for (name, (count, on)) in open {
            let Some((rest, back)) = sided(&name).filter(|s| !s.0.is_empty()) else {
                all.push(Own {
                    names: vec![name],
                    count,
                    on: on.into_iter().map(|o| (o, 0)).collect(),
                });
                continue;
            };
            let at = *pairs.entry(rest.clone()).or_insert_with(|| {
                let names = ["TOP", "BOTTOM"].map(|s| format!("{rest}_{s}")).into();
                all.push(Own { names, count: 0, on: Vec::new() });
                all.len() - 1
            });
            all[at].names[usize::from(back)] = name;
            all[at].count += count;
            all[at].on.extend(on.into_iter().map(|o| (o, usize::from(back))));
        }
        // The least used ones share a layer if there are too many.
        let total = |all: &[Own]| all.iter().map(|o| o.names.len()).sum::<usize>();
        let mut rest = Vec::new();
        if total(&all) > MOST {
            all.sort_by_key(|o| std::cmp::Reverse(o.count));
            while total(&all) + 1 > MOST {
                rest.extend(all.pop());
            }
        }
        let mut free = (1..=MOST).filter_map(|i| Layer::from_name(&format!("User.{i}")));
        for own in all {
            let kinds = match own.names.len() {
                1 => vec![LayerKind::User],
                _ => vec![LayerKind::Front, LayerKind::Back],
            };
            let layers: Vec<Layer> = own.names.iter().filter_map(|_| free.next()).collect();
            for ((layer, name), kind) in layers.iter().zip(own.names).zip(kinds) {
                self.users.push(LayerDef { layer: *layer, name: Some(name), kind });
            }
            self.map.extend(own.on.into_iter().map(|(on, side)| (on, layers[side])));
        }
        if let Some(layer) = free.next().filter(|_| !rest.is_empty()) {
            let name = Some("Other drawings".to_owned());
            self.users.push(LayerDef { layer, name, kind: LayerKind::User });
            for own in rest {
                for name in &own.names {
                    let text =
                        "KiCad has 45 layers for other drawings, so the least used ones share one";
                    report.item(Level::Changed, text, name.as_str());
                }
                self.map.extend(own.on.into_iter().map(|(on, _)| (on, layer)));
            }
        }
    }

    pub fn copper_count(&self) -> usize {
        self.copper.len().max(2).next_multiple_of(2)
    }

    /// The layer with some copper, counted from the top.
    pub fn copper(&self, at: usize) -> Option<Layer> {
        match at {
            0 => Some(Layer::F_CU),
            _ if at + 1 == self.copper.len() => Some(Layer::B_CU),
            _ if at < self.copper.len() => Layer::inner(at as u32),
            _ => None,
        }
    }

    pub fn copper_len(&self) -> usize {
        self.copper.len()
    }

    /// Whether what is drawn there shows where no copper is.
    pub fn is_plane(&self, at: usize) -> bool {
        self.copper.get(at).is_some_and(|l| l.flags & 0x100 != 0)
    }

    /// Whether pads of pins and of vias have no copper on inner layers where nothing connects
    /// to them.
    pub fn leaves_out_pads(&self) -> [bool; 2] {
        let inner = self.copper.get(1..self.copper.len().max(2) - 1).unwrap_or_default();
        [0x200, 0x400].map(|bit| !inner.is_empty() && inner.iter().all(|l| l.flags & bit != 0))
    }

    pub fn copper_layers(&self) -> Vec<Layer> {
        let inner = (1..self.copper_count() as u32 - 1).filter_map(Layer::inner);
        [Layer::F_CU].into_iter().chain(inner).chain([Layer::B_CU]).collect()
    }

    /// The copper layers of a subclass of a keepout.
    pub fn copper_of(&self, sub: u8) -> LayerSet {
        match sub {
            0xfb => LayerSet::of(&[Layer::B_CU]),
            0xfc => LayerSet::of(&[Layer::F_CU]),
            0xfa => self.copper_layers()[1..self.copper_count() - 1].iter().copied().collect(),
            0xe0.. => self.copper_layers().into_iter().collect(),
            n => self.copper(n.into()).into_iter().collect(),
        }
    }

    /// Our layer for drawings.
    pub fn get(&self, on: On) -> Option<Layer> {
        self.map.get(&on).copied()
    }

    /// Whether something was given a layer of its own because nothing makes it.
    pub fn defs(&self, report: &mut Report) -> Vec<LayerDef> {
        let mut all: Vec<LayerDef> = Vec::new();
        for layer in self.copper_layers() {
            let at = (0..self.copper.len()).find(|i| self.copper(*i) == Some(layer));
            if at.is_none() {
                let text = "KiCad needs an even number of copper layers, so an empty one was added";
                report.item(Level::Changed, text, layer.name());
            }
            let name = at.map(|i| self.copper[i].name.trim().to_owned());
            let name = name.filter(|n| !n.is_empty() && n != "TOP" && n != "BOTTOM");
            if at.is_some_and(|i| self.copper[i].flags & 0x600 != 0)
                && self.leaves_out_pads() == [false; 2]
            {
                let text = "Pads without a connection had no copper on this layer. KiCad does this on all inner layers or on none, so they have it now";
                report.item(Level::Changed, text, layer.name());
            }
            let plane = at.is_some_and(|i| self.is_plane(i));
            let kind = if plane { LayerKind::Power } else { LayerKind::Signal };
            all.push(LayerDef { layer, name, kind });
        }
        all.extend(self.users.iter().cloned());
        all
    }
}

fn fab(back: bool) -> Layer {
    if back { Layer::B_FAB } else { Layer::F_FAB }
}

/// Texts that tell the value or the kind of a part are only made if a film has them.
fn usual_text(on: On, place: TextPlace, back: bool) -> Option<Layer> {
    Some(match place {
        TextPlace::Silk if on.class == REFERENCE => {
            if back {
                Layer::B_SILK
            } else {
                Layer::F_SILK
            }
        }
        _ => fab(back),
    })
}

fn films(file: &File) -> Vec<HashSet<On>> {
    let films = file.chain(file.head.films);
    films
        .filter_map(|(key, b)| match b {
            Block::Film(f) => Some((key, f.layers)),
            _ => None,
        })
        .map(|(key, first)| match file.get(first) {
            Some(Block::FilmLayers(first)) => (key, *first),
            _ => (key, first),
        })
        .map(|(key, first)| {
            let all = file.from(first, key);
            all.filter_map(|(_, b)| match b {
                Block::FilmLayer(on, _) => Some(*on),
                _ => None,
            })
            .collect()
        })
        .collect()
}
