//! What rules need to know about a board, worked out once.

use crate::local::{Facts, Locals};
use crate::netclass::NetClass;
use crate::settings::{Settings, net_chains};
use crate::value::LayerNames;
use ecad_board::{Board, Footprint, LayerSet, NetId};
use ecad_sexpr::NodeId;
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Debug)]
pub(crate) struct Known {
    /// KiCad makes one up if the file has none.
    pub board_id: String,
    pub nets: Nets,
    pub locals: Locals,
    pub layer_names: LayerNames,
    /// The layers that the board uses.
    pub layers: LayerSet,
    /// Component classes by footprint, in order. Footprints without one are not here.
    pub classes: HashMap<NodeId, Vec<String>>,
}

impl Known {
    pub fn new(board: &Board, settings: &Settings) -> Known {
        let locals = Locals::read(board);
        let mut classes = HashMap::new();
        for f in &board.footprints {
            let mut own = locals.footprint(f).map(|l| l.classes.clone()).unwrap_or_default();
            own.sort();
            own.dedup();
            if !own.is_empty() {
                classes.insert(f.node, own);
            }
        }
        let id = Facts::of(board, board.doc.root()).id();
        Known {
            board_id: id.map_or_else(|| "board".to_owned(), Cow::into_owned),
            nets: Nets::new(board, settings),
            locals,
            layer_names: LayerNames::new(board),
            layers: board.layers.iter().map(|l| l.layer).collect(),
            classes,
        }
    }

    pub fn classes_of(&self, f: &Footprint) -> &[String] {
        self.classes.get(&f.node).map_or(&[], Vec::as_slice)
    }
}

/// The name of a net that is half of a differential pair, taken apart.
#[derive(Debug)]
pub(crate) struct PairName {
    pub base: String,
    pub other_net: Option<NetId>,
    pub is_positive: bool,
}

#[derive(Debug, Default)]
struct Net {
    pair: Option<PairName>,
    /// The net chain it is in, and what kind of chain that is.
    chain: Option<(String, Option<String>)>,
}

#[derive(Debug)]
pub(crate) struct Nets {
    all: Vec<Net>,
    classes: Vec<Arc<NetClass>>,
    default: Arc<NetClass>,
    /// The number of each net's class.
    numbers: Vec<u32>,
    number_of_name: HashMap<String, u32>,
}

impl Nets {
    fn new(board: &Board, settings: &Settings) -> Nets {
        let chains = net_chains(board);
        let ids: HashMap<&str, usize> = board.nets.iter().enumerate().map(|(i, n)| (n.as_str(), i)).collect();
        let net = |name: &String| Net {
            pair: pair_name(name).map(|(base, other, is_positive)| {
                let other_net = ids.get(other.as_str()).map(|&i| NetId(i as u32));
                PairName { base, other_net, is_positive }
            }),
            chain: chains.get(name).filter(|c| !c.is_empty()).map(|c| {
                (c.clone(), settings.net_classes.chain_classes.get(c).cloned())
            }),
        };
        let names = board.nets.iter().map(String::as_str);
        let classes = settings.net_classes.resolve(names, |n| chains.get(n).map(String::as_str));
        let default = settings.net_classes.default.clone();
        let mut number_of_name = HashMap::from([(default.name.clone(), 0)]);
        let mut number = |c: &Arc<NetClass>| {
            let next = number_of_name.len() as u32;
            *number_of_name.entry(c.name.clone()).or_insert(next)
        };
        let numbers = classes.iter().map(&mut number).collect();
        settings.net_classes.classes.values().for_each(|c| {
            number(c);
        });
        Nets { all: board.nets.iter().map(net).collect(), classes, default, numbers, number_of_name }
    }

    pub fn class(&self, net: NetId) -> &NetClass {
        self.classes.get(net.0 as usize).unwrap_or(&self.default)
    }

    /// Classes with the same name have the same number.
    pub fn class_number_of(&self, net: NetId) -> u32 {
        self.numbers.get(net.0 as usize).copied().unwrap_or(0)
    }

    pub fn class_number(&self, name: &str) -> Option<u32> {
        self.number_of_name.get(name).copied()
    }

    pub fn class_count(&self) -> usize {
        self.number_of_name.len()
    }

    pub fn classes(&self) -> &[Arc<NetClass>] {
        &self.classes
    }

    pub fn pair(&self, net: NetId) -> Option<&PairName> {
        self.all.get(net.0 as usize)?.pair.as_ref()
    }

    pub fn chain(&self, net: NetId) -> Option<(&str, Option<&str>)> {
        let (name, class) = self.all.get(net.0 as usize)?.chain.as_ref()?;
        Some((name, class.as_deref()))
    }
}

/// Splits `USB_D+` or `CLK_P2` into the part both nets share and the other net's name. The last
/// part tells whether this is the positive one.
pub fn pair_name(net: &str) -> Option<(String, String, bool)> {
    let sign = net.trim_end_matches(|c: char| c.is_ascii_digit() || c == '_').chars().next_back()?;
    let (other, positive) = match sign {
        '+' => ('-', true),
        '-' => ('+', false),
        'P' => ('N', true),
        'N' => ('P', false),
        _ => return None,
    };
    let at = net.rfind(sign).expect("just found");
    let base = net[..at].to_owned();
    let rest = &net[at + 1..];
    let other = format!("{base}{other}{rest}");
    Some((base, other, positive))
}

#[cfg(test)]
mod tests {
    use super::pair_name;

    #[test]
    fn pairs() {
        let split = |n: &str| pair_name(n).map(|(base, other, _)| (base, other));
        let some = |b: &str, o: &str| Some((b.to_owned(), o.to_owned()));
        assert_eq!(split("USB_D+"), some("USB_D", "USB_D-"));
        assert_eq!(split("CLK_N_2"), some("CLK_", "CLK_P_2"));
        assert_eq!(split("GND"), None);
        assert_eq!(split("12"), None);
        assert_eq!(split(""), None);
    }
}
