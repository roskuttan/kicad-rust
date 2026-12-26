use ecad_sexpr::{Changes, Doc, NodeId};
use std::collections::HashSet;

/// The changes made to a file, so that they can be taken back exactly.
#[derive(Clone, Debug, Default)]
pub struct History {
    undo: Vec<Change>,
    redo: Vec<Change>,
}

/// The name of a change and the items it touched.
pub type Step<'a> = (String, &'a HashSet<NodeId>);

#[derive(Clone, Debug)]
struct Change {
    label: String,
    nodes: Changes,
    items: HashSet<NodeId>,
}

impl History {
    /// Adds a change that was just made. `items` are the items it touched.
    pub fn push(&mut self, label: String, nodes: Changes, items: HashSet<NodeId>) {
        self.undo.push(Change { label, nodes, items });
        self.redo.clear();
    }

    /// Makes a change that was just made a part of the one before it, so that both are taken back
    /// together. If there is none, or if something was undone since, it stands for itself.
    pub fn extend(&mut self, label: String, nodes: Changes, items: HashSet<NodeId>) {
        match self.undo.last_mut().filter(|_| self.redo.is_empty()) {
            Some(last) => {
                last.nodes.then(nodes);
                last.items.extend(items);
            }
            None => self.push(label, nodes, items),
        }
    }

    /// Takes the last change back. Gives its name and the items it touched.
    pub fn undo(&mut self, doc: &mut Doc) -> Option<Step<'_>> {
        step(&mut self.undo, &mut self.redo, doc)
    }

    /// Makes the last undone change again. Gives its name and the items it touched.
    pub fn redo(&mut self, doc: &mut Doc) -> Option<Step<'_>> {
        step(&mut self.redo, &mut self.undo, doc)
    }

    /// How many changes can be taken back.
    pub fn len(&self) -> usize {
        self.undo.len()
    }

    pub fn is_empty(&self) -> bool {
        self.undo.is_empty()
    }

    /// Nothing that was undone can be made again.
    pub fn forget_undone(&mut self) {
        self.redo.clear();
    }

    pub fn next_undo(&self) -> Option<&str> {
        self.undo.last().map(|c| c.label.as_str())
    }

    pub fn next_redo(&self) -> Option<&str> {
        self.redo.last().map(|c| c.label.as_str())
    }
}

fn step<'a>(from: &mut Vec<Change>, to: &'a mut Vec<Change>, doc: &mut Doc) -> Option<Step<'a>> {
    let mut change = from.pop()?;
    doc.exchange(&mut change.nodes);
    to.push(change);
    let change = to.last()?;
    Some((change.label.clone(), &change.items))
}
