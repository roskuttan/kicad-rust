//! Whole moves on small boards.

use crate::bundle::Bundle;
use crate::drag::{Drag, Dragger};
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
fn vias_stay_on_their_pads() {
    // The pad is on the front, and the track passes on the back.
    for like_kicad in [false, true] {
        let mut board = Board::new();
        for x in [0.0, 20.0] {
            board.pad(1, x, 0.0);
        }
        board.track(1, &[(0.0, 0.0), (20.0, 0.0)]);
        let shape = Shape::Circle { center: at(10.0, 2.0), radius: MM / 2 };
        board.world.add(ROOT, Item::solid(at(10.0, 2.0), shape, Net::new(2), Layers::one(1)));
        let spot = at(10.0, 1.9);
        let via = Item::via(
            spot,
            Layers::new(0, 1),
            6 * MM / 10,
            3 * MM / 10,
            Net::new(2),
            ViaKind::Through,
        );
        board.world.add(ROOT, via);
        board.world.tidy();
        let settings = Settings { mode: Mode::Shove, like_kicad, ..Settings::default() };
        let held = board.tracks[0];
        let mut dragger =
            Dragger::new(&mut board.world, settings, at(6.0, 0.0), held, false).unwrap();
        for step in 1..25 {
            dragger.go_to(&mut board.world, at(6.0, step as f64 / 10.0));
        }
        let node = dragger.node();
        board.check(node);
        let vias = board.world.in_net(node, Net::new(2), Kinds::VIA);
        let at_end = board.world.item(vias[0]).pos;
        assert_eq!((at_end - at(10.0, 2.0)).vec().length() > (MM / 2) as f64, like_kicad);
    }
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

fn grid_settings(mode: Mode) -> Settings {
    Settings { mode, ..Settings::default() }
}

/// The corners of what is dragged, in millimetres.
fn ways_of(drag: &dyn Drag) -> Vec<Vec<(f64, f64)>> {
    let mut out = Vec::new();
    for moved in drag.moved() {
        if let crate::drag::Moved::Line(line) = moved {
            let mm = |v: Nm| v as f64 / MM as f64;
            out.push(line.chain.points().iter().map(|p| (mm(p.x), mm(p.y))).collect());
        }
    }
    out
}

#[test]
fn both_lines_of_a_pair_are_dragged() {
    // The gap is 0.25 mm. Net 3 is in the way and has to go.
    let mut board = Board::new();
    board.track(1, &[(0.0, 0.0), (3.0, 0.0), (4.0, 1.0), (16.0, 1.0), (17.0, 0.0), (20.0, 0.0)]);
    let off = 0.5 * (std::f64::consts::SQRT_2 - 1.0);
    board.track(
        2,
        &[
            (0.0, 0.5),
            (3.0 - off, 0.5),
            (4.0 - off, 1.5),
            (16.0 + off, 1.5),
            (17.0 + off, 0.5),
            (20.0, 0.5),
        ],
    );
    board.track(3, &[(0.0, 3.0), (20.0, 3.0)]);
    for (net, y) in [(1, 0.0), (2, 0.5), (3, 3.0)] {
        for x in [-0.5, 20.5] {
            let center = at(x, y);
            let shape = Shape::Circle { center, radius: MM / 8 };
            let id =
                board.world.add(ROOT, Item::solid(center, shape, Net::new(net), Layers::one(0)));
            board.tracks.push(id);
        }
        board.track(net, &[(-0.5, y), (0.0, y)]);
        board.track(net, &[(20.0, y), (20.5, y)]);
    }
    board.world.tidy();
    let held = board.tracks[2];
    let mut bundle =
        Bundle::new(&mut board.world, grid_settings(Mode::Shove), at(10.0, 1.0), held, &[], true)
            .unwrap();
    assert_eq!(bundle.nets().len(), 2);
    for step in 1..30 {
        let y = 1.0 + step as f64 / 10.0;
        assert!(bundle.go_to(&mut board.world, at(10.0, y)), "no way at {y}");
        board.check(bundle.node());
        let [p, n] = &ways_of(&bundle)[..] else { panic!("{:?}", ways_of(&bundle)) };
        // As much coupled as before: six sides, of which the middle one is now elsewhere.
        assert_eq!((p.len(), n.len()), (6, 6), "{p:?} {n:?}");
        assert_eq!((p[2].1, n[2].1), (y, y + 0.5));
    }
    for y in [1.0, 0.0, -1.0] {
        assert!(bundle.go_to(&mut board.world, at(10.0, y)), "no way at {y}");
        board.check(bundle.node());
    }
    // The other track is back.
    assert_eq!(board.length(bundle.node(), 3), 21.0 * MM as f64);
    let node = bundle.finish(&mut board.world, false).unwrap();
    board.world.commit(node);
    board.check(ROOT);
}

#[test]
fn dragged_tracks_stay_on_what_they_cross() {
    for (mode, x) in [(Mode::Shove, 5.0), (Mode::WalkAround, 5.0), (Mode::Shove, 15.0)] {
        let mut board = Board::new();
        for net in [1, 2] {
            let y = 0.5 * net as f64;
            board.track(net, &[(0.0, y), (20.0, y)]);
            for x in [0.0, 20.0] {
                let center = at(x, y);
                let shape = Shape::Circle { center, radius: MM / 8 };
                board.world.add(ROOT, Item::solid(center, shape, Net::new(net), Layers::one(0)));
            }
        }
        // The first track only passes over the edge of this pad.
        let center = at(10.0, 0.1);
        let shape = Shape::Circle { center, radius: MM * 3 / 10 };
        board.world.add(ROOT, Item::solid(center, shape, Net::new(1), Layers::one(0)));
        board.world.tidy();
        let held = board.tracks[0];
        let mut bundle =
            Bundle::new(&mut board.world, grid_settings(mode), at(x, 0.5), held, &[], true)
                .unwrap();
        for step in 1..15 {
            bundle.go_to(&mut board.world, at(x, 0.5 + step as f64 / 10.0));
            let ways = ways_of(&bundle);
            let near = |w: &[(f64, f64)]| {
                w.iter().map(|p| (p.0 - 10.0).hypot(p.1 - 0.5)).fold(f64::INFINITY, f64::min)
            };
            assert!(near(&ways[0]) < 0.3, "{x} {step}: {ways:?}");
            assert!(ways[0].iter().any(|p| p.1 > 0.5), "{x} {step}: {ways:?}");
        }
        let node = bundle.finish(&mut board.world, false).unwrap();
        board.world.commit(node);
        board.check(ROOT);
    }
}

#[test]
fn several_tracks_go_around_a_pad() {
    for mode in [Mode::Shove, Mode::WalkAround] {
        let mut board = Board::new();
        for net in 4..8 {
            let y = net as f64 * 0.6;
            board.track(net, &[(0.0, y), (20.0, y)]);
            for x in [0.0, 20.0] {
                let center = at(x, y);
                let shape = Shape::Circle { center, radius: MM / 8 };
                board.world.add(ROOT, Item::solid(center, shape, Net::new(net), Layers::one(0)));
            }
        }
        board.pad(9, 10.0, 7.0);
        board.world.tidy();
        let tracks = board.tracks.clone();
        let mut bundle = Bundle::new(
            &mut board.world,
            grid_settings(mode),
            at(10.0, 2.4),
            tracks[0],
            &tracks[1..],
            true,
        )
        .unwrap();
        for step in 1..40 {
            let y = 2.4 + step as f64 / 10.0;
            assert!(bundle.go_to(&mut board.world, at(10.0, y)), "{mode:?} {step}");
            assert!(bundle.is_ok());
            board.check(bundle.node());
            let ways = ways_of(&bundle);
            assert_eq!(ways.len(), 4);
            // They keep their distance, and turn as little as the pads allow.
            let level = |i: usize| ways[i][ways[i].len() / 2].1;
            for (i, way) in ways.iter().enumerate() {
                assert!(way.len() <= 6, "{way:?}");
                assert!((level(i) - level(0) - i as f64 * 0.6).abs() < 2e-6, "{ways:?}");
            }
            // There is room for 1.975 mm below the pad. All of them go to the other side of it
            // when that is nearer to the pointer.
            let (below, above) = (4.375, 7.825);
            let nearest = if y < (below + above) / 2.0 + 0.1 { y.min(below) } else { above };
            assert!((level(0) - nearest).abs() < 1e-6, "{y}: {ways:?}");
        }
        let node = bundle.finish(&mut board.world, false).unwrap();
        board.world.commit(node);
        board.check(ROOT);
    }
}
