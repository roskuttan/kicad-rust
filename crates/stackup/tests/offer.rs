//! Boards made here, and which layers they get.

use ecad_board::{BLANK, Board, Layer};
use ecad_roles::Roles;
use ecad_signal::{Known, Lines, Place, Stack};
use ecad_stackup::{Build, Offer, Purpose, offer, planned, with_layers};

/// A part with pads at places in millimetres, each on a net.
fn part(name: &str, value: &str, pads: impl Iterator<Item = (f64, f64, String)>) -> String {
    let pad = |(i, (x, y, net)): (usize, (f64, f64, String))| {
        let number = i + 1;
        let kind = if ["GND", "VDD"].contains(&net.as_str()) { "power_in" } else { "bidirectional" };
        format!(
            "(pad \"{number}\" smd circle (at {x} {y}) (size 0.4 0.4) (layers \"F.Cu\") (net \"{net}\") \
             (pinfunction \"{net}\") (pintype \"{kind}\"))"
        )
    };
    let pads: String = pads.enumerate().map(pad).collect();
    format!(
        "(footprint \"T:{name}\" (layer \"F.Cu\") (at 0 0) (property \"Reference\" \"{name}\" (at 0 0) (layer \"F.SilkS\")) \
         (property \"Value\" \"{value}\" (at 0 0) (layer \"F.Fab\")) {pads})"
    )
}

fn board(parts: &[String]) -> Board {
    let end = BLANK.rfind(')').unwrap();
    // Files of KiCad 10 name the nets at the pads.
    let text = BLANK[..end].replacen("20240108", "20260206", 1);
    Board::open_as("new.kicad_pcb".as_ref(), format!("{text}{})", parts.concat())).unwrap()
}

/// Two parts, joined by these nets.
fn joined(nets: &[&str]) -> Board {
    let row = |y: f64| nets.iter().enumerate().map(move |(i, n)| (i as f64, y, n.to_string()));
    board(&[part("U1", "MCU", row(0.0)), part("J1", "Plug", row(1.0))])
}

/// A chip with a field of `side` × `side` pins, all signals but for the middle.
fn field(side: usize, pitch: f64) -> Board {
    let pads = || {
        (0..side * side).map(move |i| {
            let (x, y) = (i % side, i / side);
            let is_middle = |v: usize| v >= side / 3 && v < side - side / 3;
            let net = if is_middle(x) && is_middle(y) {
                ["GND", "VDD"][i % 2].to_owned()
            } else {
                format!("S{i}")
            };
            (x as f64 * pitch, y as f64 * pitch, net)
        })
    };
    board(&[part("U1", "FPGA", pads()), part("U2", "FPGA", pads())])
}

fn of(board: &Board) -> Offer {
    offer(board, &Roles::of(board))
}

fn best(board: &Board) -> usize {
    of(board).best().layers()
}

#[test]
fn slow_boards_get_two_layers() {
    let slow = joined(&["GND", "+3V3", "SDA", "SCL", "LED"]);
    let offer = of(&slow);
    assert_eq!(offer.best().layers(), 2);
    assert!(offer.best().why.ends_with("connections fit, and nothing on this board needs more"));
    let four = &offer.choices[1].why;
    assert!(four.contains("mm below the tracks instead of 1.5, so they radiate"), "{four}");
    assert!(!offer.best().is_controlled);
    // Whoever wants more can have it.
    assert_eq!(offer.with(4).layers(), 4);
    assert_eq!(offer.with(12).layers(), 12);
    assert_eq!(offer.with(99).layers(), 18);
}

#[test]
fn a_full_board_gets_more_layers() {
    let nets: Vec<String> = (0..60).map(|i| format!("S{i}")).collect();
    let nets: Vec<&str> = nets.iter().map(String::as_str).collect();
    let on = |side: f64| {
        let row = |y: f64| nets.iter().enumerate().map(move |(i, n)| (i as f64 * 0.5, y, n.to_string()));
        let outline = format!("(gr_rect (start 0 0) (end {side} {side}) (stroke (width 0.1) (type solid)) (fill no) (layer \"Edge.Cuts\"))");
        of(&board(&[part("U1", "MCU", row(0.0)), part("J1", "Plug", row(9.0)), outline]))
    };
    let small = on(16.0);
    assert_eq!(small.best().layers(), 4, "{:?}", small.needs);
    assert_eq!(small.best().why, "60 connections on 3 cm² are too many for 2 layers");
    assert!(small.choices[0].loses[0].starts_with("Some connections will stay open, unless"), "{:?}", small.choices[0].loses);
    // The same on twice the size, and where the size is still open.
    assert_eq!(on(40.0).best().layers(), 2);
    let spread = |step: f64| nets.iter().enumerate().map(move |(i, n)| ((i % 4) as f64 * 5.0, (i / 4) as f64 * step, n.to_string()));
    assert_eq!(best(&board(&[part("U1", "MCU", spread(1.3)), part("J1", "Plug", spread(1.3))])), 2);
}

#[test]
fn fast_signals_get_ground_beside_them() {
    let usb = joined(&["GND", "+3V3", "USB_SSTX+", "USB_SSTX-", "USB_SSRX+", "USB_SSRX-"]);
    let offer = of(&usb);
    let best = offer.best();
    assert_eq!((best.layers(), best.is_controlled), (4, true));
    assert_eq!(best.why, "USB 3 needs ground right beside its tracks");
    assert_eq!(best.order[1], Purpose::Ground);
    let two = offer.with(2);
    assert!(two.why.starts_with("cheaper, but"), "{}", two.why);
    assert!(two.loses[0].contains("radiate about"), "{:?}", two.loses);
    assert!(two.loses[1].starts_with("Tracks of USB 3 have to be"), "{:?}", two.loses);

    assert_eq!(self::best(&joined(&["GND", "+3V3", "RF_ANT", "RGMII_TXD0"])), 4);
}

#[test]
fn memory_gets_a_layer_between_planes() {
    let nets = ["GND", "+1V2", "DDR_DQ0", "DDR_DQ1", "DDR_DQS0_P", "DDR_DQS0_N", "DDR_A0", "DDR_CK_P", "DDR_CK_N"];
    let offer = of(&joined(&nets));
    let best = offer.best();
    assert_eq!(best.layers(), 6);
    let order = &best.order;
    let is_plane = |p: Purpose| p != Purpose::Tracks;
    let between = (1..5).any(|i| order[i] == Purpose::Tracks && is_plane(order[i - 1]) && is_plane(order[i + 1]));
    assert!(between, "{order:?}");
}

#[test]
fn a_field_of_pins_asks_for_layers_by_its_size() {
    let needed = |side, pitch| of(&field(side, pitch)).needs.fields[0].layers;
    // Three rows leave on the front and one more.
    assert!(needed(9, 0.8) <= 2, "{}", needed(9, 0.8));
    let large = needed(26, 0.8);
    assert!((4..=8).contains(&large), "{large}");
    assert!(needed(26, 1.0) < large, "two tracks fit between the vias");
    let offer = of(&field(26, 0.8));
    assert!(offer.best().layers() >= 2 * large);
    assert!(offer.best().order.contains(&Purpose::Supply));
}

#[test]
fn a_choice_is_written_the_way_kicad_keeps_it() {
    let board = joined(&["GND", "+3V3", "USB_SSTX+", "USB_SSTX-"]);
    let offer = of(&board);
    for layers in [2, 4, 6, 8, 10] {
        let choice = offer.with(layers);
        let new = with_layers(&board, &choice);
        let copper: Vec<Layer> = planned(&new).into_iter().map(|p| p.0).collect();
        assert_eq!(copper, choice.copper());
        let order: Vec<Purpose> = planned(&new).into_iter().map(|p| p.1).collect();
        assert_eq!(order, choice.order, "{layers}");
        let stack = Stack::of(&new);
        assert_eq!(stack.known, Known::Described);
        assert!((stack.height() + 0.04 - f64::from(new.thickness) / 1e6).abs() < 1e-3);
        // Lines on the board are what they were when it was chosen.
        let ohms = |lines: Lines| lines.single(&choice.place(0), 200_000).unwrap().ohms;
        assert!((ohms(Lines::new(stack)) - ohms(choice.lines())).abs() < 0.1);
        assert_eq!(new.footprints.len(), 2);
    }
}

#[test]
fn colours_stay_with_another_choice() {
    let board = joined(&["GND", "+3V3"]);
    let offer = of(&board);
    let plain = with_layers(&board, &offer.with(2)).doc.write(Default::default());
    assert!(plain.contains("(copper_finish \"None\")"), "{plain}");
    let flat: String = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    let black = flat.replace("(type \"Top Solder Mask\")", "(type \"Top Solder Mask\") (color \"Black\")");
    let black = black.replace("(copper_finish \"None\")", "(copper_finish \"ENIG\")");
    assert_ne!(black, flat);
    let new = with_layers(&Board::parse(black).unwrap(), &offer.with(4)).doc.write(Default::default());
    assert_eq!(new.matches("(color \"Black\")").count(), 1, "{new}");
    assert!(new.contains("(copper_finish \"ENIG\")"), "{new}");
}

#[test]
fn widths_are_those_of_a_maker() {
    // JLCPCB's help page 331 has these results of its own calculator for a board of two layers.
    const MIL: f64 = 25_400.0;
    let copper = [Layer::F_CU, Layer::B_CU];
    let lines = Lines::new(Build::with(2, 1.6)[0].stack(&copper));
    for (beside, theirs) in [(Some(30.0), 83.0), (None, 107.0)] {
        let beside = beside.map(|b: f64| (b * MIL) as i32);
        let place = Place { layer: Layer::F_CU, front: None, back: Some(Layer::B_CU), beside };
        let ours = f64::from(lines.width_for(&place, 50.0, 100_000..=5_000_000).unwrap()) / MIL;
        assert!((ours / theirs - 1.0).abs() < 0.02, "{ours:.1} mil and not {theirs}");
    }
}
