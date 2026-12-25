//! Fills an open board, in two steps: the copper is found on a copy of the board, for which a
//! window need not wait, and then put into the board with one change.

use crate::{Poured, pour};
use ecad_board::{Board, Edit, EditError, ZoneFill};
use ecad_connect::settle_nets;
use ecad_geom::Chain;
use ecad_rules::Rules;
use ecad_sexpr::NodeId;
use ecad_shape::{Places, item::Outlines};
use std::collections::HashMap;

/// New copper for zones.
#[derive(Clone, Debug, Default)]
pub struct Refill {
    /// The zones whose copper is not as before, with all of their new copper.
    pub zones: Vec<(NodeId, Vec<ZoneFill>)>,
}

/// Finds the copper of all zones, by the rules of the board's project.
pub fn refill(mut board: Board) -> Refill {
    settle_nets(&mut board);
    let rules = Rules::load(&board, &Places::new(&board));
    let places = Places::with_rules(&board, &rules);
    Refill::new(&board, pour(&Outlines::new(&board, &rules), &places, &rules))
}

impl Refill {
    pub fn new(board: &Board, poured: Poured) -> Refill {
        let mut new = vec![None; board.zones.len()];
        for f in poured.fills {
            let pieces = f.copper.polygons.into_iter().enumerate().map(|(i, p)| ZoneFill {
                layer: f.layer,
                island: f.islands.contains(&i),
                outline: Chain::from_points(p.outline),
            });
            new[f.zone].get_or_insert_with(Vec::new).extend(pieces);
        }
        let zones = board.zones.iter().zip(new).filter_map(|(z, fills)| {
            let fills = fills?;
            let is_same = z.fill_pen == 0 && z.fills == fills;
            (!is_same).then_some((z.node, fills))
        });
        Refill { zones: zones.collect() }
    }

    pub fn is_empty(&self) -> bool {
        self.zones.is_empty()
    }

    /// Puts the copper only into the lists of a copy of the board, for all that looks there, such
    /// as [`ecad_connect::pieces`]. The file of the copy stays as it is.
    pub fn show(&self, board: &mut Board) {
        let new: HashMap<_, _> = self.zones.iter().map(|(node, fills)| (*node, fills)).collect();
        for z in &mut board.zones {
            if let Some(fills) = new.get(&z.node) {
                (z.fills, z.fill_pen) = ((*fills).clone(), 0);
            }
        }
    }

    /// Puts the copper into the board that was copied. If a zone was deleted since then, this is
    /// an error, and the copper has to be found again. That is best after any other change, too.
    pub fn store(&self, edit: &mut Edit) -> Result<(), EditError> {
        self.zones.iter().try_for_each(|(zone, fills)| edit.set_fills(*zone, fills))
    }
}
