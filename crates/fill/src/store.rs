//! Fills an open board, in two steps: the copper is found on a copy of the board, for which a
//! window need not wait, and then put into the board with one change.

use crate::{Doubt, Poured, pour, pour_unless};
use ecad_board::{Board, Edit, EditError, LayerSet, PadKind, Unconnected, Zone, ZoneFill};
use ecad_connect::{Contacts, settle_nets};
use ecad_geom::{Chain, Pt};
use ecad_rules::Rules;
use ecad_sexpr::NodeId;
use ecad_shape::{Places, item::Outlines};
use ecad_teardrop::Flare;
use std::collections::{HashMap, HashSet};

/// New copper for zones.
#[derive(Clone, Debug, Default)]
pub struct Refill {
    /// The zones whose copper is not as before, with all of their new copper.
    pub zones: Vec<(NodeId, Vec<ZoneFill>)>,
    /// Pads and vias that only have copper where something is connected, and are not joined by
    /// zones as before, with all layers where they are now.
    pub joins: Vec<(NodeId, LayerSet)>,
    /// Teardrops that are no longer right.
    pub gone: Vec<NodeId>,
    /// New teardrops with their copper.
    pub teardrops: Vec<(Flare, Vec<ZoneFill>)>,
    /// New priorities of teardrops that stay.
    pub ranks: Vec<(NodeId, u32)>,
}

/// Finds the copper of all zones, by the rules of the board's project. Teardrops are made anew if
/// pads or vias ask for some.
pub fn refill(mut board: Board) -> Refill {
    settle_nets(&mut board);
    let rules = Rules::load(&board, &Places::new(&board));
    if ecad_teardrop::are_made(&board) && ecad_teardrop::are_used(&board, &rules.settings.teardrops.track_ends) {
        return with_teardrops(board, &rules);
    }
    let places = Places::with_rules(&board, &rules);
    Refill::new(&board, pour(&Outlines::new(&board, &rules), &places, &rules))
}

fn with_teardrops(mut board: Board, rules: &Rules) -> Refill {
    let zones = std::mem::take(&mut board.zones);
    let (old, others) = zones.into_iter().partition::<Vec<_>, _>(|z| z.teardrop.is_some());
    board.zones = others;
    let found = {
        let places = Places::with_rules(&board, rules);
        let outlines = Outlines::new(&board, rules);
        ecad_teardrop::find(&Contacts::new(&outlines), &rules.on(&board, &places))
    };

    // Now they are zones as all others.
    let gone: Vec<NodeId> = old.iter().map(|z| z.node).collect();
    let put_in = |edit: &mut Edit| {
        edit.delete(&gone)?;
        found.flares.iter().map(|f| f.add_to(edit)).collect::<Result<Vec<NodeId>, _>>()
    };
    // This can't fail, but if it did, the teardrops would stay as they are.
    let Ok(nodes) = board.edit("", put_in) else { return Refill::default() };
    settle_nets(&mut board);
    let places: HashMap<NodeId, usize> = board.zones.iter().enumerate().map(|(i, z)| (z.node, i)).collect();
    let by_id: HashMap<u128, usize> =
        found.flares.iter().zip(&nodes).filter_map(|(f, n)| Some((f.id, *places.get(n)?))).collect();
    let doubts = found.doubts.iter().filter_map(|d| {
        Some(Doubt { zone: *by_id.get(&d.flare)?, pad: d.pad, track: d.track })
    });
    let doubts: Vec<Doubt> = doubts.collect();
    let rules = Rules::load(&board, &Places::new(&board));
    let (poured, unwanted) = {
        let shapes = Places::with_rules(&board, &rules);
        pour_unless(&Outlines::new(&board, &rules), &shapes, &rules, &doubts)
    };

    let mut all = Refill::new(&board, poured);
    let mut copper: HashMap<NodeId, Vec<ZoneFill>> = HashMap::new();
    let new: HashSet<NodeId> = nodes.iter().copied().collect();
    all.zones.retain_mut(|(node, fills)| {
        let is_old = !new.contains(node);
        if !is_old {
            copper.insert(*node, std::mem::take(fills));
        }
        is_old
    });
    let unwanted: HashSet<u128> = by_id.iter().filter(|(_, i)| unwanted.contains(i)).map(|(id, _)| *id).collect();
    let is_wanted = |f: &Flare| !unwanted.contains(&f.id) && !(f.is_mask() && unwanted.contains(&f.of_mask()));
    let wanted = found.flares.into_iter().zip(nodes).filter(|(f, _)| is_wanted(f));
    let (mut flares, nodes): (Vec<Flare>, Vec<NodeId>) = wanted.unzip();
    if !unwanted.is_empty() {
        ecad_teardrop::set_priorities(&mut flares);
    }

    // What is as before stays, so that files change only where boards do.
    let mut before: HashMap<Option<Pt>, Vec<&Zone>> = HashMap::new();
    let first = |z: &Zone| z.outline.first()?.points().first().copied();
    old.iter().for_each(|z| before.entry(first(z)).or_default().push(z));
    for (flare, node) in flares.into_iter().zip(nodes) {
        let fills = copper.remove(&node).unwrap_or_default();
        let same = before.get_mut(&flare.outline.first().copied());
        let same = same.and_then(|all| Some(all.swap_remove(all.iter().position(|z| flare.is(z))?)));
        match same {
            None => all.teardrops.push((flare, fills)),
            Some(z) => {
                if z.priority != flare.priority {
                    all.ranks.push((z.node, flare.priority));
                }
                if z.fills != fills {
                    all.zones.push((z.node, fills));
                }
            }
        }
    }
    all.gone = before.into_values().flatten().map(|z| z.node).collect();
    all.gone.sort_unstable();
    all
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
        let zones = zones.collect();
        if !board.can_have_zone_layers() {
            return Refill { zones, ..Refill::default() };
        }
        let vias = board.vias.iter().map(|v| (v.node, &v.unconnected, v.zone_layers));
        let pads = board.footprints.iter().flat_map(|f| &f.pads).filter(|p| p.kind == PadKind::ThroughHole);
        let holes = vias.chain(pads.map(|p| (p.node, &p.unconnected, p.zone_layers)));
        let joins = holes.filter(|h| *h.1 != Unconnected::Keep).filter_map(|(node, _, before)| {
            let now = poured.joins.of_hole(node).copper;
            let is_same = before.map_or(board.zones.is_empty(), |b| b == now);
            (!is_same).then_some((node, now))
        });
        Refill { zones, joins: joins.collect(), ..Refill::default() }
    }

    pub fn is_empty(&self) -> bool {
        self.zones.is_empty() && self.joins.is_empty() && !self.changes_teardrops()
    }

    /// Whether there will be other teardrops than before.
    pub fn changes_teardrops(&self) -> bool {
        !self.gone.is_empty() || !self.teardrops.is_empty() || !self.ranks.is_empty()
    }

    /// Puts the copper only into the lists of a copy of the board, for all that looks there, such
    /// as [`ecad_connect::pieces`]. The file of the copy stays as it is, apart from teardrops.
    pub fn show(&self, board: &mut Board) {
        let new: HashMap<_, _> = self.zones.iter().map(|(node, fills)| (*node, fills)).collect();
        for z in &mut board.zones {
            if let Some(fills) = new.get(&z.node) {
                (z.fills, z.fill_pen) = ((*fills).clone(), 0);
            }
        }
        let new: HashMap<_, _> = self.joins.iter().copied().collect();
        let vias = board.vias.iter_mut().map(|v| (v.node, &mut v.zone_layers));
        let pads = board.footprints.iter_mut().flat_map(|f| &mut f.pads).map(|p| (p.node, &mut p.zone_layers));
        for (node, layers) in vias.chain(pads) {
            if let Some(&now) = new.get(&node) {
                *layers = Some(now);
            }
        }
        if self.changes_teardrops() {
            // It is a copy, so there is no one to tell if zones are not there any more.
            let _ = board.edit("", |e| self.store_teardrops(e));
        }
    }

    /// Puts the copper into the board that was copied. If a zone, pad or via was deleted since
    /// then, this is an error, and the copper has to be found again. That is best after any other
    /// change, too.
    pub fn store(&self, edit: &mut Edit) -> Result<(), EditError> {
        self.zones.iter().try_for_each(|(zone, fills)| edit.set_fills(*zone, fills))?;
        self.joins.iter().try_for_each(|&(hole, layers)| edit.set_zone_layers(hole, layers))?;
        self.store_teardrops(edit)
    }

    fn store_teardrops(&self, edit: &mut Edit) -> Result<(), EditError> {
        if !self.gone.is_empty() {
            edit.delete(&self.gone)?;
        }
        self.ranks.iter().try_for_each(|&(zone, priority)| Flare::rank(edit, zone, priority))?;
        self.teardrops.iter().try_for_each(|(flare, fills)| {
            let zone = flare.add_to(edit)?;
            edit.set_fills(zone, fills)
        })
    }
}
