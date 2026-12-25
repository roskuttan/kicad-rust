//! Lengths, differential pairs and signals over several nets. The patched KiCad gives the same
//! answers for the boards with net chains.

use common::{at, findings, messages};
use ecad_drc::{Finding, Kind};
use std::path::Path;

mod common;

const LAYERS: &str = r#"(layers (0 "F.Cu" signal) (4 "In1.Cu" signal "Ground") (6 "In2.Cu" signal)
    (2 "B.Cu" signal) (25 "Edge.Cuts" user) (35 "F.Fab" user))"#;

/// A part with pads next to each other, 1 mm apart.
fn part(name: &str, x: f64, y: f64, nets: &[&str]) -> String {
    let reference = format!(r#"(property "Reference" "{name}" (at 0 0) (layer "F.Fab"))"#);
    let left = (nets.len() - 1) as f64 / -2.0;
    let pad = |(i, net): (usize, &&str)| {
        let (number, x) = (i + 1, left + i as f64);
        let shape = format!(r#"(at {x} 0) (size 0.5 0.5) (layers "F.Cu")"#);
        format!(r#"(pad "{number}" smd rect {shape} (net "{net}") (uuid "{name}-{number}"))"#)
    };
    let pads: String = nets.iter().enumerate().map(pad).collect();
    format!(r#"(footprint "x" (layer "F.Cu") (at {x} {y}) {reference} {pads})"#)
}

fn track(net: &str, layer: &str, [x1, y1, x2, y2]: [f64; 4]) -> String {
    let ends = format!("(start {x1} {y1}) (end {x2} {y2})");
    format!(r#"(segment {ends} (width 0.2) (layer "{layer}") (net "{net}") (uuid "{net} {x1} {y1} {x2} {y2}"))"#)
}

fn via(net: &str, x: f64, y: f64) -> String {
    let place = format!(r#"(at {x} {y}) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu")"#);
    format!(r#"(via {place} (net "{net}") (uuid "via {x} {y}"))"#)
}

fn zone(net: &str, layer: &str, [left, top, right, bottom]: [f64; 4]) -> String {
    let corners = format!("(pts (xy {left} {top}) (xy {right} {top}) (xy {right} {bottom}) (xy {left} {bottom}))");
    let areas = format!(r#"(polygon {corners}) (filled_polygon (layer "{layer}") {corners})"#);
    format!(r#"(zone (net "{net}") (layer "{layer}") (uuid "{left}") (connect_pads (clearance 0)) (fill yes) {areas})"#)
}

fn check(name: &str, rules: &str, items: &str, kind: Kind) -> Vec<Finding<Kind>> {
    findings(name, rules, &(LAYERS.to_owned() + items), &[kind])
}

/// A connection of `length` millimetres at a height.
fn line(net: &str, y: f64, length: f64) -> String {
    let ends = [part(&format!("{net}1"), 0.0, y, &[net]), part(&format!("{net}2"), length, y, &[net])];
    ends.concat() + &track(net, "F.Cu", [0.0, y, length, y])
}

#[test]
fn connections_have_a_length() {
    let rule = r#"(rule "L" (condition "A.NetName == 'A'") (constraint length (min 8mm) (max 12mm)))"#;
    let other = line("B", 5.0, 30.0);
    let found =
        |length| check("lengths", rule, &(line("A", 0.0, length) + &other), Kind::LengthOutOfRange);
    assert!(found(10.0).is_empty());
    assert_eq!(
        messages(&found(12.5)),
        ["Track length out of range (rule 'L' max length 12.0000 mm; actual 12.5000 mm)"]
    );
    let short = found(5.0);
    assert_eq!(
        messages(&short),
        ["Track length out of range (rule 'L' min length 8.0000 mm; actual 5.0000 mm)"]
    );
    assert_eq!((short[0].wanted, short[0].actual), (Some(8_000_000), Some(5_000_000)));
    assert_eq!(short[0].items.len(), 3);
}

#[test]
fn vias_add_their_height_and_are_counted() {
    let vias = via("A", 2.0, 0.0) + &via("A", 6.0, 0.0);
    let tracks = track("A", "F.Cu", [0.0, 0.0, 2.0, 0.0])
        + &track("A", "B.Cu", [2.0, 0.0, 6.0, 0.0])
        + &track("A", "F.Cu", [6.0, 0.0, 10.0, 0.0]);
    let items = part("R1", 0.0, 0.0, &["A"]) + &part("R2", 10.0, 0.0, &["A"]) + &vias + &tracks;
    let rule = r#"(rule "L" (constraint length (max 10mm))) (rule "V" (constraint via_count (max 1)))"#;
    assert_eq!(
        messages(&check("vias", rule, &items, Kind::LengthOutOfRange)),
        ["Track length out of range (rule 'L' max length 10.0000 mm; actual 13.2000 mm)"]
    );
    assert_eq!(
        messages(&check("via-count", rule, &items, Kind::TooManyVias)),
        ["Too many vias on a connection (rule 'V' max count 1; actual 2)"]
    );
}

#[test]
fn nets_of_a_group_are_equally_long() {
    let items = line("D0", 0.0, 10.0) + &line("D1", 2.0, 9.0) + &line("D2", 4.0, 9.9);
    let rule = r#"(rule "S" (condition "A.NetName == 'D?'") (constraint skew (max 0.5mm)))"#;
    let found = check("skew", rule, &items, Kind::SkewOutOfRange);
    let numbers = "max skew 0.5000 mm; actual -1.0000 mm; target net length 10.0000 mm (from D0); actual 9.0000 mm";
    assert_eq!(messages(&found), [format!("Skew between tracks out of range (rule 'S' {numbers})")]);
    assert!(found[0].items.iter().all(|i| i.name.contains("[D1]")));
}

#[test]
fn rules_can_be_about_the_way_between_two_pads() {
    let more = part("R3", 4.0, 5.0, &["A"]) + &track("A", "F.Cu", [4.0, 0.0, 4.0, 5.0]);
    let rule = r#"(rule "W" (condition "A.fromTo('A1-1', 'R3-1')") (constraint length (max 1mm)))"#;
    let tracks = track("A", "F.Cu", [0.0, 0.0, 4.0, 0.0]) + &track("A", "F.Cu", [4.0, 0.0, 10.0, 0.0]);
    let ends = part("A1", 0.0, 0.0, &["A"]) + &part("A2", 10.0, 0.0, &["A"]);
    let found = check("from-to", rule, &(ends + &tracks + &more), Kind::LengthOutOfRange);
    assert_eq!(
        messages(&found),
        ["Track length out of range (rule 'W' max length 1.0000 mm; actual 9.0000 mm)"]
    );
}

/// Both sides of a pair, whose tracks have a gap.
fn pair(gap: f64, length: f64) -> String {
    let y = gap + 0.2;
    line("U_P", 0.0, length) + &line("U_N", y, length)
}

#[test]
fn pairs_keep_their_gap() {
    let rule = r#"(rule "G" (condition "A.inDiffPair('*')") (constraint diff_pair_gap (min 0.2mm) (max 0.25mm)))"#;
    let found = |gap| check("gap", rule, &pair(gap, 10.0), Kind::DiffPairGapOutOfRange);
    assert!(found(0.22).is_empty());
    let narrow = found(0.15);
    assert_eq!(
        messages(&narrow),
        ["Differential pair gap out of range (G minimum gap 0.2000 mm; actual 0.1500 mm)"]
    );
    assert_eq!(narrow[0].layer.as_deref(), Some("F.Cu"));
    assert_eq!(
        messages(&found(0.3)),
        ["Differential pair gap out of range (G maximum gap 0.2500 mm; actual 0.3000 mm)"]
    );
}

#[test]
fn pairs_do_not_run_alone_for_long() {
    let rule = r#"(rule "U" (condition "A.inDiffPair('*')")
        (constraint diff_pair_gap (min 0.15mm) (max 0.25mm)) (constraint diff_pair_uncoupled (max 3mm)))"#;
    let alone = |length: f64| {
        let end = part("X", 10.0 + length, 0.0, &["U_P"]) + &track("U_P", "F.Cu", [10.0, 0.0, 10.0 + length, 0.0]);
        check("uncoupled", rule, &(pair(0.2, 10.0) + &end), Kind::DiffPairUncoupledLengthTooLong)
    };
    assert!(alone(2.5).is_empty());
    let found = alone(4.0);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].message.ends_with("(U maximum uncoupled length 3.0000 mm; actual 4.0000 mm)"));
}

const ALL: &str = r#"(rule "L" (condition "A.hasNetChain()") (constraint net_chain_length (min 40mm)))
    (rule "S" (condition "A.hasNetChain()") (constraint stub_length (max 0.5mm)))
    (rule "R" (condition "A.hasNetChain()") (constraint return_path (layer "B.Cu") (net "GND")))"#;

/// A signal from J1 through R1 to J2, 20 mm long with the part.
fn chain(more: &str) -> String {
    let parts = part("J1", 0.0, 0.0, &["N1"]) + &part("R1", 10.0, 0.0, &["N1", "N2"]) + &part("J2", 20.0, 0.0, &["N2"]);
    let tracks = track("N1", "F.Cu", [0.0, 0.0, 9.5, 0.0]) + &track("N2", "F.Cu", [10.5, 0.0, 20.0, 0.0]);
    let members = r#"(members (net "N1") (net "N2"))"#;
    let ends = r#"(terminal_pad "J1-1") (terminal_pad "J2-1")"#;
    parts + &tracks + more + &format!(r#"(net_chains (net_chain (name "CH") {members} {ends}))"#)
}

#[test]
fn signals_go_on_behind_parts() {
    // One branch from the middle of a track, and one from the end.
    let stubs = track("N1", "F.Cu", [5.0, 0.0, 5.0, 3.0])
        + &track("N1", "F.Cu", [5.0, 3.0, 6.0, 3.0])
        + &track("N2", "F.Cu", [20.0, 0.0, 21.0, 0.0])
        + &track("N2", "F.Cu", [18.0, 0.05, 18.0, 0.4]);
    assert_eq!(
        messages(&check("chain", ALL, &chain(&stubs), Kind::LengthOutOfRange)),
        ["Track length out of range (rule 'L' min length 40.0000 mm; actual 20.0000 mm)"]
    );
    let found = check("stubs", ALL, &chain(&stubs), Kind::NetChainStubLength);
    let mut texts: Vec<_> = found.iter().map(|f| (at(f), &f.message[..], f.items.len())).collect();
    texts.sort_unstable();
    let end = "out of range for net chain 'CH'.";
    let [near, far] = [4, 1].map(|l| format!("Stub length ({l}.0000 mm) {end}"));
    assert_eq!(texts, [((5_000_000, 0), &near[..], 2), ((20_000_000, 0), &far[..], 1)]);
}

#[test]
fn loops_leave_no_clear_way() {
    let ring = track("N1", "F.Cu", [5.0, 0.0, 5.0, 3.0]) + &track("N1", "F.Cu", [5.0, 3.0, 0.0, 0.0]);
    // Everything together: 9.5 + 9.5 + 3 + 5.831 and the part.
    assert_eq!(
        messages(&check("loop", ALL, &chain(&ring), Kind::LengthOutOfRange)),
        ["Track length out of range (rule 'L' min length 40.0000 mm; actual 28.8310 mm)"]
    );
    assert!(check("loop-stubs", ALL, &chain(&ring), Kind::NetChainStubLength).is_empty());
}

#[test]
fn currents_need_copper_to_return() {
    let ground = part("G", 3.0, 9.0, &["GND"]) + &zone("GND", "B.Cu", [2.0, -5.0, 12.0, 10.0]);
    let found = check("return", ALL, &chain(&ground), Kind::NetChainReturnPath);
    let text = "Net chain 'CH' has no copper return path on reference layer 'B.Cu'. (net 'GND')";
    assert_eq!(messages(&found), [text; 2]);
    // From the round end of the track to the edge of the copper.
    assert_eq!(found.iter().map(at).collect::<Vec<_>>(), [(950_960, 0), (16_049_039, 0)]);
    let all = zone("GND", "In1.Cu", [-1.0, -5.0, 21.0, 10.0]);
    let on = |layer| format!(r#"(rule "R" (condition "A.hasNetChain()") (constraint return_path (layer "{layer}")))"#);
    for (layer, count) in [("Ground", 0), ("In1.Cu", 0), ("In2.Cu", 2), ("Nowhere", 0)] {
        let found = check("return-on", &on(layer), &chain(&all), Kind::NetChainReturnPath);
        assert_eq!(found.len(), count, "{layer}");
    }
}

#[test]
fn delays_count_parts_and_layers() {
    let project = |name: &str, other: &str| {
        let class = |name: &str, profile: &str, priority: u32| {
            format!(r#"{{"name":"{name}","clearance":0.2,"tuning_profile":"{profile}","priority":{priority}}}"#)
        };
        let classes = [class("Default", "T", 2_147_483_647), class("Other", other, 0)].join(",");
        let patterns = r#"[{"netclass":"Other","pattern":"N2"}]"#;
        let layers = r#"[{"signal_layer":"F.Cu","top_reference_layer":"UNDEFINED",
            "bottom_reference_layer":"B.Cu","width":200000,"diff_pair_gap":0,"delay":6000000}]"#;
        let profile = format!(
            r#"{{"profile_name":"T","type":0,"target_impedance":50.0,"frequency":1e9,"model_solder_mask":true,
            "enable_time_domain_tuning":true,"layer_entries":{layers},"via_prop_delay":5000000,
            "via_overrides":[],"net_chain_bridge_prop_delay":4000000}}"#
        );
        let text = format!(
            r#"{{"net_settings":{{"classes":[{classes}],"netclass_patterns":{patterns},"meta":{{"version":5}}}},
            "tuning_profiles":{{"meta":{{"version":2}},"tuning_profiles_impedance_geometric":[{profile}]}}}}"#
        );
        let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name).with_extension("kicad_pro");
        std::fs::write(path, text).unwrap();
    };
    let rule = r#"(rule "L" (condition "A.hasNetChain()") (constraint net_chain_length (max 20ps)))"#;
    project("delays", "T");
    // 19 mm of track with 6 ps each, and 1 mm through the part with 4 ps.
    assert_eq!(
        messages(&check("delays", rule, &chain(""), Kind::LengthOutOfRange)),
        ["Track length out of range (rule 'L' max length 20.00 ps; actual 118.00 ps)"]
    );
    assert!(check("delays", rule, &chain(""), Kind::NetChainTuningProfiles).is_empty());
    project("profiles", "T2");
    assert_eq!(
        messages(&check("profiles", rule, &chain(""), Kind::NetChainTuningProfiles)),
        ["Net chain CH nets have multiple tuning profiles assigned"]
    );
}
