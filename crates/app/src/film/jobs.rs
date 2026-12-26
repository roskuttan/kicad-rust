//! The pictures of the jobs that are no tools: what the app does then, as one would see it.

use super::{At, Stage, THIN, TRACK, WIRE, bend, ink, laminate, layer, mix, on_way, pulled, soft};
use crate::app::Command;
use crate::jobs::Does;
use crate::theme::{self, Color};
use ecad_board::Layer;
use ecad_scene::Ink;
use std::f32::consts::{FRAC_PI_2, PI, TAU};

type Draw = fn(&mut Stage);

/// Seconds, words and what draws it.
pub(super) fn film(does: Does) -> Option<(f32, &'static str, Draw)> {
    let command = match does {
        Does::PlaceAll => {
            return Some((3.4, "Every part finds its place. You can move each one after.", place));
        }
        Does::PlaceSome => return Some((3.2, "Only what you selected moves.", place_one)),
        Does::Run(command) => command,
    };
    Some(match command {
        Command::Arrange => {
            (3.4, "Every part finds its place. You can move each one after.", place)
        }
        Command::Whole => (4.6, "Parts, tracks and a last check, one after the other.", whole),
        Command::Update => (3.4, "What is new on the page comes to the board.", update),
        Command::Usual => (3.4, "Each symbol gets the pads that most people take.", usual),
        Command::Keep => (3.8, "This one stays. The others arrange themselves around it.", keep),
        Command::Compare => (4.2, "Several finished boards. You pick one.", compare),
        Command::Route => (3.4, "Every thin line becomes a track.", route),
        Command::Wanted => (
            4.4,
            "Click a pad and say how wide, or on which layer. Routing then follows it.",
            wanted,
        ),
        Command::Pair => (3.6, "Both lines go side by side, with the right gap.", pair),
        Command::Fill => (3.0, "The copper makes room for what has moved.", fill),
        Command::NextLoose => (3.4, "Goes from one gap to the next.", next_loose),
        Command::Loose => (3.6, "The thin lines show what still has to be joined.", loose),
        Command::Check => (3.2, "Each mistake is marked, and says what is wrong.", check),
        Command::Repair => (3.6, "What can be put right by itself is moved a little.", repair),
        Command::Signals => (
            4.4,
            "Clocks that ring, the resistor that calms them, and what is too loud for a radio.",
            signals,
        ),
        Command::Returns => {
            (4.8, "It comes back below the track, or goes around a gap there.", returns)
        }
        Command::What => (3.4, "Point at something and ask why it is like that.", what),
        Command::Space => (4.0, "Turn it with the mouse.", space),
        Command::Live => (4.6, "Press its buttons and see what happens.", live),
        Command::Simulate => (3.6, "The brighter, the hotter.", heat),
        Command::Analyzer => (3.8, "How well an antenna takes its frequency.", analyzer),
        Command::Make => (3.8, "One file for each layer, all in one folder.", make),
        Command::Print => (3.4, "On paper, or as a PDF.", print),
        Command::Variants => (4.2, "One board, once with all parts and once with fewer.", variants),
        Command::Around => (3.8, "The parts that its maker wants beside it.", around),
        Command::Blocks => {
            (4.4, "Select a circuit, keep it as a block, and place it again.", blocks)
        }
        Command::Number => (2.8, "Every part gets a number of its own.", number),
        Command::Tidy => (3.0, "The same circuit, easier to read.", tidy),
        Command::Signal => (3.6, "Lights the way of a signal, through all it passes.", signal),
        Command::MakePart => (4.0, "Drop the PDF, and the pins are read from it.", make_part),
        Command::AddParts => (3.6, "Choose the files, or drop them on the window.", add_parts),
        Command::Packs => (3.8, "A pack holds many parts in one file.", packs),
        _ => return None,
    })
}

/// Paper is white and print is dark, whatever the colours of the window are.
const PAPER: Color = Color::hex(0xF4F1EA);
const PRINT: Color = Color::hex(0x1A1A19);
const BOARD: [At; 2] = [[8.0, 8.0], [128.0, 88.0]];
/// Where the parts of a small board belong, and how they are turned.
const PLACES: [(At, f32); 5] = [
    ([66.0, 46.0], 0.0),
    ([32.0, 24.0], 0.0),
    ([32.0, 68.0], 0.0),
    ([106.0, 30.0], FRAC_PI_2),
    ([100.0, 74.0], 0.0),
];

fn front() -> Color {
    layer(Layer::F_CU)
}

fn good() -> Color {
    ink(Ink::Wire)
}

/// A shape with four corners, filled by lines from one side to the other.
fn area(s: &mut Stage, [a, b, c, d]: [At; 4], color: Color) {
    let long = |p: At, q: At| (p[0] - q[0]).hypot(p[1] - q[1]);
    let n = (long(a, b).max(long(d, c)) / 0.8).ceil().max(1.0);
    for i in 0..=n as usize {
        let t = i as f32 / n;
        s.line(&[mix(a, b, t), mix(d, c, t)], 1.1, color);
    }
}

fn board(s: &mut Stage, [a, b]: [At; 2]) {
    s.field(a, b, 0.0, laminate());
    s.ring(&pulled(a, b), 1.6, layer(Layer::EDGE));
}

/// A chip on a board, with three pads at each side.
fn chip(s: &mut Stage, [x, y]: At) {
    s.ring(&pulled([x - 9.0, y - 11.0], [x + 9.0, y + 11.0]), 1.2, layer(Layer::F_SILK));
    for (side, dy) in [-1.0, 1.0].into_iter().flat_map(|k| [-7.0, 0.0, 7.0].map(|d| (k, d))) {
        let x = x + side * 13.0;
        s.field([x - 3.0, y + dy - 2.0], [x + 3.0, y + dy + 2.0], 0.5, front());
    }
}

/// The first one is a chip, the others have two pads.
fn put(s: &mut Stage, i: usize, p: At) {
    match i {
        0 => chip(s, p),
        _ => _ = s.part(p, PLACES[i].1, false),
    }
}

/// The connections of that board.
fn nets() -> [Vec<At>; 5] {
    [
        [[42.0, 24.0], [48.0, 24.0], [53.0, 39.0]].into(),
        [[42.0, 68.0], [48.0, 60.0], [53.0, 53.0]].into(),
        [[79.0, 39.0], [94.0, 39.0], [106.0, 40.0]].into(),
        [[79.0, 53.0], [84.0, 58.0], [90.0, 74.0]].into(),
        [[22.0, 24.0], [22.0, 68.0]].into(),
    ]
}

/// The beginning of a line, as long as this part of it.
fn begun(points: &[At], part: f32) -> Vec<At> {
    let long = |p: &[At]| (p[1][0] - p[0][0]).hypot(p[1][1] - p[0][1]);
    let mut left = points.windows(2).map(long).sum::<f32>() * part.clamp(0.0, 1.0);
    let mut out = vec![points[0]];
    for pair in points.windows(2) {
        let own = long(pair);
        if own >= left {
            out.push(mix(pair[0], pair[1], if own > 0.0 { left / own } else { 0.0 }));
            break;
        }
        out.push(pair[1]);
        left -= own;
    }
    out
}

/// A green sign that all is well.
fn tick(s: &mut Stage, [x, y]: At, near: f32) {
    if near > 0.0 {
        s.dot([x, y], 11.0 * near, good().mix(Color::hex(0), 0.25));
        let points = [[x - 5.0, y], [x - 1.5, y + 4.0], [x + 5.0, y - 4.5]];
        s.line(&begun(&points, near), 2.2, PAPER);
    }
}

/// An arrow to the right.
fn arrow(s: &mut Stage, [x, y]: At, near: f32) {
    let c = theme::QUIET.fade(near);
    s.line(&[[x - 8.0, y], [x + 8.0, y]], 1.6, c);
    s.line(&[[x + 3.0, y - 5.0], [x + 8.0, y], [x + 3.0, y + 5.0]], 1.6, c);
}

/// Something that is said, on a sheet of its own.
fn note(s: &mut Stage, a: At, b: At, near: f32) {
    s.field(a, b, 2.0, theme::PANEL.fade(near));
    s.ring(&pulled(a, b), 0.8, theme::CONTROL.fade(near));
}

/// A sheet of paper with a folded corner.
fn sheet(s: &mut Stage, [x, y]: At, [w, h]: At, name: &str) {
    s.field([x, y], [x + w, y + h], 1.5, PAPER);
    s.ring(&pulled([x, y], [x + w, y + h]), 0.8, PRINT.fade(0.6));
    s.field([x + w - 7.0, y], [x + w, y + 7.0], 0.0, PRINT.fade(0.4));
    if !name.is_empty() {
        s.words([x + 4.0, y + h - 8.0], name, 9.0, PRINT);
    }
}

/// How the parts come from their heap beside the board, the chip first.
fn arrives(s: &Stage, i: usize) -> At {
    let from = [146.0, 20.0 + 14.0 * i as f32];
    mix(from, PLACES[i].0, s.since(0.3 + 0.4 * i as f32, 0.7))
}

fn place(s: &mut Stage) {
    board(s, BOARD);
    let done = s.since(2.7, 0.3);
    for net in nets() {
        s.line(&[net[0], net[net.len() - 1]], THIN, theme::QUIET.fade(done));
    }
    for i in 0..PLACES.len() {
        let p = arrives(s, i);
        put(s, i, p);
    }
}

fn place_one(s: &mut Stage) {
    board(s, BOARD);
    let (far, to) = ([106.0, 72.0], PLACES[1].0);
    let p = mix(far, to, s.since(1.7, 0.8));
    if s.t > 0.8 && s.t < 2.7 {
        s.dot(p, 17.0, theme::TEXT.fade(0.18));
    }
    s.line(&[[p[0] + 10.0, p[1]], [53.0, 39.0]], THIN, theme::QUIET);
    for i in [0, 2, 3] {
        put(s, i, PLACES[i].0);
    }
    put(s, 1, p);
    s.hand(&[(0.1, [66.0, 82.0]), (0.7, far)], &[0.8]);
}

fn whole(s: &mut Stage) {
    board(s, BOARD);
    for (i, net) in nets().iter().enumerate() {
        let part = s.since(2.5 + 0.22 * i as f32, 0.4);
        if part > 0.0 {
            s.line(&begun(net, part), 2.6, front());
        }
    }
    for i in 0..PLACES.len() {
        let from = [146.0, 20.0 + 14.0 * i as f32];
        let p = mix(from, PLACES[i].0, s.since(0.2 + 0.3 * i as f32, 0.6));
        put(s, i, p);
    }
    let near = s.since(4.0, 0.4);
    tick(s, [114.0, 54.0], near);
}

fn update(s: &mut Stage) {
    s.line(&[[68.0, 8.0], [68.0, 88.0]], 0.8, theme::CONTROL);
    board(s, [[76.0, 14.0], [130.0, 82.0]]);
    s.part([32.0, 28.0], 0.0, true);
    s.part([104.0, 30.0], 0.0, false);
    if s.t > 0.8 {
        let green = good();
        s.line(&[[50.0, 28.0], [56.0, 28.0], [56.0, 66.0], [50.0, 66.0]], WIRE + 0.4, green);
        s.part([32.0, 66.0], 0.0, true);
    }
    let gone = s.since(1.7, 0.9);
    if gone > 0.0 {
        s.part(mix([32.0, 66.0], [104.0, 62.0], gone), 0.0, false);
    }
    let near = s.since(2.7, 0.3);
    s.line(&[[114.0, 30.0], [114.0, 62.0]], THIN, theme::QUIET.fade(near));
    s.key([34.0, 48.0], "F8", 1.5);
}

fn usual(s: &mut Stage) {
    for (i, y) in [24.0, 70.0].into_iter().enumerate() {
        let from = 0.5 + 1.1 * i as f32;
        s.part([30.0, y], 0.0, true);
        let near = s.since(from, 0.3);
        arrow(s, [68.0, y], near);
        if s.t > from + 0.4 {
            s.part([104.0, y], 0.0, false);
            let name = ["0603", "0805"][i];
            s.words([92.0, y + 15.0], name, 9.0, theme::QUIET);
        }
    }
}

fn keep(s: &mut Stage) {
    board(s, BOARD);
    let own = [30.0, 68.0];
    let gone = s.since(1.9, 1.0);
    let others = [
        (0, [36.0, 34.0], [76.0, 40.0]),
        (1, [62.0, 72.0], [36.0, 26.0]),
        (3, [82.0, 34.0], PLACES[3].0),
    ];
    for (i, from, to) in others {
        put(s, i, mix(from, to, gone));
    }
    put(s, 2, own);
    if s.t > 1.3 {
        s.ring(&pulled([15.0, 57.0], [45.0, 79.0]), 1.4, theme::TEXT);
        // A lock.
        s.arc([45.0, 55.5], 3.0, PI, TAU, 1.4, theme::TEXT);
        s.field([40.5, 55.5], [49.5, 62.0], 1.0, theme::TEXT);
    }
    s.key([98.0, 74.0], "Shift K", 1.2);
    s.hand(&[(0.1, [70.0, 86.0]), (0.7, own)], &[0.8]);
}

fn compare(s: &mut Stage) {
    let sizes = [[26.0, 30.0], [36.0, 40.0], [38.0, 54.0]];
    let picked = s.t > 3.0;
    for (i, [w, h]) in sizes.into_iter().enumerate() {
        let near = s.since(0.3 + 0.6 * i as f32, 0.4);
        if near <= 0.0 {
            continue;
        }
        let x = [21.0, 65.0, 112.0][i];
        let (a, b) = ([x - w / 2.0, 42.0 - h / 2.0], [x + w / 2.0, 42.0 + h / 2.0]);
        if picked && i == 0 {
            s.field([a[0] - 4.0, a[1] - 4.0], [b[0] + 4.0, b[1] + 4.0], 2.0, theme::TEXT.fade(0.3));
        }
        board(s, [a, b]);
        s.field([x - 6.0, 36.0], [x + 6.0, 48.0], 1.0, theme::CONTROL);
        for d in [-1.0, 1.0] {
            let y = 42.0 + d * (h / 2.0 - 5.0);
            s.field([x - 7.0, y - 1.5], [x - 3.0, y + 1.5], 0.0, front());
            s.field([x + 3.0, y - 1.5], [x + 7.0, y + 1.5], 0.0, front());
        }
        let color = if picked && i == 0 { theme::TEXT } else { theme::QUIET };
        s.words([x - 14.0, 82.0], ["Small", "Cheap", " Cool"][i], 10.0, color);
    }
    s.hand(&[(2.0, [96.0, 90.0]), (2.8, [21.0, 42.0])], &[3.0]);
}

fn route(s: &mut Stage) {
    board(s, BOARD);
    for (i, net) in nets().iter().enumerate() {
        let part = s.since(0.6 + 0.45 * i as f32, 0.6);
        if part < 1.0 {
            s.line(&[net[0], net[net.len() - 1]], THIN, theme::QUIET);
        }
        if part > 0.0 {
            s.line(&begun(net, part), 2.6, front());
        }
    }
    for (i, p) in PLACES.iter().enumerate() {
        put(s, i, p.0);
    }
}

fn wanted(s: &mut Stage) {
    let (a, b) = ([20.0, 14.0], [116.0, 36.0]);
    let grown = s.since(3.1, 0.9);
    if grown < 1.0 {
        s.line(&[a, b], THIN, if s.t > 0.8 { theme::TEXT } else { theme::QUIET });
    }
    if grown > 0.0 {
        s.line(&begun(&bend(a, b), grown), 7.0, front());
    }
    s.pad(a, front());
    s.pad(b, front());
    if s.t > 1.0 {
        s.words([16.0, 77.0], "Width", 11.0, theme::QUIET);
        s.typing([52.0, 68.0], 62.0, "1.5 mm", 1.6);
    }
    s.key([100.0, 57.0], "Enter", 2.6);
    s.hand(&[(0.1, [70.0, 60.0]), (0.7, a)], &[0.8]);
}

fn pair(s: &mut Stage) {
    let way = [(0.1, [60.0, 84.0]), (0.7, [18.0, 30.0]), (0.9, [18.0, 30.0]), (2.6, [118.0, 66.0])];
    let hand = on_way(&way, s.t);
    for d in [-6.0, 6.0] {
        s.pad([18.0, 30.0 + d], front());
        s.pad([118.0, 66.0 + d], front());
    }
    if s.t > 0.8 {
        // Together after the pads, and apart again before the others.
        let x = hand[0];
        let down = |x: f32| (30.0 + (x - 52.0).clamp(0.0, 36.0)).min(66.0);
        for d in [-1.0, 1.0] {
            let near = 3.4 * d;
            let mut points: Vec<At> =
                vec![[18.0, 30.0 + 6.0 * d], [22.0, 30.0 + 6.0 * d], [25.0, 30.0 + near]];
            // A line that goes down is shifted along, so that the gap stays.
            let shift = -1.4 * d;
            points.extend([[52.0 + shift, 30.0 + near], [88.0 + shift, 66.0 + near]]);
            points.retain(|p| p[0] < x);
            if s.t > 2.6 {
                points.extend([
                    [111.0, 66.0 + near],
                    [114.0, 66.0 + 6.0 * d],
                    [118.0, 66.0 + 6.0 * d],
                ]);
            } else {
                points.push([x, down(x - shift) + near]);
            }
            s.line(&points, 2.6, front());
        }
    }
    s.hand(&way, &[0.8, 2.6]);
}

fn fill(s: &mut Stage) {
    let new = s.since(1.4, 0.4);
    let (old_y, y) = (32.0, 62.0);
    let copper = front().mix(theme::GROUND, 0.45);
    s.field(BOARD[0], BOARD[1], 0.0, copper);
    // The gap is still where the track was.
    for (y, near) in [(old_y, 1.0 - new), (y, new)] {
        s.field([20.0, y - 6.5], [116.0, y + 6.5], 6.0, copper.mix(theme::GROUND, near));
    }
    s.line(&[[28.0, y], [108.0, y]], TRACK, front().mix(theme::TEXT, 0.25));
    s.pad([28.0, y], front().mix(theme::TEXT, 0.25));
    s.pad([108.0, y], front().mix(theme::TEXT, 0.25));
    s.ring(&pulled(BOARD[0], BOARD[1]), 1.6, layer(Layer::EDGE));
}

fn next_loose(s: &mut Stage) {
    board(s, BOARD);
    let all = nets();
    let open = [0, 3];
    for (i, net) in all.iter().enumerate() {
        match open.contains(&i) {
            true => s.line(&[net[0], net[net.len() - 1]], THIN + 0.3, theme::TEXT),
            false => s.line(net, 2.6, front()),
        }
    }
    for (i, p) in PLACES.iter().enumerate() {
        put(s, i, p.0);
    }
    let middle = |i: usize| mix(all[i][0], all[i][all[i].len() - 1], 0.5);
    let at = mix(middle(0), middle(3), s.since(1.9, 0.5));
    let near = s.since(0.5, 0.4);
    if near > 0.0 {
        s.arc(at, 16.0 + 20.0 * (1.0 - near), 0.0, TAU, 1.8, theme::WARNING.fade(near));
    }
}

fn loose(s: &mut Stage) {
    board(s, BOARD);
    let near = 1.0 - s.since(0.9, 0.2) + s.since(2.5, 0.2);
    for net in nets() {
        s.line(&[net[0], net[net.len() - 1]], THIN, theme::TEXT.fade(near));
    }
    for (i, p) in PLACES.iter().enumerate() {
        put(s, i, p.0);
    }
}

/// Two tracks, the lower one bent to go around the upper one's via by so much.
fn close_tracks(s: &mut Stage, apart: f32) {
    let c = front();
    s.line(&[[-4.0, 30.0], [66.0, 30.0]], TRACK, c);
    s.dot([66.0, 30.0], 8.0, c);
    s.dot([66.0, 30.0], 3.4, theme::GROUND);
    let y = 46.0;
    let (d, long) = (apart, apart.abs());
    s.line(
        &[[-4.0, y], [44.0 - long, y], [44.0, y + d], [88.0, y + d], [88.0 + long, y], [140.0, y]],
        TRACK,
        c,
    );
}

fn check(s: &mut Stage) {
    close_tracks(s, -4.0);
    let near = s.since(0.8, 0.4);
    if near > 0.0 {
        s.arc([66.0, 39.0], 13.0 + 26.0 * (1.0 - near), 0.0, TAU, 2.0, theme::ERROR.fade(near));
    }
    if s.t > 1.5 {
        note(s, [22.0, 64.0], [114.0, 86.0], 1.0);
        s.field([22.0, 64.0], [24.5, 86.0], 0.0, theme::ERROR);
        s.words([31.0, 75.0], "Too close: 0.1 mm", 10.0, theme::TEXT);
    }
}

fn repair(s: &mut Stage) {
    let gone = s.since(1.3, 0.7);
    close_tracks(s, -4.0 + 14.0 * gone);
    if s.t < 1.5 {
        s.arc([66.0, 39.0], 13.0, 0.0, TAU, 2.0, theme::ERROR);
    }
    let near = s.since(2.4, 0.4);
    tick(s, [66.0, 78.0], near);
}

fn signals(s: &mut Stage) {
    // An edge that rings, and the same one with a resistor.
    let edge = |x: f32, calm: bool| {
        let t = x / 100.0;
        let off = if calm { (-14.0 * t).exp() } else { (-5.0 * t).exp() * (36.0 * t).cos() };
        44.0 - 22.0 * (1.0 - off)
    };
    s.line(&[[12.0, 22.0], [126.0, 22.0]], 0.7, theme::CONTROL);
    let drawn = |to: f32, calm: bool| -> Vec<At> {
        let n = (to * 76.0) as usize;
        (0..=n).map(|i| [16.0 + 1.4 * i as f32, edge(1.4 * i as f32, calm)]).collect()
    };
    let (first, second) = (s.since(0.3, 1.0), s.since(1.6, 0.8));
    if second > 0.0 {
        s.line(&drawn(second, true), 1.6, good());
    }
    if first > 0.0 {
        s.line(&drawn(first, false), 1.6, theme::TEXT);
    }
    // Its overtones against the limit.
    s.line(&[[12.0, 64.0], [70.0, 64.0], [70.0, 58.0], [126.0, 58.0]], 1.4, theme::ERROR);
    s.line(&[[12.0, 88.0], [126.0, 88.0]], 0.7, theme::CONTROL);
    let grown = s.since(2.6, 0.7);
    for (i, h) in [20.0, 28.0, 17.0, 21.0, 12.0, 15.0, 8.0, 10.0].into_iter().enumerate() {
        if grown <= 0.0 {
            break;
        }
        let x = 20.0 + 14.0 * i as f32;
        let color = if i == 1 && s.t > 3.3 { theme::ERROR } else { theme::TEXT };
        s.line(&[[x, 88.0], [x, 88.0 - h * grown]], 1.8, color);
    }
}

/// The place that a part of a way is behind of.
fn along(way: &[At], part: f32) -> At {
    let far = |w: &[At]| (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]);
    let mut left = part * way.windows(2).map(far).sum::<f32>();
    for w in way.windows(2) {
        let l = far(w);
        if left <= l {
            return mix(w[0], w[1], left / l.max(1e-6));
        }
        left -= l;
    }
    way[way.len() - 1]
}

/// A current and its way back, first around a gap in the ground, then without one.
fn returns(s: &mut Stage) {
    let is_whole = s.t > 2.6;
    let ground = layer(Layer::B_CU);
    s.field([10.0, 10.0], [130.0, 92.0], 3.0, ground.fade(0.28));
    if !is_whole {
        s.field([66.0, 10.0], [74.0, 70.0], 0.0, theme::GROUND);
    }
    let (a, b) = ([22.0, 30.0], [118.0, 30.0]);
    let around = [b, [82.0, 34.0], [78.0, 72.0], [70.0, 79.0], [62.0, 72.0], [58.0, 34.0], a];
    let back: &[At] = if is_whole { &[b, a] } else { &around };
    s.line(back, 9.0, ground.fade(0.45));
    s.line(&[a, b], 3.0, front());
    s.pad(a, front());
    s.pad(b, front());
    for i in 0..9 {
        let part = (s.t / 2.4 + i as f32 / 9.0).fract();
        if i % 2 == 0 {
            s.dot(along(&[a, b], part), 1.9, theme::TEXT);
        }
        let mut p = along(back, part);
        p[1] += if is_whole { 7.0 } else { 0.0 };
        s.dot(p, 1.7, ground.mix(theme::TEXT, 0.45));
    }
}

fn what(s: &mut Stage) {
    let (a, b) = ([18.0, 20.0], [118.0, 44.0]);
    s.line(&bend(a, b), 6.0, front());
    s.pad(a, front());
    s.pad(b, front());
    let near = s.since(1.5, 0.3);
    if near > 0.0 {
        note(s, [20.0, 58.0], [122.0, 90.0], near);
        s.words([26.0, 67.0], "1.5 mm wide, as it", 10.0, theme::TEXT.fade(near));
        s.words([26.0, 80.0], "carries 2 A", 10.0, theme::TEXT.fade(near));
    }
    s.key([98.0, 22.0], "?", 1.2);
    s.hand(&[(0.1, [70.0, 86.0]), (0.8, [62.0, 20.0])], &[]);
}

fn space(s: &mut Stage) {
    // Once around by half a turn, seen from above at a slant.
    let turn = -0.5 + 2.6 * soft((s.t - 0.6) / 2.8);
    let (sin, cos) = turn.sin_cos();
    let see = |[x, y, z]: [f32; 3]| {
        let (u, v) = (x * cos - y * sin, x * sin + y * cos);
        [68.0 + u, 52.0 + 0.55 * v - 0.84 * z]
    };
    let slab = |s: &mut Stage, m: At, [w, d]: At, [low, high]: At, top: Color, side: Color| {
        let ring = [[-w, -d], [w, -d], [w, d], [-w, d]].map(|c| [m[0] + c[0], m[1] + c[1]]);
        for i in 0..4 {
            let (p, q) = (ring[i], ring[(i + 1) % 4]);
            // Only the sides that look to the front.
            let out = [(p[0] + q[0]) / 2.0 - m[0], (p[1] + q[1]) / 2.0 - m[1]];
            if out[0] * sin + out[1] * cos > 0.0 {
                let wall =
                    [[p[0], p[1], high], [q[0], q[1], high], [q[0], q[1], low], [p[0], p[1], low]];
                area(s, wall.map(see), side);
            }
        }
        area(s, ring.map(|c| see([c[0], c[1], high])), top);
    };
    let (green, dark) = (Color::hex(0x1F6B4A), Color::hex(0x8A7A4A));
    slab(s, [0.0, 0.0], [46.0, 30.0], [0.0, 3.0], green, dark);
    let mut parts = [
        ([-8.0, 2.0], [13.0, 13.0], 6.0, 0x2B2B2E),
        ([28.0, -14.0], [7.0, 5.0], 9.0, 0xC8C8C8),
        ([-34.0, 16.0], [5.0, 3.5], 4.0, 0xB08A55),
        ([28.0, 16.0], [5.0, 3.5], 4.0, 0xB08A55),
    ];
    // Those behind come first.
    let far = |m: &At| m[0] * sin + m[1] * cos;
    parts.sort_by(|a, b| far(&a.0).total_cmp(&far(&b.0)));
    for (m, half, high, color) in parts {
        let top = Color::hex(color);
        slab(s, m, half, [3.0, 3.0 + high], top, top.mix(Color::hex(0), 0.35));
    }
    s.hand(
        &[(0.1, [116.0, 92.0]), (0.5, [104.0, 82.0]), (0.7, [104.0, 82.0]), (3.4, [36.0, 84.0])],
        &[0.6],
    );
}

fn live(s: &mut Stage) {
    board(s, BOARD);
    let (button, light) = ([36.0, 54.0], [100.0, 40.0]);
    let is_down = (1.0..2.2).contains(&s.t) || s.t > 3.2;
    let lit = if is_down { 1.0 } else { 0.0 };
    s.line(&[[46.0, 54.0], [74.0, 54.0], [88.0, 40.0]], 2.6, front());
    // What flows.
    if is_down {
        for i in 0..5 {
            let part = (s.t * 0.7 + 0.2 * i as f32).fract();
            let way = [[46.0, 54.0], [74.0, 54.0], [88.0, 40.0]];
            let p = begun(&way, part);
            s.dot(p[p.len() - 1], 1.8, theme::TEXT);
        }
    }
    s.field(
        [button[0] - 10.0, button[1] - 10.0],
        [button[0] + 10.0, button[1] + 10.0],
        1.5,
        theme::QUIET,
    );
    s.dot(button, if is_down { 5.2 } else { 6.5 }, Color::hex(0x202024));
    for i in (1..=6).rev() {
        s.dot(light, 5.0 + 3.6 * i as f32, Color::hex(0x5DFF7A).fade(0.09 * lit));
    }
    let own = Color::hex(0x2F6B3B).mix(Color::hex(0xB8FFC4), lit);
    s.field([light[0] - 8.0, light[1] - 5.0], [light[0] + 8.0, light[1] + 5.0], 1.0, own);
    s.words([88.0, 74.0], if is_down { "3.3 V" } else { "0 V" }, 11.0, theme::TEXT);
    s.hand(&[(0.1, [70.0, 84.0]), (0.8, button)], &[1.0, 3.2]);
}

fn heat(s: &mut Stage) {
    board(s, BOARD);
    let warm = s.since(0.4, 2.0);
    let (hot, mild) = (Color::hex(0xFFD35A), Color::hex(0xD0402A));
    for i in (1..=14).rev() {
        let far = i as f32 / 14.0;
        s.dot(PLACES[0].0, 34.0 * far * (0.4 + 0.6 * warm), hot.mix(mild, far).fade(0.13 * warm));
    }
    for (i, p) in PLACES.iter().enumerate() {
        put(s, i, p.0);
    }
    let degrees = 25.0 + 43.0 * warm;
    s.words([52.0, 78.0], &format!("{degrees:.0} °C"), 11.0, theme::TEXT);
}

fn analyzer(s: &mut Stage) {
    // The antenna, and waves that leave it.
    let mut points = vec![[14.0, 84.0], [14.0, 24.0]];
    for i in 0..3 {
        let x = 14.0 + 10.0 * i as f32;
        points.extend([[x, 20.0], [x + 5.0, 20.0], [x + 5.0, 40.0], [x + 10.0, 40.0]]);
    }
    s.line(&points, 2.6, front());
    // What comes back is least where it fits.
    let (left, low) = (58.0, 82.0);
    s.line(&[[left, 14.0], [left, low], [130.0, low]], 0.8, theme::CONTROL);
    let fits = s.since(2.0, 0.9);
    let curve = |deep: f32, at: f32| -> Vec<At> {
        let y = |x: f32| 22.0 + deep / (1.0 + ((x - at) / 7.0).powi(2));
        (0..=66).map(|i| [left + 3.0 + i as f32, y(left + 3.0 + i as f32)]).collect()
    };
    s.field([91.0, 14.0], [101.0, low], 0.0, theme::QUIET.fade(0.3));
    let part = s.since(0.3, 1.2);
    if part > 0.0 {
        let all = curve(18.0 + 36.0 * fits, 112.0 - 16.0 * fits);
        let n = ((all.len() as f32 * part) as usize).max(2);
        s.line(&all[..n], 1.8, theme::TEXT.mix(good(), fits));
    }
    s.words([82.0, 90.0], "2.4 GHz", 8.0, theme::QUIET);
}

fn make(s: &mut Stage) {
    let apart = s.since(0.5, 0.9);
    let gone = s.since(2.2, 0.8);
    let colors = [front(), layer(Layer::F_MASK), layer(Layer::F_SILK), layer(Layer::EDGE)];
    // A folder at the right, with the sheets on their way into it.
    let folder = [104.0, 52.0];
    let c = theme::QUIET;
    s.field([84.0, 36.0], [100.0, 44.0], 1.5, c);
    s.field([84.0, 40.0], [128.0, 74.0], 1.5, c);
    for (i, color) in colors.into_iter().enumerate() {
        let i = i as f32;
        let own = [38.0 + (i - 1.5) * 3.0 * apart, 50.0 + (i - 1.5) * 13.0 * apart];
        let [x, y] = mix(own, folder, gone);
        let k = 1.0 - 0.6 * gone;
        let form = [[-18.0, 8.0], [6.0, -8.0], [26.0, -2.0], [2.0, 14.0]];
        let form = form.map(|p| [x + p[0] * k, y + p[1] * k]);
        area(s, form, color.mix(theme::GROUND, 0.25));
        s.ring(&form, 0.8, theme::GROUND);
    }
    s.field([84.0, 50.0], [128.0, 74.0], 1.5, c.mix(theme::TEXT, 0.3));
    let near = s.since(3.1, 0.4);
    tick(s, [118.0, 78.0], near);
}

fn print(s: &mut Stage) {
    let out = 46.0 * s.since(0.6, 1.8);
    // The paper comes from below the machine, so what is still inside is covered by it.
    let y = 40.0 + out - 46.0;
    s.field([42.0, y], [94.0, y + 46.0], 0.0, PAPER);
    let dark = PRINT;
    s.ring(&pulled([42.0, y], [94.0, y + 46.0]), 0.8, dark.fade(0.6));
    s.ring(&pulled([48.0, y + 8.0], [64.0, y + 22.0]), 1.2, dark);
    s.line(&[[64.0, y + 15.0], [82.0, y + 15.0], [82.0, y + 34.0], [54.0, y + 34.0]], 1.2, dark);
    s.dot([82.0, y + 24.0], 3.0, dark);
    s.field([0.0, 0.0], [136.0, 40.0], 0.0, theme::GROUND);
    s.field([26.0, 16.0], [110.0, 42.0], 3.0, theme::QUIET);
    s.field([36.0, 36.0], [100.0, 40.0], 1.0, theme::GROUND);
    s.dot([100.0, 25.0], 2.4, good());
}

fn variants(s: &mut Stage) {
    board(s, [[8.0, 8.0], [128.0, 70.0]]);
    let few = s.since(1.4, 0.4) - s.since(3.2, 0.4);
    chip(s, [44.0, 38.0]);
    for (i, p) in [[84.0, 24.0], [84.0, 52.0], [112.0, 38.0]].into_iter().enumerate() {
        s.part(p, if i == 2 { FRAC_PI_2 } else { 0.0 }, false);
        // Where nothing is fitted, only the empty pads are left.
        if i > 0 && few < 1.0 {
            let c = Color::hex(0xB08A55).fade(1.0 - few);
            let [w, h] = if i == 2 { [4.0, 11.0] } else { [11.0, 4.0] };
            s.field([p[0] - w, p[1] - h], [p[0] + w, p[1] + h], 1.0, c);
        } else if i == 0 {
            s.field(
                [p[0] - 11.0, p[1] - 4.0],
                [p[0] + 11.0, p[1] + 4.0],
                1.0,
                Color::hex(0xB08A55),
            );
        }
    }
    let is_few = few > 0.5;
    for (name, x, is_on) in [("Full", 30.0, !is_few), ("Lite", 78.0, is_few)] {
        if is_on {
            note(s, [x - 6.0, 75.0], [x + 34.0, 91.0], 1.0);
        }
        s.words([x + 4.0, 83.0], name, 11.0, if is_on { theme::TEXT } else { theme::QUIET });
    }
}

fn around(s: &mut Stage) {
    s.chip([46.0, 26.0], [90.0, 74.0]);
    s.pin([106.0, 38.0], -16.0);
    s.pin([30.0, 62.0], 16.0);
    s.words([70.0, 38.0], "VCC", 9.0, ink(Ink::PinName));
    s.words([50.0, 62.0], "RST", 9.0, ink(Ink::PinName));
    let (green, body) = (good(), ink(Ink::Body));
    let near = s.since(0.9, 0.5);
    if near > 0.0 {
        // A capacitor from the supply to ground.
        let c = body.fade(near);
        s.line(&[[106.0, 38.0], [120.0, 38.0], [120.0, 50.0]], WIRE + 0.4, green.fade(near));
        s.line(&[[120.0, 24.0], [120.0, 38.0]], WIRE + 0.4, green.fade(near));
        s.line(&[[113.0, 50.0], [127.0, 50.0]], 2.0, c);
        s.line(&[[113.0, 54.0], [127.0, 54.0]], 2.0, c);
        if near >= 1.0 {
            s.line(&[[120.0, 54.0], [120.0, 60.0]], WIRE, body);
            s.ground([120.0, 60.0]);
        }
        s.words([108.0, 18.0], "3V3", 9.0, ink(Ink::LocalLabel).fade(near));
    }
    if s.t > 2.1 {
        // A resistor that keeps the other pin up.
        s.part([18.0, 34.0], FRAC_PI_2, true);
        s.line(&[[30.0, 62.0], [18.0, 62.0], [18.0, 52.0]], WIRE + 0.4, green);
        s.words([10.0, 10.0], "3V3", 9.0, ink(Ink::LocalLabel));
    }
}

/// Two parts that belong together.
fn circuit(s: &mut Stage, [x, y]: At) {
    s.part([x + 20.0, y + 10.0], 0.0, true);
    s.line(&[[x + 38.0, y + 10.0], [x + 46.0, y + 10.0], [x + 46.0, y + 16.0]], WIRE + 0.4, good());
    s.ground([x + 46.0, y + 16.0]);
}

fn blocks(s: &mut Stage) {
    let (a, b) = ([6.0, 8.0], [64.0, 48.0]);
    let way = [(0.1, [50.0, 80.0]), (0.6, a), (0.8, a), (1.5, b), (2.1, b), (3.2, [104.0, 74.0])];
    circuit(s, [8.0, 14.0]);
    if (0.7..2.0).contains(&s.t) {
        let hand = on_way(&way, s.t);
        s.field(a, hand, 0.0, theme::TEXT.fade(0.08));
        s.ring(&pulled(a, hand), 1.0, theme::TEXT);
    }
    if s.t > 2.1 {
        let [x, y] = on_way(&way, s.t);
        circuit(s, [x - 32.0, y - 20.0]);
    }
    s.hand(&way, &[0.7, 1.5, 3.3]);
}

fn number(s: &mut Stage) {
    for (i, (p, name)) in
        [([34.0, 30.0], "R1"), ([98.0, 30.0], "R2"), ([34.0, 72.0], "R3"), ([98.0, 72.0], "R4")]
            .into_iter()
            .enumerate()
    {
        s.part(p, 0.0, true);
        let from = 0.7 + 0.4 * i as f32;
        let (words, color) = match s.t > from {
            true => (name, ink(Ink::Reference).mix(theme::TEXT, 1.0 - s.since(from, 0.6))),
            false => ("R?", theme::QUIET),
        };
        s.words([p[0] - 7.0, p[1] - 13.0], words, 12.0, color);
    }
}

fn tidy(s: &mut Stage) {
    let gone = s.since(0.9, 1.1);
    let crooked = [([24.0, 60.0], 0.0), ([76.0, 22.0], 0.0), ([112.0, 78.0], 0.0)];
    let straight = [([26.0, 48.0], 0.0), ([68.0, 48.0], 0.0), ([110.0, 48.0], 0.0)];
    let ends: Vec<[At; 2]> = (0..3)
        .map(|i| s.part(mix(crooked[i].0, straight[i].0, gone), crooked[i].1, true))
        .collect();
    for i in 0..2 {
        let (a, b) = (ends[i][1], ends[i + 1][0]);
        let x = (a[0] + b[0]) / 2.0;
        s.line(&[a, [x, a[1]], [x, b[1]], b], WIRE + 0.4, good());
    }
}

fn signal(s: &mut Stage) {
    let way: [At; 6] =
        [[8.0, 26.0], [40.0, 26.0], [76.0, 26.0], [100.0, 26.0], [100.0, 70.0], [68.0, 70.0]];
    let green = good();
    s.line(&[way[0], way[1]], WIRE + 0.4, green);
    s.line(&way[2..], WIRE + 0.4, green);
    s.line(&[[8.0, 48.0], [128.0, 48.0]], WIRE + 0.4, green.mix(theme::GROUND, 0.5));
    let part = s.since(0.9, 2.0);
    if s.t > 0.9 {
        let lit = begun(&way, part);
        s.line(&lit, 3.0, theme::TEXT.fade(0.85));
        s.dot(lit[lit.len() - 1], 3.4, theme::TEXT);
    }
    s.part([58.0, 26.0], 0.0, true);
    s.chip([24.0, 58.0], [52.0, 84.0]);
    s.pin([68.0, 70.0], -16.0);
    s.hand(&[(0.1, [40.0, 88.0]), (0.7, [20.0, 26.0])], &[0.8]);
}

fn make_part(s: &mut Stage) {
    let way = [(0.2, [120.0, 86.0]), (1.2, [36.0, 44.0])];
    let [x, y] = on_way(&way, s.t);
    let read = s.since(1.6, 1.2);
    let (x, y) = (x - 22.0, y - 30.0);
    sheet(s, [x, y], [44.0, 58.0], "PDF");
    for i in 0..5 {
        let y = y + 12.0 + 6.0 * i as f32;
        s.line(&[[x + 6.0, y], [x + 34.0, y]], 1.4, PRINT.fade(0.5));
    }
    if (0.01..1.0).contains(&read) {
        let y = y + 6.0 + 34.0 * read;
        s.line(&[[x, y], [x + 44.0, y]], 1.6, good());
    }
    let near = s.since(2.0, 0.4);
    if near > 0.0 {
        s.chip([90.0, 20.0], [118.0, 72.0]);
        for i in 0..4 {
            if read > 0.2 * i as f32 + 0.3 {
                let y = 28.0 + 12.0 * i as f32;
                s.pin([80.0, y], 10.0);
                s.pin([128.0, y], -10.0);
            }
        }
    }
    if s.t < 1.5 {
        s.hand(&way, &[1.2]);
    }
}

fn add_parts(s: &mut Stage) {
    let way = [(0.2, [126.0, 90.0]), (1.3, [68.0, 48.0])];
    if s.t < 1.5 {
        s.ring(&pulled([5.0, 5.0], [131.0, 91.0]), 1.4, theme::TEXT.fade(s.since(0.5, 0.3)));
        let [x, y] = on_way(&way, s.t);
        sheet(s, [x - 16.0, y - 20.0], [32.0, 40.0], "ZIP");
        s.hand(&way, &[1.3]);
        return;
    }
    // Its symbol, and what goes on the board.
    let gone = s.since(1.6, 0.7);
    let p = mix([68.0, 48.0], [38.0, 46.0], gone);
    s.chip([p[0] - 14.0, p[1] - 20.0], [p[0] + 14.0, p[1] + 20.0]);
    for y in [-10.0, 0.0, 10.0] {
        s.pin([p[0] - 26.0, p[1] + y], 12.0);
        s.pin([p[0] + 26.0, p[1] + y], -12.0);
    }
    if gone > 0.3 {
        chip(s, mix([68.0, 48.0], [102.0, 46.0], gone));
    }
    let near = s.since(2.7, 0.4);
    tick(s, [70.0, 82.0], near);
}

fn packs(s: &mut Stage) {
    let open = s.since(0.7, 0.5);
    for i in 0..8usize {
        let from = 1.1 + 0.2 * i as f32;
        let gone = s.since(from, 0.7);
        let to = [24.0 + 30.0 * (i % 4) as f32, 14.0 + 20.0 * (i / 4) as f32];
        let [x, y] = mix([68.0, 72.0], to, gone);
        if s.t < from {
            continue;
        }
        let c = front();
        match i % 3 {
            0 => {
                s.field([x - 6.0, y - 6.0], [x + 6.0, y + 6.0], 1.0, theme::CONTROL);
                for d in [-4.0, 0.0, 4.0] {
                    s.field([x - 9.0, y + d - 1.0], [x - 6.0, y + d + 1.0], 0.0, c);
                    s.field([x + 6.0, y + d - 1.0], [x + 9.0, y + d + 1.0], 0.0, c);
                }
            }
            1 => {
                s.field([x - 8.0, y - 4.0], [x - 3.0, y + 4.0], 0.5, c);
                s.field([x + 3.0, y - 4.0], [x + 8.0, y + 4.0], 0.5, c);
            }
            _ => s.pad([x, y], c),
        }
    }
    // The box hides those that are still inside.
    let side = Color::hex(0xB08A55);
    s.field([46.0, 62.0], [90.0, 90.0], 1.0, side);
    s.line(&[[68.0, 62.0], [68.0, 90.0]], 3.0, side.mix(Color::hex(0), 0.25));
    let up = 14.0 * open;
    s.line(&[[46.0, 62.0], [68.0 - 34.0 * open, 62.0 - up]], 2.6, side);
    s.line(&[[90.0, 62.0], [68.0 + 34.0 * open, 62.0 - up]], 2.6, side);
}
