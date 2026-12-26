//! Boards from other programs can come with a thousand rules and more, and every two items that are
//! near each other ask for theirs. Most rules can't hold for two items of some sort, wherever they
//! are: they are about other net classes, or about vias. This remembers which ones are left.

use crate::item::Item;
use crate::kind::Kind;
use crate::known::Known;
use crate::shapes::Part;
use ecad_board::{Board, Layer, LayerSet, PadKind, ViaKind};
use std::collections::HashMap;
use std::sync::{Arc, PoisonError, RwLock};

/// With fewer rules than this it is not worth it.
pub(crate) const MANY: usize = 24;
/// More sorts than any real board has. Rules are looked at one by one then.
const MOST_SORTS: usize = 200_000;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum What {
    Pad(PadKind),
    Track,
    /// With the number of its ends on an outer layer.
    Via(ViaKind, u8),
    Zone { is_teardrop: bool },
    Shape,
    Text,
}

/// All that rules can know about an item without a close look.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) struct Sort {
    what: What,
    /// The number of its net's class. Drawings and rule areas have a net that does not conduct.
    class: Option<u32>,
    conducts: bool,
    /// Only for questions where they matter.
    layers: LayerSet,
}

impl Sort {
    pub fn layers(self) -> LayerSet {
        self.layers
    }

    /// `None` for rare items.
    pub fn of(item: Item<'_>, kind: Kind, known: &Known, board: &Board) -> Option<Sort> {
        let what = match item {
            Item::Pad(_, p) => What::Pad(p.kind),
            Item::Track(_) => What::Track,
            Item::Via(v) => {
                What::Via(v.kind, u8::from(v.top.is_outer_copper()) + u8::from(v.bottom.is_outer_copper()))
            }
            Item::Zone(_, z) => What::Zone { is_teardrop: z.teardrop.is_some() },
            Item::Shape(..) => What::Shape,
            Item::Text(..) => What::Text,
            _ => return None,
        };
        let class = item.net_field().map(|n| known.nets.class_number_of(n.unwrap_or_default()));
        let layers = if kind == Kind::Disallow { item.layers(board) } else { LayerSet::EMPTY };
        Some(Sort { what, class, conducts: item.net().is_some(), layers })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) struct Sorts {
    pub kind: Kind,
    pub part: Part,
    pub a: Sort,
    pub b: Option<Sort>,
    pub layer: Option<Layer>,
}

/// What is left of a list of rules, by the sorts of the items.
#[derive(Debug)]
pub(crate) struct Sieve<T>(RwLock<HashMap<Sorts, Arc<[T]>>>);

impl<T> Default for Sieve<T> {
    fn default() -> Sieve<T> {
        Sieve(RwLock::default())
    }
}

impl<T> Sieve<T> {
    /// `None` if there are too many sorts already.
    pub fn get(&self, sorts: Sorts, work: impl FnOnce() -> Vec<T>) -> Option<Arc<[T]>> {
        let known = self.0.read().unwrap_or_else(PoisonError::into_inner);
        if let Some(left) = known.get(&sorts) {
            return Some(left.clone());
        }
        if known.len() >= MOST_SORTS {
            return None;
        }
        drop(known);
        let left: Arc<[T]> = work().into();
        self.0.write().unwrap_or_else(PoisonError::into_inner).insert(sorts, left.clone());
        Some(left)
    }
}
