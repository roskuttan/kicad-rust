//! The sizes that the rules of a board ask for. Whoever wrote them knows more than any calculation,
//! such as what the board maker's own tool says.

use ecad_board::{Board, Layer, NetId, Track};
use ecad_geom::{Nm, Pt};
use ecad_intent::Intent;
use ecad_rules::{Item, Kind, Limit, NoShapes, Rule, Rules, Source};
use rayon::prelude::*;
use std::collections::HashMap;

/// What the rules say about one size.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Wish {
    least: Option<Nm>,
    pub best: Option<Nm>,
    most: Option<Nm>,
}

impl Wish {
    pub fn clamp(&self, size: Nm) -> Nm {
        size.min(self.most.unwrap_or(Nm::MAX)).max(self.least.unwrap_or(0))
    }

    /// Whether a size is the best one, but for rounding.
    pub fn is_met_by(&self, size: Nm) -> bool {
        self.best.is_some_and(|b| (size - b).abs() <= b / 50)
    }
}

/// For the tracks of a net on a layer.
#[derive(Clone, PartialEq, Debug)]
pub struct Ruled {
    /// Of the rule.
    pub name: String,
    pub width: Wish,
    pub gap: Wish,
}

pub fn of(board: &Board, rules: &Rules, intent: &Intent) -> HashMap<(NetId, Layer), Ruled> {
    if !rules.has_custom(Kind::TrackWidth) && !rules.has_custom(Kind::PairGap) {
        return HashMap::new();
    }
    let on = rules.on(board, &NoShapes);
    let layers: Vec<Layer> =
        board.layers.iter().map(|l| l.layer).filter(|l| l.is_copper()).collect();
    let track = |net: NetId, layer: Layer| Track {
        node: board.doc.root(),
        start: Pt::default(),
        end: Pt::default(),
        mid: None,
        width: rules.settings.setup.track_width,
        layer,
        net,
        locked: false,
        mask_opening: false,
        mask_margin: None,
    };
    let of_net = |net: NetId| {
        let partner = intent.net(net).partner;
        let on = &on;
        let of_layer = move |&layer: &Layer| {
            let (own, other) = (track(net, layer), partner.map(|n| track(n, layer)));
            let other = other.as_ref().map(Item::Track);
            let ask = |kind| on.eval(kind, Item::Track(&own), other, Some(layer));
            let mut name = None;
            let width = wish(ask(Kind::TrackWidth), &mut name);
            let gap = other.and_then(|_| ask(Kind::PairGap));
            let gap = wish(gap, &mut name);
            Some(((net, layer), Ruled { name: name?, width, gap }))
        };
        layers.iter().filter_map(of_layer).collect::<Vec<_>>()
    };
    let nets = (0..board.nets.len() as u32).into_par_iter().map(NetId);
    nets.filter(|n| *n != NetId::NONE).flat_map_iter(of_net).collect()
}

/// What rules that a person wrote say. `name` becomes that of the first such rule.
fn wish(limit: Option<Limit<'_>>, name: &mut Option<String>) -> Wish {
    let Some(limit) = limit else { return Wish::default() };
    let mut of = |rule: Option<&Rule>, size: Option<Nm>| {
        let rule = rule.filter(|r| r.source == Source::Custom)?;
        let size = size?;
        name.get_or_insert_with(|| rule.name.clone());
        Some(size)
    };
    Wish {
        best: of(limit.opt_rule, limit.range.opt),
        least: of(limit.min_rule, limit.range.min),
        most: of(limit.max_rule, limit.range.max),
    }
}
