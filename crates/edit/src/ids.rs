use ecad_sexpr::{Doc, Kind, NodeId};
use std::collections::{HashMap, HashSet};

pub fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

pub fn id(doc: &Doc, n: NodeId) -> Option<String> {
    let id = ["uuid", "tstamp", "id"].into_iter().find_map(|name| doc.find(n, name))?;
    Some(doc.text(doc.arg(id, 0)?).into_owned())
}

/// Gives new ids to `node` and everything in it, and notes them in `new_ids` under the old ones.
pub fn renew_ids(doc: &mut Doc, node: NodeId, new_ids: &mut HashMap<String, String>) {
    let mut stack = vec![node];
    while let Some(n) = stack.pop() {
        if matches!(doc.head(n), Some("uuid" | "tstamp" | "id"))
            && let Some(a) = doc.arg(n, 0)
        {
            let old = doc.text(a).into_owned();
            let new = new_ids.entry(old).or_insert_with(new_id).clone();
            match doc.kind(a) {
                Kind::Str => doc.set_str(a, &new),
                _ => doc.set_atom(a, &new),
            }
            continue;
        }
        stack.extend(doc.args(n).filter(|&c| doc.kind(c) == Kind::List));
    }
}

pub fn is_group(doc: &Doc, n: NodeId) -> bool {
    matches!(doc.head(n), Some("group" | "generated"))
}

/// The nodes together with everything in the groups among them.
pub fn with_members(doc: &Doc, nodes: &[NodeId]) -> HashSet<NodeId> {
    let mut all: HashSet<NodeId> = nodes.iter().copied().collect();
    let mut groups: Vec<NodeId> = nodes.iter().copied().filter(|&n| is_group(doc, n)).collect();
    if groups.is_empty() {
        return all;
    }
    let by_id: HashMap<String, NodeId> =
        doc.args(doc.root()).filter_map(|n| Some((id(doc, n)?, n))).collect();
    while let Some(g) = groups.pop() {
        for m in doc.find(g, "members").into_iter().flat_map(|m| doc.args(m)) {
            if let Some(&n) = by_id.get(&*doc.text(m))
                && all.insert(n)
                && is_group(doc, n)
            {
                groups.push(n);
            }
        }
    }
    all
}
