//! What a person wants of the routing.

use ecad_autoroute::wishes::{Way, Wishes};
use ecad_autoroute::{NewTrack, Outcome, Why, route_as_wished};
use ecad_board::{Board, Layer};
use ecad_compute::{Compute, Watch};
use ecad_geom::{Pt, Rect};
use ecad_rules::{Rules, Settings};
use ecad_shape::Places;

/// A board of 20 by 20 mm with four copper layers, and pads of 1 mm on the front.
fn board(pads: &[(f64, f64, &str)]) -> Board {
    let pad = |(i, (x, y, net)): (usize, &(f64, f64, &str))| {
        format!(
            r#"(footprint "P" (layer "F.Cu") (uuid "f{i}") (at {x} {y}) (property "Reference" "R{i}" (at 0 0) (layer "F.SilkS"))
            (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net "{net}") (uuid "p{i}")))"#
        )
    };
    let pads: String = pads.iter().enumerate().map(pad).collect();
    let start = r#"(kicad_pcb (version 20260710) (generator "x")
        (layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
        (gr_rect (start 0 0) (end 20 20) (stroke (width 0.1) (type solid)) (layer "Edge.Cuts"))"#;
    Board::parse(format!("{start}{pads})")).unwrap()
}

fn routed(b: &Board, rules: &str, wishes: &Wishes) -> Outcome {
    let rules = Rules::new(b, Settings::of(b), Some(&format!("(version 1)\n{rules}")), &Places::new(b));
    assert!(rules.error.is_none(), "{:?}", rules.error);
    route_as_wished(b, &rules, wishes, &Compute::new(Default::default()), &Watch::default())
}

fn tracks<'a>(b: &'a Board, found: &'a Outcome, net: &'a str) -> impl Iterator<Item = &'a NewTrack> {
    found.copper.tracks.iter().filter(move |t| b.nets[t.net.0 as usize] == net)
}

/// How many millimetres of a net are on a layer.
fn on(b: &Board, found: &Outcome, net: &str, layer: Layer) -> f64 {
    tracks(b, found, net).filter(|t| t.layer == layer).map(|t| t.a.distance(t.b)).sum::<f64>() / 1e6
}

fn names(all: &[&str]) -> Vec<String> {
    all.iter().map(|n| n.to_string()).collect()
}

/// Two nets that cross in the middle, and one apart.
const PADS: [(f64, f64, &str); 6] =
    [(3.0, 10.0, "/a/CLK"), (17.0, 10.0, "/a/CLK"), (10.0, 3.0, "DATA"), (10.0, 17.0, "DATA"), (3.0, 18.0, "X"), (6.0, 18.0, "X")];

#[test]
fn tracks_are_as_wide_as_the_rules_ask_on_each_layer() {
    let b = board(&PADS);
    let rules = r#"(rule "outer" (layer outer) (constraint track_width (min 0.1mm) (opt 0.3mm)))
        (rule "inner" (layer inner) (constraint track_width (min 0.1mm) (opt 0.15mm)))
        (rule "off" (layer "B.Cu") (condition "A.NetName == 'DATA'") (constraint disallow track))"#;
    let wishes = Wishes { layers: vec![("DATA".into(), names(&["In2.Cu"]))], ..Wishes::default() };
    let found = routed(&b, rules, &wishes);
    assert_eq!(found.open, []);
    let widths = |layer| tracks(&b, &found, "DATA").filter(|t| t.layer == layer).map(|t| t.width).collect::<Vec<_>>();
    let inner = widths(Layer::inner(2).unwrap());
    assert!(!inner.is_empty() && inner.iter().all(|&w| w == 150_000), "{inner:?}");
    assert!(widths(Layer::F_CU).iter().all(|&w| w == 300_000), "{:?}", widths(Layer::F_CU));
}

#[test]
fn rules_keep_nets_off_layers() {
    let b = board(&PADS);
    let off = |layers: &[&str], what: &str| -> String {
        let rule = |l: &&str| format!(r#"(rule "no {l}" (layer "{l}") (condition "A.NetName == 'DATA'") (constraint disallow {what}))"#);
        layers.iter().map(rule).collect()
    };
    // One of the two has to change sides, and only this layer is left for that.
    let found = routed(&b, &off(&["In1.Cu", "B.Cu"], "track"), &Wishes { first: names(&["CLK"]), ..Wishes::default() });
    assert_eq!((found.open.len(), found.notes.len()), (0, 0));
    assert!(on(&b, &found, "DATA", Layer::inner(2).unwrap()) > 1.0);
    assert_eq!((on(&b, &found, "DATA", Layer::inner(1).unwrap()), on(&b, &found, "DATA", Layer::B_CU)), (0.0, 0.0));
    // Its pads are only on the front.
    let found = routed(&b, &off(&["F.Cu"], "track"), &Wishes::default());
    assert_eq!(found.open.iter().map(|o| (b.nets[o.net.0 as usize].as_str(), o.why)).collect::<Vec<_>>(), [("DATA", Why::Forbidden)]);
}

#[test]
fn only_what_is_asked_for_is_laid() {
    let b = board(&PADS);
    let laid = |wishes: Wishes| {
        let found = routed(&b, "", &wishes);
        assert_eq!((found.open.len(), found.notes.len()), (0, 0));
        let mut nets: Vec<&str> = found.copper.tracks.iter().map(|t| b.nets[t.net.0 as usize].as_str()).collect();
        nets.sort_unstable();
        nets.dedup();
        assert_eq!(found.wanted as usize, nets.len());
        nets
    };
    assert_eq!(laid(Wishes::default()), ["/a/CLK", "DATA", "X"]);
    assert_eq!(laid(Wishes { only: names(&["clk", "X"]), ..Wishes::default() }), ["/a/CLK", "X"]);
    assert_eq!(laid(Wishes { skip: names(&["D*"]), ..Wishes::default() }), ["/a/CLK", "X"]);
    // What is asked for by name now counts more.
    assert_eq!(laid(Wishes { only: names(&["DATA"]), skip: names(&["D*"]), ..Wishes::default() }), ["DATA"]);
    assert_eq!(laid(Wishes { parts: names(&["R2"]), ..Wishes::default() }), ["DATA"]);
    let area = Some(Rect::of([Pt { x: 1_000_000, y: 16_000_000 }, Pt { x: 19_000_000, y: 19_000_000 }]));
    assert_eq!(laid(Wishes { area, ..Wishes::default() }), ["X"]);
}

#[test]
fn parts_get_the_nearest_connection_and_no_more() {
    let b = board(&[(3.0, 3.0, "A"), (6.0, 3.0, "A"), (17.0, 17.0, "A"), (17.0, 14.0, "A")]);
    let found = routed(&b, "", &Wishes { parts: names(&["R0"]), ..Wishes::default() });
    assert_eq!((found.wanted, found.open.len(), found.copper.length()), (1, 0, 3.0));
}

#[test]
fn tracks_stay_in_the_area() {
    // A wall between the pads that ends far away.
    let mut b = board(&[(5.0, 10.0, "A"), (15.0, 10.0, "A")]);
    let wall = |l: &str| format!(r#"(segment (start 10 4) (end 10 19.5) (width 0.2) (layer "{l}") (net "W") (uuid "w{l}"))"#);
    let text = String::from_utf8(b.doc.write(Default::default()).into()).unwrap();
    let walls: String = ["F.Cu", "In1.Cu", "In2.Cu", "B.Cu"].iter().map(|l| wall(l)).collect();
    b = Board::parse(format!("{}{walls})", text.trim_end().strip_suffix(')').unwrap())).unwrap();
    let area = |top: i32| Some(Rect::of([Pt { x: 3_000_000, y: top }, Pt { x: 17_000_000, y: 12_000_000 }]));
    let found = routed(&b, "", &Wishes { area: area(6_000_000), ..Wishes::default() });
    assert_eq!(found.open.len(), 1);
    let found = routed(&b, "", &Wishes { area: area(1_000_000), ..Wishes::default() });
    assert_eq!(found.open.len(), 0);
}

#[test]
fn the_first_get_the_shortest_way() {
    let b = board(&PADS);
    for (first, other) in [("/a/CLK", "DATA"), ("DATA", "/a/CLK")] {
        let found = routed(&b, "", &Wishes { first: names(&[first]), ..Wishes::default() });
        assert_eq!((found.wanted, found.open.len()), (3, 0));
        assert_eq!(tracks(&b, &found, first).count(), 1);
        assert!(tracks(&b, &found, other).count() > 1);
    }
}

#[test]
fn nets_stay_on_wished_layers_and_without_vias() {
    let b = board(&PADS);
    let inner = Layer::inner(2).unwrap();
    let found = routed(&b, "", &Wishes { layers: vec![("CLK".into(), names(&["in2"]))], ..Wishes::default() });
    assert!(on(&b, &found, "/a/CLK", inner) > 10.0, "{found:?}");
    // The other one could go below it.
    let found = routed(&b, "", &Wishes { no_vias: names(&["CLK", "DATA", "X"]), ..Wishes::default() });
    assert_eq!(found.copper.vias, []);
    assert_eq!(found.open.len(), 0);
    let far = |net| on(&b, &found, net, Layer::F_CU);
    assert!(far("/a/CLK").max(far("DATA")) > 18.0);
}

#[test]
fn tracks_run_as_wished_on_a_layer() {
    let pads: Vec<(f64, f64, String)> = (0..5).flat_map(|i| [(3.0 + i as f64 * 2.0, 3.0, format!("N{i}")), (17.0 - i as f64 * 2.0, 17.0, format!("N{i}"))]).collect();
    let pads: Vec<(f64, f64, &str)> = pads.iter().map(|p| (p.0, p.1, p.2.as_str())).collect();
    let b = board(&pads);
    let ways = [("F.Cu", Way::Down), ("In1.Cu", Way::Across), ("In2.Cu", Way::Down), ("B.Cu", Way::Across)];
    let found = routed(&b, "", &Wishes { ways: ways.map(|(l, w)| (l.to_owned(), w)).to_vec(), ..Wishes::default() });
    assert_eq!(found.open.len(), 0);
    let mut runs = [[0.0; 2]; 2];
    for t in &found.copper.tracks {
        let is_across = t.layer == Layer::B_CU || t.layer == Layer::inner(1).unwrap();
        runs[is_across as usize][0] += (t.a.x - t.b.x).abs() as f64 / 1e6;
        runs[is_across as usize][1] += (t.a.y - t.b.y).abs() as f64 / 1e6;
    }
    let [[down_x, down_y], [across_x, across_y]] = runs;
    assert!(down_y > 3.0 * down_x && across_x > 3.0 * across_y, "{runs:?}");
}

#[test]
fn names_that_do_not_exist_are_said() {
    let b = board(&PADS);
    let wishes = Wishes { first: names(&["CKL"]), parts: names(&["U9", "R0"]), layers: vec![("X".into(), names(&["In7.Cu"]))], ..Wishes::default() };
    let found = routed(&b, "", &wishes);
    assert_eq!(found.notes, ["No net and no net class is called CKL", "No copper layer is called In7.Cu", "No part is called U9"]);
}

#[test]
fn wishes_are_kept_as_text_variables() {
    let texts = ["USB_*, CLK", "ANT", "DDR_*: In2.Cu In4.Cu; SPI: B.Cu", "RF", "F.Cu across, B.Cu down", "3.5 mm", "yes", "6 mm", "VDD_*: 1.2 mm; USB_VBUS: 0.8 mm", "no"];
    let (wishes, wrong) = Wishes::read(&texts);
    assert!(wrong.is_empty() && wishes.vias_in_pads && wishes.shape_tracks());
    assert_eq!((wishes.layers.len(), wishes.ways[1].1, wishes.via_price), (2, Way::Down, Some(3.5)));
    assert_eq!((wishes.widths[1].clone(), wishes.no_ground_vias), (("USB_VBUS".into(), 0.8), true));
    assert_eq!(wishes.texts(), texts);
    let (wishes, wrong) = Wishes::read(&["", "", "B.Cu", "", "F.Cu", "far", "maybe", "wide", "1 mm; VDD: 0; VDD: thick", "many"]);
    assert_eq!((wishes, wrong.len()), (Wishes::default(), 9), "{wrong:?}");
    // As in the project of a board.
    let mut b = board(&PADS);
    b.beside.settings = Some(r#"{"text_variables": {"ROUTE_SKIP": "X"}}"#.into());
    assert_eq!(Wishes::of(&b).0.skip, ["X"]);
}

/// Pads side by side with no room for tracks between them, and one far away for that in the middle.
fn crowd() -> Vec<(f64, f64, &'static str)> {
    let place = |i: usize| (4.0 + 1.3 * (i % 5) as f64, 6.0 + 1.3 * (i / 5) as f64);
    let mut pads: Vec<_> = (0..25).map(|i| (place(i).0, place(i).1, if i == 12 { "A" } else { "" })).collect();
    pads.push((17.0, 8.6, "A"));
    pads
}

#[test]
fn vias_stand_in_pads_only_where_asked_for_and_needed() {
    let mut b = board(&crowd());
    let found = routed(&b, "", &Wishes::default());
    assert_eq!(found.open.iter().map(|o| o.why).collect::<Vec<_>>(), [Why::NoRoom]);
    let wishes = Wishes { vias_in_pads: true, ..Wishes::default() };
    let found = routed(&b, "", &wishes);
    assert_eq!(found.open, []);
    // At the other end there is room enough.
    let pad = b.footprints[12].pads[0].node;
    let vias: Vec<_> = found.copper.vias.iter().map(|v| (v.at, v.in_pad)).collect();
    assert_eq!(vias[0], (Pt { x: 6_600_000, y: 8_600_000 }, Some(pad)), "{vias:?}");
    assert_eq!((vias.len(), vias[1].1), (2, None), "{vias:?}");
    found.copper.add_to(&mut b).unwrap();
    let text = String::from_utf8(b.doc.write(Default::default()).into()).unwrap();
    assert_eq!(text.matches("(filling yes)").count(), 1);
    // Not worth it where a via fits next to the pad.
    let b = board(&PADS);
    let found = routed(&b, "", &wishes);
    assert_eq!((found.open.len(), found.copper.vias.iter().filter(|v| v.in_pad.is_some()).count()), (0, 0));
}

#[test]
fn a_via_in_the_pad_leads_off_a_forbidden_layer() {
    let b = board(&PADS);
    let rules = r#"(rule "off" (layer "F.Cu") (condition "A.NetName == 'DATA'") (constraint disallow track))"#;
    let found = routed(&b, rules, &Wishes { vias_in_pads: true, ..Wishes::default() });
    assert_eq!(found.open, []);
    assert_eq!(on(&b, &found, "DATA", Layer::F_CU), 0.0);
    assert_eq!(found.copper.vias.iter().filter(|v| v.in_pad.is_some()).count(), 2);
}
