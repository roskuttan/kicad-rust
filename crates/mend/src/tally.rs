//! What is wrong with a board, counted so that two states of it can be compared.

use ecad_drc::{Finding, Kind, Severity};
use ecad_sexpr::NodeId;
use std::collections::BTreeMap;

/// The kind and the things that it is about, whatever their order.
type Key = (Kind, Vec<NodeId>);

#[derive(Clone, Default)]
pub(crate) struct Tally(BTreeMap<Key, usize>);

/// Whether a finding is still to be settled.
pub(crate) fn matters(f: &Finding<Kind>) -> bool {
    f.excluded.is_none() && f.severity != Severity::Ignore
}

pub(crate) fn key(f: &Finding<Kind>) -> Key {
    // Which two places of a net are the nearest may change with every track, so these only count.
    if f.kind == Kind::UnconnectedItems {
        return (f.kind, Vec::new());
    }
    let mut nodes: Vec<NodeId> = f.items.iter().map(|i| i.node).collect();
    nodes.sort_unstable();
    nodes.dedup();
    (f.kind, nodes)
}

impl Tally {
    pub fn of(findings: &[Finding<Kind>]) -> Tally {
        let mut all = BTreeMap::new();
        findings.iter().filter(|f| matters(f)).for_each(|f| *all.entry(key(f)).or_default() += 1);
        Tally(all)
    }

    pub fn count(&self, key: &Key) -> usize {
        self.0.get(key).copied().unwrap_or_default()
    }

    pub fn sum(&self) -> usize {
        self.0.values().sum()
    }

    /// Whether everything that is wrong here was already wrong there.
    pub fn is_within(&self, old: &Tally) -> bool {
        self.0.iter().all(|(key, n)| *n <= old.count(key))
    }
}
