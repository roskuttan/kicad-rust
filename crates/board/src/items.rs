//! The items of a board, read one at a time so that an edit only reads again what it changed.

use crate::model::*;
use crate::read::Reader;
use ecad_sexpr::NodeId;
use std::collections::HashSet;

/// Something with its own list in the file.
trait Item {
    fn node(&self) -> NodeId;
}

macro_rules! items {
    ($($name:ident: $type:ty, $node:expr;)*) => {
        #[derive(Default)]
        pub(crate) struct Items {
            $($name: Vec<$type>,)*
        }

        $(impl Item for $type {
            fn node(&self) -> NodeId {
                let node: fn(&$type) -> NodeId = $node;
                node(self)
            }
        })*

        impl Items {
            pub fn put_in(self, board: &mut Board) {
                $(board.$name = self.$name;)*
            }

            fn take_from(board: &mut Board) -> Unchanged {
                Unchanged { $($name: std::mem::take(&mut board.$name).into_iter().peekable(),)* }
            }
        }

        /// The items from before an edit, in the order of the file.
        struct Unchanged {
            $($name: std::iter::Peekable<std::vec::IntoIter<$type>>,)*
        }

        impl Unchanged {
            /// Moves the item at `node` over to `items`, if there is one.
            fn keep(&mut self, node: NodeId, changed: &HashSet<NodeId>, items: &mut Items) {
                $(
                    while self.$name.next_if(|i| changed.contains(&i.node())).is_some() {}
                    if let Some(item) = self.$name.next_if(|i| i.node() == node) {
                        items.$name.push(item);
                        return;
                    }
                )*
            }
        }
    };
}

items! {
    footprints: Footprint, |i| i.node;
    tracks: Track, |i| i.node;
    vias: Via, |i| i.node;
    zones: Zone, |i| i.node;
    shapes: Shape, |i| i.node;
    texts: Text, |i| i.node;
    text_boxes: TextBox, |i| i.text.node;
    tables: Table, |i| i.node;
    dimensions: Dimension, |i| i.node;
    barcodes: Barcode, |i| i.text.node;
    targets: Target, |i| i.node;
    others: (String, NodeId), |i| i.1;
}

impl Items {
    pub fn read(&mut self, r: &mut Reader, n: NodeId, head: &str) {
        match head {
            "footprint" | "module" => self.footprints.push(r.footprint(n)),
            "segment" | "arc" => self.tracks.extend(r.track(n)),
            "via" => self.vias.push(r.via(n)),
            "zone" => self.zones.push(r.zone(n, None)),
            "gr_text" => self.texts.push(r.text_item(n, None)),
            "gr_text_box" => self.text_boxes.extend(r.text_box(n, None)),
            "table" => self.tables.extend(r.table(n, None)),
            "dimension" => self.dimensions.extend(r.dimension(n)),
            "barcode" => self.barcodes.extend(r.barcode(n)),
            "target" => self.targets.extend(r.target(n)),
            _ if head.starts_with("gr_") => match r.shape(n, None) {
                Some(s) => self.shapes.push(s),
                None => self.others.push((head.to_owned(), n)),
            },
            _ => self.others.push((head.to_owned(), n)),
        }
    }
}

/// Lists at the top of the file that are settings, not items.
pub(crate) fn is_setting(head: &str) -> bool {
    matches!(
        head,
        "version"
            | "generator_version"
            | "generator"
            | "host"
            | "general"
            | "paper"
            | "page"
            | "title_block"
            | "property"
            | "setup"
            | "layers"
            | "net"
            | "variants"
    )
}

impl Board {
    /// Reads the items in `changed` again. The others keep their order.
    pub(crate) fn refresh(&mut self, changed: &HashSet<NodeId>) {
        self.read_head();
        let mut old = Items::take_from(self);
        let mut items = Items::default();
        let (names, nets) = (std::mem::take(&mut self.names), std::mem::take(&mut self.nets));
        let mut r = Reader::resume(&self.doc, self.version, names, nets);
        r.variant.clone_from(&self.variant);
        for n in self.doc.args(self.doc.root()) {
            let Some(head) = self.doc.head(n) else {
                continue;
            };
            if !changed.contains(&n) {
                if !is_setting(head) {
                    old.keep(n, changed, &mut items);
                }
            } else if head == "net" {
                r.declare_net(n);
            } else {
                items.read(&mut r, n, head);
            }
        }
        let warnings;
        (self.names, self.nets, warnings) = r.finish();
        for w in warnings {
            if !self.warnings.contains(&w) {
                self.warnings.push(w);
            }
        }
        items.put_in(self);
    }
}
