//! Whole moves on small boards.

use crate::drag::Dragger;
use crate::item::{Item, Kinds, Layers, Net, Thing};
use crate::lay::Lay;
use crate::place::Placer;
use crate::place_pair::{PairPlacer, Start};
use crate::seg::seg;
use crate::settings::{Mode, Settings, Sizes};
use crate::world::{ItemId, NodeId, ROOT, Rules, Search, World};
use ecad_board::ViaKind;
use ecad_geom::{Nm, Pt, pt};
use ecad_shape::Shape;

const MM: Nm = 1_000_000;
const GAP: Nm = MM / 5;

struct OneGap;

impl Rules for OneGap {
    fn clearance(&self, a: &Thing, b: &Thing, _: bool) -> Nm {
        if a.net() == b.net() { -1 } else { GAP }
    }

    fn pair(&self, net: Net) -> Option<[Net; 2]> {
        let pair = [Net::new(1), Net::new(2)];
        pair.contains(&net).then_some(pair)
    }
}

fn at(x: f64, y: f64) -> Pt {
    pt((x * MM as f64) as Nm, (y * MM as f64) as Nm)
}

fn sizes() -> Sizes {
    Sizes {
        width: MM / 4,
        is_width_chosen: false,
        min_width: MM / 5,
        gap: MM / 5,
        via_gap: MM / 5,
        via_diameter: 6 * MM / 10,
        via_drill: 3 * MM / 10,
        via_layers: Layers::new(0, 1),
        via_kind: ViaKind::Through,
    }
}

struct Board {
    world: World<'static>,
    tracks: Vec<ItemId>,
}

impl Board {
    fn new() -> Board {
        Board { world: World::new(Box::new(OneGap), GAP), tracks: Vec::new() }
    }

    fn track(&mut self, net: u32, points: &[(f64, f64)]) {
        for w in points.windows(2) {
            let ends = seg(at(w[0].0, w[0].1), at(w[1].0, w[1].1));
            let id = self.world.add(ROOT, Item::segment(ends, MM / 4, Net::new(net), 0));
            self.tracks.push(id);
        }
    }

    fn pad(&mut self, net: u32, x: f64, y: f64) -> ItemId {
        let center = at(x, y);
        let shape = Shape::Circle { center, radius: MM / 2 };
        self.world.add(ROOT, Item::solid(center, shape, Net::new(net), Layers::one(0)))
    }

    /// Everything on a branch keeps its distance.
    fn check(&self, node: NodeId) {
        let search = Search { with_epsilon: false, ..Search::default() };
        let (removed, added) = self.world.changes(node);
        let placed = self.world.placed().filter(|id| !removed.contains(id));
        for id in placed.chain(added).filter(|id| !id.is_hole()) {
            let hits = self.world.hits(node, &self.world.thing(id), &search);
            let what = hits.first().map(|h| self.world.item(h.item));
            assert!(what.is_none(), "{:?} is too close to {what:?}", self.world.item(id));
        }
    }

    fn length(&self, node: NodeId, net: u32) -> f64 {
        let ids = self.world.in_net(node, Net::new(net), Kinds::SEGMENT);
        ids.iter().map(|&i| self.world.item(i).ends()).map(|s| (s.b - s.a).vec().length()).sum()
    }
}

#[test]
fn dragged_track_pushes_others() {
    let mut board = Board::new();
    for i in 0..5 {
        let y = i as f64;
        board.pad(i + 1, 0.0, 2.0 * y);
        board.pad(i + 1, 20.0, 2.0 * y);
        board.track(i + 1, &[(0.0, 2.0 * y), (3.0, 2.0 * y), (4.0, 2.0 * y), (20.0, 2.0 * y)]);
    }
    board.world.tidy();
    let settings = Settings { mode: Mode::Shove, ..Settings::default() };
    let first = board.tracks[2];
    let mut dragger =
        Dragger::new(&mut board.world, settings, at(10.0, 0.0), first, false).unwrap();
    for step in 1..60 {
        let y = step as f64 / 10.0;
        assert!(dragger.go_to(&mut board.world, at(10.0, y)), "no way at {y}");
        board.check(dragger.node());
    }
    // Back at the start, everything springs back.
    assert!(dragger.go_to(&mut board.world, at(10.0, 0.0)));
    for net in 2..6 {
        assert_eq!(board.length(dragger.node(), net), 20.0 * MM as f64, "net {net}");
    }
    assert!(dragger.go_to(&mut board.world, at(10.0, 2.0)));
    let node = dragger.finish(&mut board.world, false).unwrap();
    board.world.commit(node);
    board.check(ROOT);
}

#[test]
fn new_track_goes_around_or_pushes() {
    for mode in [Mode::WalkAround, Mode::Shove] {
        let mut board = Board::new();
        let start = board.pad(1, 0.0, 0.0);
        let end = board.pad(1, 20.0, 0.0);
        board.pad(2, 10.0, 0.0);
        board.track(3, &[(15.0, -5.0), (15.0, 1.0)]);
        board.world.tidy();
        let settings = Settings { mode, ..Settings::default() };
        let mut placer =
            Placer::new(&mut board.world, settings, sizes(), at(0.0, 0.0), Some(start), 0);
        for step in 1..=40 {
            let x = step as f64 / 2.0;
            let target = (step == 40).then_some(end);
            placer.go_to(&mut board.world, at(x, 0.0), target);
        }
        assert_eq!(placer.ends().1, at(20.0, 0.0), "{mode:?}");
        assert!(placer.fix(&mut board.world, Some(end), false));
        let node = placer.finish(&mut board.world).unwrap();
        board.check(node);
        board.world.commit(node);
        assert!(board.length(ROOT, 1) < 26.0 * MM as f64);
        board.check(ROOT);
    }
}

/// Pads of a pair at both ends of the board, and more pads of another net in between.
fn pair_board(between: &[(f64, f64)]) -> (Board, [ItemId; 2]) {
    let mut board = Board::new();
    let [start, _, end, _] = [(1, 0.0, -0.75), (2, 0.0, 0.75), (1, 20.0, -0.75), (2, 20.0, 0.75)]
        .map(|(net, x, y)| board.pad(net, x, y));
    for &(x, y) in between {
        board.pad(3, x, y);
    }
    board.world.tidy();
    (board, [start, end])
}

fn pair_placer(board: &mut Board, mode: Mode, start: ItemId) -> PairPlacer {
    let from = at(0.0, -0.75);
    let (ends, ids) = board.world.ends_at(ROOT, from, start).unwrap();
    let settings = Settings { mode, ..Settings::default() };
    let start = Start { ends, ids: ids.to_vec() };
    PairPlacer::new(&mut board.world, settings, sizes(), from, start, 0)
}

/// The lengths of both lines. They have to be free.
fn check_pair(board: &mut Board, placer: &mut PairPlacer, end: Option<ItemId>) -> [f64; 2] {
    // It is only complete if it got to the other pads.
    assert_eq!(placer.fix(&mut board.world, end, false), end.is_some());
    let node = placer.finish(&mut board.world).unwrap();
    board.check(node);
    board.world.commit(node);
    [1, 2].map(|net| board.length(ROOT, net) / MM as f64)
}

#[test]
fn new_pair_goes_around_things() {
    let wall: Vec<_> = (0..8).map(|i| (8.0, i as f64 * 1.1 - 6.0)).collect();
    for mode in [Mode::WalkAround, Mode::Shove] {
        let (mut board, [start, end]) = pair_board(&wall);
        let mut placer = pair_placer(&mut board, mode, start);
        for step in 1..=36 {
            let is_there = placer.go_to(&mut board.world, at(step as f64 / 2.0, 0.0), None);
            // The mouse is on the wall at times. Then the pair ends next to it.
            assert!(is_there || (12..20).contains(&step), "{mode:?} {step}");
            assert_eq!(placer.lines().len(), 2);
        }
        assert!(placer.go_to(&mut board.world, at(20.0, -0.75), Some(end)), "{mode:?}");
        let [p, n] = check_pair(&mut board, &mut placer, Some(end));
        assert!(p > 20.0 && p < 28.0 && (p - n).abs() < 2.0, "{p} {n}");
    }
}

#[test]
fn new_pair_pushes_tracks() {
    let (mut board, [start, end]) = pair_board(&[]);
    board.track(4, &[(5.0, 0.0), (15.0, 0.0)]);
    board.world.tidy();
    let mut placer = pair_placer(&mut board, Mode::Shove, start);
    assert!(placer.go_to(&mut board.world, at(20.0, -0.75), Some(end)));
    check_pair(&mut board, &mut placer, Some(end));
}

#[test]
fn pair_keeps_off_its_old_tracks() {
    for mode in [Mode::WalkAround, Mode::Shove] {
        let (mut board, [start, end]) = pair_board(&[]);
        // The negative net has a branch in the way that stays.
        board.track(2, &[(10.0, -3.0), (10.0, 1.0)]);
        board.pad(2, 10.0, -3.0);
        board.pad(2, 10.0, 1.0);
        board.world.tidy();
        let mut placer = pair_placer(&mut board, mode, start);
        assert!(placer.go_to(&mut board.world, at(20.0, -0.75), Some(end)), "{mode:?}");
        check_pair(&mut board, &mut placer, Some(end));
    }
}

#[test]
fn pair_goes_as_far_as_it_can() {
    // No gap is wide enough for both lines.
    let wall: Vec<_> = (0..80).map(|i| (8.0, i as f64 * 1.3 - 52.0)).collect();
    let (mut board, [start, _]) = pair_board(&wall);
    let mut placer = pair_placer(&mut board, Mode::WalkAround, start);
    assert!(!placer.go_to(&mut board.world, at(15.0, 0.0), None));
    let [p, _] = check_pair(&mut board, &mut placer, None);
    assert!(p > 5.0 && p < 8.0, "{p}");
}

#[test]
fn pair_ends_in_two_vias() {
    let (mut board, [start, _]) = pair_board(&[(8.0, 0.0), (15.0, 0.2)]);
    let mut placer = pair_placer(&mut board, Mode::WalkAround, start);
    placer.set_via(&mut board.world, true);
    assert!(placer.go_to(&mut board.world, at(14.0, 0.0), None));
    let vias: Vec<Pt> = placer.lines().iter().map(|l| l.chain.last()).collect();
    let apart = (vias[0] - vias[1]).vec().length();
    assert!(apart >= (sizes().via_diameter + sizes().via_gap) as f64, "{vias:?}");
    check_pair(&mut board, &mut placer, None);
}

#[test]
fn via_is_dragged_with_its_tracks() {
    let mut board = Board::new();
    let via = Item::via(
        at(5.0, 0.0),
        Layers::new(0, 1),
        6 * MM / 10,
        3 * MM / 10,
        Net::new(1),
        ViaKind::Through,
    );
    let via = board.world.add(ROOT, via);
    board.track(1, &[(0.0, 0.0), (5.0, 0.0), (5.0, 8.0)]);
    board.track(2, &[(7.0, -5.0), (7.0, 5.0)]);
    board.world.tidy();
    for mode in [Mode::Shove, Mode::WalkAround] {
        let settings = Settings { mode, ..Settings::default() };
        let mut dragger =
            Dragger::new(&mut board.world, settings, at(5.0, 0.0), via, false).unwrap();
        for step in 1..20 {
            let x = 5.0 + step as f64 / 10.0;
            assert!(dragger.go_to(&mut board.world, at(x, 0.0)), "{mode:?} at {x}");
            board.check(dragger.node());
        }
    }
}
