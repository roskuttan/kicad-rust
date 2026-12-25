//! Whole moves on small boards.

use crate::drag::Dragger;
use crate::item::{Item, Kinds, Layers, Net, Thing};
use crate::place::Placer;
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
}

fn at(x: f64, y: f64) -> Pt {
    pt((x * MM as f64) as Nm, (y * MM as f64) as Nm)
}

fn sizes() -> Sizes {
    Sizes {
        width: MM / 4,
        is_width_chosen: false,
        min_width: MM / 5,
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
