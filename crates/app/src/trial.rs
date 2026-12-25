//! Shows what a change on a schematic would lead to, by making it on a copy.

use crate::document::only;
use crate::joins::{Joints, Rewired};
use crate::pages::{Pages, What};
use ecad_scene::{Scene, Source};
use ecad_schematic::{Edit, EditAll, EditError, Nets};
use ecad_sexpr::NodeId;
use std::collections::HashSet;

/// Names the change on the copy, to know it from those that were there before.
const NAME: &str = "\u{0}trial";

/// A change that can be tried out.
pub(crate) trait Attempt {
    /// Makes it, and gives what is new or has moved.
    fn apply(&self, e: &mut Edit) -> Result<Vec<NodeId>, EditError>;

    /// Puts right what depends on the page as it is afterwards.
    fn settle(&self, _: &mut EditAll, _page: usize, _new: &[NodeId]) -> Result<(), EditError> {
        Ok(())
    }

    /// All of it, on one page.
    fn make(&self, all: &mut EditAll, page: usize) -> Result<Vec<NodeId>, EditError> {
        let new = self.apply(&mut all.page(page))?;
        self.settle(all, page, &new)?;
        Ok(new)
    }

    /// If it changes nothing yet, what it is about.
    fn idle(&self) -> Option<Vec<NodeId>> {
        None
    }

    /// Whether it can do something to the nets.
    fn is_wired(&self) -> bool;

    /// Leaves out what was meant to happen to the nets.
    fn judge(&self, r: Rewired) -> Rewired;
}

pub(crate) struct Trial {
    pages: Pages,
    pub scene: Scene,
    /// Only what is new or moves.
    pub lit: Scene,
    before: Joints,
    /// What it does to the nets, as last looked at.
    pub rewired: Rewired,
    /// Has not been looked at since the last try.
    pub stale: bool,
}

impl Trial {
    pub fn new(pages: &Pages, what: &dyn Attempt) -> Result<Trial, EditError> {
        let mut pages = pages.clone();
        let scene = pages.draw();
        let lit = only(&scene, &[]);
        let before = Joints::of(&pages);
        let rewired = Rewired::default();
        let mut trial = Trial { pages, scene, lit, before, rewired, stale: false };
        trial.show(what)?;
        Ok(trial)
    }

    /// Takes the last try back and makes another.
    pub fn show(&mut self, what: &dyn Attempt) -> Result<(), EditError> {
        let p = &mut self.pages;
        let path = p.path().to_owned();
        let page = p.design.sheets[p.sheet].page;
        if p.page().next_undo() == Some(NAME) {
            p.design.undo();
        }
        let idle = what.idle();
        self.stale = idle.is_none() && what.is_wired();
        let nodes = match idle {
            Some(nodes) => nodes,
            None => p.design.edit_all(NAME, |all| what.make(all, page))?,
        };
        p.show_again(&path);
        if !self.stale {
            self.rewired = Rewired::default();
        }
        self.scene = p.draw();
        let nodes: HashSet<_> = nodes.into_iter().collect();
        let moves = |s: Source| match s {
            Source::Node(n) if nodes.contains(&n) => true,
            Source::Node(n) => match p.what(n) {
                Some(What::Field(o, _)) => nodes.contains(&p.parts_of(o).0),
                Some(What::SheetPin(s, _)) => nodes.contains(&p.page().sheets[s as usize].node),
                _ => false,
            },
            Source::Pin { .. } => nodes.contains(&p.node(s)),
            _ => false,
        };
        let items = (0u32..).zip(&self.scene.items).filter(|(_, i)| moves(i.source));
        let items: Vec<u32> = items.map(|(i, _)| i).collect();
        self.lit = only(&self.scene, &items);
        Ok(())
    }

    /// Works out what it does to the nets. This takes longer than all the rest.
    pub fn look(&mut self, what: &dyn Attempt) {
        let design = &self.pages.design;
        self.rewired = what.judge(self.before.compare(design, &Nets::new(design)));
        self.stale = false;
    }
}
