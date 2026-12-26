use std::fmt;

/// A board layer. The numbers are KiCad's own: even for copper, odd for everything else.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Layer(u8);

macro_rules! layers {
    ($($konst:ident = $id:literal $name:literal,)*) => {
        impl Layer {
            $(pub const $konst: Layer = Layer($id);)*
        }
        const TECHNICAL: &[(u8, &str)] = &[$(($id, $name),)*];
    };
}

layers! {
    F_CU = 0 "F.Cu",
    B_CU = 2 "B.Cu",
    F_MASK = 1 "F.Mask",
    B_MASK = 3 "B.Mask",
    F_SILK = 5 "F.SilkS",
    B_SILK = 7 "B.SilkS",
    F_ADHES = 9 "F.Adhes",
    B_ADHES = 11 "B.Adhes",
    F_PASTE = 13 "F.Paste",
    B_PASTE = 15 "B.Paste",
    DWGS = 17 "Dwgs.User",
    CMTS = 19 "Cmts.User",
    ECO1 = 21 "Eco1.User",
    ECO2 = 23 "Eco2.User",
    EDGE = 25 "Edge.Cuts",
    MARGIN = 27 "Margin",
    B_COURTYARD = 29 "B.CrtYd",
    F_COURTYARD = 31 "F.CrtYd",
    B_FAB = 33 "B.Fab",
    F_FAB = 35 "F.Fab",
    RESCUE = 37 "Rescue",
}

impl Layer {
    pub const COUNT: usize = 128;

    pub fn from_index(i: usize) -> Option<Layer> {
        (i < Layer::COUNT).then_some(Layer(i as u8))
    }

    pub fn index(self) -> usize {
        self.0 as usize
    }

    /// Inner copper layer `n`, counted from 1 below the front.
    pub fn inner(n: u32) -> Option<Layer> {
        (1..=30).contains(&n).then(|| Layer(2 + 2 * n as u8))
    }

    /// The board house's name for the layer, such as `In3.Cu`. User names are in [`crate::LayerDef`].
    pub fn from_name(name: &str) -> Option<Layer> {
        if let Some(n) = name.strip_prefix("In").and_then(|n| n.strip_suffix(".Cu")) {
            return Layer::inner(n.parse().ok()?);
        }
        if let Some(n) = name.strip_prefix("User.") {
            let n: u8 = n.parse().ok()?;
            return (1..=45).contains(&n).then(|| Layer(37 + 2 * n));
        }
        TECHNICAL.iter().find(|(_, n)| *n == name).map(|(id, _)| Layer(*id))
    }

    pub fn name(self) -> String {
        match TECHNICAL.iter().find(|(id, _)| *id == self.0) {
            Some((_, name)) => (*name).to_owned(),
            None if self.is_copper() => format!("In{}.Cu", (self.0 - 2) / 2),
            None => format!("User.{}", (self.0 - 37) / 2),
        }
    }

    pub fn is_copper(self) -> bool {
        self.0.is_multiple_of(2) && self.0 <= 62
    }

    /// Whether it is seen from the back of the board.
    pub fn is_back(self) -> bool {
        TECHNICAL.iter().any(|(id, name)| *id == self.0 && name.starts_with("B."))
    }

    /// One of the layers without a fixed use, `User.1` and on.
    pub fn is_user(self) -> bool {
        self.0 > Layer::RESCUE.0 && !self.is_copper()
    }

    pub(crate) fn next_user(self) -> Option<Layer> {
        self.0
            .checked_add(2)
            .filter(|&n| n < 128 && self.is_user())
            .map(Layer)
    }

    /// The layer in the same place on the other side, if its name alone tells which that is.
    pub(crate) fn opposite(self, copper_layers: u32) -> Option<Layer> {
        let name = self.name();
        if let Some(name) = name.strip_prefix("F.") {
            return Layer::from_name(&format!("B.{name}"));
        }
        if let Some(name) = name.strip_prefix("B.") {
            return Layer::from_name(&format!("F.{name}"));
        }
        let depth = self.copper_depth()?;
        Layer::inner((copper_layers.checked_sub(1)?).checked_sub(depth)?)
    }

    pub fn is_outer_copper(self) -> bool {
        self == Layer::F_CU || self == Layer::B_CU
    }

    /// Position in the stack from the front, for copper layers: 0 is the front, 31 the back.
    pub fn copper_depth(self) -> Option<u32> {
        match self {
            Layer::F_CU => Some(0),
            Layer::B_CU => Some(31),
            l if l.is_copper() => Some((l.0 as u32 - 2) / 2),
            _ => None,
        }
    }
}

impl fmt::Debug for Layer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.name())
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct LayerSet(u128);

impl LayerSet {
    pub const EMPTY: LayerSet = LayerSet(0);
    pub const ALL_COPPER: LayerSet = {
        let mut bits = 0;
        let mut i = 0;
        while i <= 62 {
            bits |= 1 << i;
            i += 2;
        }
        LayerSet(bits)
    };
    pub const INNER_COPPER: LayerSet = LayerSet(Self::ALL_COPPER.0 & !0b101);

    pub const fn of(layers: &[Layer]) -> LayerSet {
        let mut bits = 0;
        let mut i = 0;
        while i < layers.len() {
            bits |= 1 << layers[i].0;
            i += 1;
        }
        LayerSet(bits)
    }

    pub fn contains(self, l: Layer) -> bool {
        self.0 >> l.0 & 1 == 1
    }

    pub fn insert(&mut self, l: Layer) {
        self.0 |= 1 << l.0;
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub fn len(self) -> usize {
        self.0.count_ones() as usize
    }

    pub fn iter(self) -> impl Iterator<Item = Layer> {
        let mut bits = self.0;
        std::iter::from_fn(move || {
            (bits != 0).then(|| {
                let l = Layer(bits.trailing_zeros() as u8);
                bits &= bits - 1;
                l
            })
        })
    }

    /// Every copper layer from `a` to `b`, both included.
    pub fn copper_span(a: Layer, b: Layer) -> LayerSet {
        let (Some(a), Some(b)) = (a.copper_depth(), b.copper_depth()) else {
            return LayerSet::EMPTY;
        };
        // Rules ask for this all the time. Inner layers are 4, 6 and so on, the back is 2.
        let (top, bottom) = (a.min(b), a.max(b));
        let mut span = LayerSet((1 << (2 * bottom + 3)) - (1 << (2 * top + 2))) & Self::INNER_COPPER;
        if top == 0 {
            span.insert(Layer::F_CU);
        }
        if bottom == 31 {
            span.insert(Layer::B_CU);
        }
        span
    }

    /// A name from a `(layers ...)` list, which may stand for several layers.
    pub fn from_mask(name: &str) -> Option<LayerSet> {
        if let Some(n) = name.strip_prefix("Inner").and_then(|n| n.strip_suffix(".Cu")) {
            // The first s-expression boards counted inner layers from the back.
            let n: u32 = n.parse().ok()?;
            return Layer::inner(15u32.checked_sub(n)?).map(|l| LayerSet::of(&[l]));
        }
        Some(match name {
            "*.Cu" => LayerSet::ALL_COPPER,
            "*In.Cu" => LayerSet::INNER_COPPER,
            "F&B.Cu" => LayerSet::of(&[Layer::F_CU, Layer::B_CU]),
            "*.Adhes" => LayerSet::of(&[Layer::F_ADHES, Layer::B_ADHES]),
            "*.Paste" => LayerSet::of(&[Layer::F_PASTE, Layer::B_PASTE]),
            "*.Mask" => LayerSet::of(&[Layer::F_MASK, Layer::B_MASK]),
            "*.SilkS" => LayerSet::of(&[Layer::F_SILK, Layer::B_SILK]),
            "*.Fab" => LayerSet::of(&[Layer::F_FAB, Layer::B_FAB]),
            "*.CrtYd" => LayerSet::of(&[Layer::F_COURTYARD, Layer::B_COURTYARD]),
            _ => LayerSet::of(&[Layer::from_name(name)?]),
        })
    }
}

impl FromIterator<Layer> for LayerSet {
    fn from_iter<T: IntoIterator<Item = Layer>>(iter: T) -> Self {
        let mut s = LayerSet::EMPTY;
        iter.into_iter().for_each(|l| s.insert(l));
        s
    }
}

impl std::ops::BitOr for LayerSet {
    type Output = LayerSet;
    fn bitor(self, o: LayerSet) -> LayerSet {
        LayerSet(self.0 | o.0)
    }
}

impl std::ops::BitAnd for LayerSet {
    type Output = LayerSet;
    fn bitand(self, o: LayerSet) -> LayerSet {
        LayerSet(self.0 & o.0)
    }
}

impl fmt::Debug for LayerSet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_set().entries(self.iter()).finish()
    }
}

/// KiCad 4 wrote layer names in the user's language for a while.
pub(crate) fn untranslate(name: &str) -> Option<Layer> {
    Some(match name {
        "Adesivo.Retro" | "Kleju_Dolna" | "Dessous.Adhes" => Layer::B_ADHES,
        "Adesivo.Fronte" | "Kleju_Gorna" | "Dessus.Adhes" => Layer::F_ADHES,
        "Pasta.Retro" | "Pasty_Dolna" | "Dessous.Pate" => Layer::B_PASTE,
        "Pasta.Fronte" | "Pasty_Gorna" | "Dessus.Pate" => Layer::F_PASTE,
        "Serigrafia.Retro" | "Opisowa_Dolna" | "Dessous.SilkS" => Layer::B_SILK,
        "Serigrafia.Fronte" | "Opisowa_Gorna" | "Dessus.SilkS" => Layer::F_SILK,
        "Maschera.Retro" | "Maski_Dolna" | "Dessous.Masque" => Layer::B_MASK,
        "Maschera.Fronte" | "Maski_Gorna" | "Dessus.Masque" => Layer::F_MASK,
        "Grafica" | "Rysunkowa" | "Dessin.User" => Layer::DWGS,
        "Commenti" | "Komentarzy" => Layer::CMTS,
        "Eco1" | "ECO1" => Layer::ECO1,
        "Eco2" | "ECO2" => Layer::ECO2,
        "Contorno.scheda" | "Krawedziowa" | "Contours.Ci" => Layer::EDGE,
        _ => return None,
    })
}
