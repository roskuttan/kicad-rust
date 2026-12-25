//! `warm BOARD PART=WATTS... [around=40] [air=12] [wind=2]`: how warm parts make a board.

use ecad_board::{Board, Layer};
use ecad_heat::{Air, Body, Flow, Source};
use std::time::Instant;

fn main() {
    let mut args = std::env::args().skip(1);
    let path = args.next().expect("a board");
    let board = Board::parse(std::fs::read_to_string(&path).unwrap()).unwrap();
    let mut air = Air::still(25.0);
    let mut parts = Vec::new();
    for a in args {
        let (name, value) = a.split_once('=').expect("PART=WATTS");
        let value: f64 = value.parse().unwrap();
        match name {
            "around" => air.celsius = value,
            "air" => air.flow = Flow::Given(value),
            "wind" => air.flow = Flow::Wind(value),
            _ => {
                let place = board.footprints.iter().position(|f| f.reference() == name);
                let place = place.unwrap_or_else(|| panic!("no part {name}"));
                parts.push(Source::new(place as u32, &board.footprints[place], value));
            }
        }
    }
    let start = Instant::now();
    let body = Body::new(&board).expect("a board with a size");
    let made = start.elapsed();
    let warm = body.warmth(air, &parts, &[]);
    println!(
        "{} x {} cells of {:.2} mm, {} places, made in {made:.0?}, solved in {:.0?}",
        body.across,
        body.down,
        body.cell,
        body.len(),
        start.elapsed() - made
    );
    println!("mean {:.1} °C", warm.mean());
    for layer in [Layer::F_CU, Layer::B_CU] {
        if let Some((at, c)) = warm.warmest(&body, layer) {
            let (x, y) = (f64::from(at.x) * 1e-6, f64::from(at.y) * 1e-6);
            println!("{}: at most {c:.1} °C, at {x:.1}, {y:.1}", layer.name());
        }
    }
    for s in &parts {
        let f = &board.footprints[s.part as usize];
        let below = warm.at(&body, f.transform.translate, f.side).unwrap_or(f64::NAN);
        println!(
            "{:6} {:.2} W: {:.1} °C inside, {below:.1} °C on the board, {:?}",
            f.reference(),
            s.watts,
            warm.parts[&s.part],
            (s.paths.leads, s.paths.bed.as_ref().map(|b| b.0), s.paths.air)
        );
    }
}
