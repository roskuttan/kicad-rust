//! Shows what a move on a schematic would lead to, by making it on a copy.

use crate::document::only;
use crate::joins::{Joints, Rewired};
use crate::page_change::Route;
use crate::pages::{Pages, What};
use ecad_geom::pt;
use ecad_scene::{Scene, Source};
use ecad_schematic::{EditError, Nets};
use std::collections::HashSet;

/// Names the change on the copy, to know it from those that were there before.
const NAME: &str = "\u{0}trial";

pub(crate) struct Trial {
    pages: Pages,
    pub scene: Scene,
    /// Only what moves.
    pub lit: Scene,
    before: Joints,
    /// What it does to the nets, as last looked at.
    pub rewired: Rewired,
    /// Has not been looked at since the last try.
    pub stale: bool,
}

impl Trial {
    pub fn new(pages: &Pages, route: &Route) -> Result<Trial, EditError> {
        let mut pages = pages.clone();
        let scene = pages.draw();
        let lit = only(&scene, &[]);
        let before = Joints::of(&pages);
        let rewired = Rewired::default();
        let mut trial = Trial { pages, scene, lit, before, rewired, stale: false };
        trial.show(route)?;
        Ok(trial)
    }

    /// Takes the last try back and makes another.
    pub fn show(&mut self, route: &Route) -> Result<(), EditError> {
        let p = &mut self.pages;
        let path = p.path().to_owned();
        let page = p.design.sheets[p.sheet].page;
        if p.page().next_undo() == Some(NAME) {
            p.design.undo();
        }
        let idle = route.by == pt(0, 0) && route.steps.is_empty() && !route.copy;
        let nodes = match idle {
            true => route.nodes.clone(),
            false => p.design.edit(page, NAME, |e| route.apply(e))?,
        };
        p.show_again(&path);
        self.stale = !idle && route.wired;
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
    pub fn look(&mut self, route: &Route) {
        let design = &self.pages.design;
        self.rewired = route.judge(self.before.compare(design, &Nets::new(design)));
        self.stale = false;
    }
}
