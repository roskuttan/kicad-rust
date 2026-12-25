//! The things of a board with the most sides.
use ecad_autoroute::{solid::Part, task::Task};
use ecad_board::Board;
use ecad_rules::Rules;
use ecad_shape::Places;
fn main() {
    let board = Board::open(std::env::args().nth(1).unwrap().as_ref()).unwrap();
    let mut board = board;
    ecad_autoroute::strip(&mut board).unwrap();
    let places = Places::new(&board);
    let rules = Rules::load(&board, &places);
    let t0 = std::time::Instant::now();
    let task = Task::new(&board, &rules, &places);
    println!("{} things, {} pins, {} classes, bounds {:?}, {:?}", task.things.len(), task.pins.len(), task.classes.len(), task.bounds.size(), t0.elapsed());
    for c in &task.classes { println!("{c:?}"); }
    let sides = |t: &ecad_autoroute::task::Thing| t.solid.parts.iter().map(|p| match p { Part::Filled(o) => o.sides().len(), _ => 1 }).sum::<usize>();
    let mut all: Vec<_> = task.things.iter().map(|t| (sides(t), t.solid.parts.len(), t)).collect();
    all.sort_by_key(|a| std::cmp::Reverse(a.0));
    for (sides, parts, t) in all.iter().take(6) {
        println!("{sides} sides in {parts} parts, layers {:b} net {} size {:?} gaps {:?}", t.layers, t.net, t.solid.bounds.size(), task.gaps[t.gaps as usize]);
    }
}
