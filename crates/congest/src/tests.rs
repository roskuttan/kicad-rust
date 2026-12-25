use crate::{Block, Estimate, Layout, Move, Net, Pin};
use ecad_geom::{MM, Pt, Rect, pt};

/// Enough chance for tests, and the same every time.
struct Dice(u64);

impl Dice {
    fn upto(&mut self, end: i32) -> i32 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.0 >> 33) % end as u64) as i32
    }

    fn point(&mut self, size: i32) -> Pt {
        pt(self.upto(size), self.upto(size))
    }
}

fn square(size: i32) -> Vec<Vec<Pt>> {
    vec![vec![pt(0, 0), pt(size, 0), pt(size, size), pt(0, size)]]
}

fn pin(net: u32, at: Pt) -> Pin {
    Pin { net: Some(net), at, half: (MM / 4, MM / 2), layers: 1 }
}

fn signal() -> Net {
    Net { pitch: 400_000, plane: false, extra: 0 }
}

fn random(dice: &mut Dice) -> Layout {
    let nets = (0..60).map(|i| Net { plane: i == 0, extra: i % 3 * 37, ..signal() }).collect();
    let mut pins: Vec<Pin> = (0..400).map(|_| pin(dice.upto(60) as u32, dice.point(50 * MM))).collect();
    pins[7].net = None;
    let blocks = vec![Block { area: Rect { min: pt(0, 0), max: pt(9 * MM, 9 * MM) }, layers: 3 }];
    Layout { outline: square(50 * MM), layers: 2, nets, pins, blocks }
}

fn state(e: &Estimate) -> (crate::Score, Vec<f64>, Vec<i32>) {
    let grid = e.grid();
    let cells = (0..grid.rows).flat_map(|r| (0..grid.columns).map(move |c| (c, r)));
    (e.score(), cells.map(|(c, r)| e.density(c, r)).collect(), (0..60).map(|n| e.net_length(n)).collect())
}

#[test]
fn a_net_takes_the_shortest_tree() {
    let pins = [(1, 1), (21, 1), (11, 1), (11, 6)].map(|(x, y)| pin(0, pt(x * MM, y * MM)));
    let layout = Layout { outline: square(30 * MM), layers: 2, nets: vec![signal()], pins: pins.to_vec(), blocks: vec![] };
    let e = Estimate::new(&layout);
    assert_eq!(e.net_length(0), 25 * MM);
    assert_eq!(e.score().overflow, 0.0);
    assert_eq!(e.score().changes, 0);
}

#[test]
fn planes_take_a_via_for_each_pin_on_one_layer() {
    let mut pins: Vec<Pin> = (1..6).map(|x| pin(0, pt(x * MM, MM))).collect();
    pins[2].layers = 3;
    let nets = vec![Net { plane: true, ..signal() }];
    let e = Estimate::new(&Layout { outline: square(30 * MM), layers: 2, nets, pins, blocks: vec![] });
    assert_eq!((e.score().changes, e.score().length), (4, 0.0));
    assert_eq!(e.connections(0).count(), 0);
}

#[test]
fn crossed_tracks_are_seen() {
    let ends = [(0, 5, 10), (0, 15, 10), (1, 10, 5), (1, 10, 15)];
    let pins = ends.map(|(n, x, y)| pin(n, pt(x * MM, y * MM))).to_vec();
    let layout = Layout { outline: square(20 * MM), layers: 2, nets: vec![signal(); 2], pins, blocks: vec![] };
    let crossed = Estimate::new(&layout).score();
    assert!((0.5..1.5).contains(&crossed.crossings), "{crossed:?}");
    let mut apart = layout.clone();
    apart.pins[2].at.x = 17 * MM;
    apart.pins[3].at.x = 17 * MM;
    assert_eq!(Estimate::new(&apart).score().crossings, 0.0);
}

#[test]
fn too_many_tracks_overflow() {
    // 40 tracks through a gap that is 2 mm wide.
    let pins = (0..40).flat_map(|n| [2, 38].map(|x| pin(n, pt(x * MM, 20 * MM + n as i32 * 1000))));
    let wall = |a: i32, b: i32| Block { area: Rect { min: pt(19 * MM, a), max: pt(21 * MM, b) }, layers: 3 };
    let blocks = vec![wall(0, 19 * MM), wall(21 * MM, 40 * MM)];
    let mut layout =
        Layout { outline: square(40 * MM), layers: 2, nets: vec![signal(); 40], pins: pins.collect(), blocks };
    for p in &mut layout.pins {
        p.half = (0, 0);
    }
    let e = Estimate::new(&layout);
    let middle = e.grid().at(pt(20 * MM, 20 * MM));
    assert!(e.density(middle.0, middle.1) > 2.0);
    assert!(e.score().overflow > 5.0);
}

#[test]
fn a_move_is_the_same_as_a_new_estimate_and_can_be_undone() {
    let mut dice = Dice(1);
    let mut layout = random(&mut dice);
    let mut e = Estimate::new(&layout);
    for round in 0..300 {
        let before = state(&e);
        let mut tried = layout.clone();
        // Several tries before one answer, some with the same pin twice.
        for _ in 0..1 + round % 3 {
            let moves = [0; 4].map(|_| {
                let pin = dice.upto(400) as u32;
                Move { pin, at: dice.point(52 * MM), half: (MM / 3, MM / 5), layers: 1 + dice.upto(3) as u32 }
            });
            for m in moves {
                let p = &mut tried.pins[m.pin as usize];
                *p = Pin { at: m.at, half: m.half, layers: m.layers, ..*p };
            }
            let mut unique = moves.to_vec();
            unique.reverse();
            unique.sort_by_key(|m| m.pin);
            unique.dedup_by_key(|m| m.pin);
            e.try_move(&unique);
        }
        if round % 2 == 0 {
            e.undo();
            assert_eq!(state(&e), before);
        } else {
            e.keep();
            layout = tried;
            assert_eq!(state(&e), state(&Estimate::new(&layout)));
        }
    }
}
