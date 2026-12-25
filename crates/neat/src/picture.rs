//! What is where on a page, taken from its drawing, so that every text has its true size.

use ecad_geom::{Pt, Rect, pt};
use ecad_scene::{Ink, Source, Surface, build_page};
use ecad_schematic::{Classes, Design, DrawingKind};
use ecad_sexpr::NodeId;
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum What {
    /// The body of a symbol or the box of a sheet.
    Body,
    /// The line of a pin.
    Pin,
    /// Words that belong to a symbol and stay where they are in it.
    PinText,
    /// A field of a symbol, which can lie anywhere beside it.
    Field,
    /// A label with its outline.
    Label,
    /// Free text.
    Note,
}

impl What {
    pub fn is_text(self) -> bool {
        !matches!(self, What::Body | What::Pin)
    }
}

/// One thing on the page and the room it takes.
#[derive(Clone, Copy, Debug)]
pub struct Piece {
    pub what: What,
    pub area: Rect,
    /// The item itself. For what belongs to a pin, its symbol.
    pub node: NodeId,
    /// The symbol, label or sheet it is part of.
    pub owner: NodeId,
}

pub fn pieces(design: &Design, sheet: usize) -> Vec<Piece> {
    let page = design.page(sheet);
    // Net classes only change widths and colours, which do not matter here.
    let scene = build_page(design, &Classes::default(), sheet);
    let mut areas: Vec<[Rect; 3]> = vec![[Rect::EMPTY; 3]; scene.items.len()];
    for s in &scene.sheets {
        let Surface::Ink(ink, _) = s.surface else { continue };
        // What one item draws falls apart into lines and two kinds of text.
        let kind = match ink {
            Ink::PinNumber => 1,
            Ink::PinName => 2,
            Ink::Frame | Ink::Wire | Ink::Bus | Ink::Junction | Ink::NoConnect | Ink::NotFitted => {
                continue;
            }
            _ => 0,
        };
        for b in &s.bars {
            let a = &mut areas[b.item as usize][kind];
            *a = a.union(b.bounds());
        }
        for v in &s.vertices {
            areas[v.item as usize][kind].add(pt(v.at[0], v.at[1]));
        }
    }

    let mut known: HashMap<NodeId, (What, NodeId)> = HashMap::new();
    for s in &page.symbols {
        known.insert(s.node, (What::Body, s.node));
        known.extend(s.fields.iter().map(|f| (f.node, (What::Field, s.node))));
    }
    for s in &page.sheets {
        known.insert(s.node, (What::Body, s.node));
        known.extend(s.fields.iter().map(|f| (f.node, (What::Label, s.node))));
        known.extend(s.pins.iter().map(|p| (p.node, (What::PinText, s.node))));
    }
    for l in &page.labels {
        known.insert(l.node, (What::Label, l.node));
        known.extend(l.fields.iter().map(|f| (f.node, (What::Label, l.node))));
    }
    for d in &page.directives {
        known.insert(d.node, (What::Label, d.node));
        known.extend(d.fields.iter().map(|f| (f.node, (What::Label, d.node))));
    }
    for d in &page.drawings {
        if matches!(d.kind, DrawingKind::Note(_)) {
            known.insert(d.node, (What::Note, d.node));
        }
    }

    let mut out = Vec::new();
    for (item, areas) in scene.items.iter().zip(areas) {
        match item.source {
            Source::Node(node) => {
                if let Some(&(what, owner)) = known.get(&node).filter(|_| !areas[0].is_empty()) {
                    out.push(Piece { what, area: areas[0], node, owner });
                }
            }
            Source::Pin { symbol, .. } => {
                let node = page.symbols[symbol as usize].node;
                for (k, area) in areas.into_iter().enumerate().filter(|(_, a)| !a.is_empty()) {
                    let what = if k == 0 { What::Pin } else { What::PinText };
                    out.push(Piece { what, area, node, owner: node });
                }
            }
            _ => {}
        }
    }
    out
}

/// Whether two areas cover each other by more than a hair on every side.
pub fn overlap(a: &Rect, b: &Rect, hair: i32) -> bool {
    a.min.x + hair < b.max.x
        && b.min.x + hair < a.max.x
        && a.min.y + hair < b.max.y
        && b.min.y + hair < a.max.y
}

/// Whether a line goes through an area.
pub fn passes(line: [Pt; 2], area: &Rect) -> bool {
    let [a, b] = line;
    let along = Rect::of([a, b]);
    if !(along.min.x < area.max.x
        && area.min.x < along.max.x.max(along.min.x + 1)
        && along.min.y < area.max.y
        && area.min.y < along.max.y.max(along.min.y + 1))
    {
        return false;
    }
    if a.x == b.x || a.y == b.y {
        return true;
    }
    // A slanted line passes if the corners are not all on one side of it.
    let side = |p: Pt| {
        (b.x as i64 - a.x as i64) * (p.y as i64 - a.y as i64)
            - (b.y as i64 - a.y as i64) * (p.x as i64 - a.x as i64)
    };
    let corners =
        [area.min, area.max, pt(area.min.x, area.max.y), pt(area.max.x, area.min.y)].map(side);
    corners.iter().any(|&s| s > 0) && corners.iter().any(|&s| s < 0)
}
