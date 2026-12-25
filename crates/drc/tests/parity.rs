//! A board against its schematic.

use common::{board, findings, messages};
use ecad_drc::{Decisions, Finding, Kind, PARITY, check_against, code, is_same};
use ecad_schematic::{Component, ComponentVariant, PinKind, Terminal};

mod common;

fn terminal(number: &str, net: &str) -> Terminal {
    Terminal {
        number: number.to_owned(),
        net: net.to_owned(),
        name: "~".to_owned(),
        function: number.to_owned(),
        kind: PinKind::Passive,
        no_connect: false,
    }
}

/// A resistor between the nets `A` and `B`.
fn component(reference: &str) -> Component {
    let field = |name: &str, value: &str| (name.to_owned(), value.to_owned());
    Component {
        reference: reference.to_owned(),
        value: "10k".to_owned(),
        footprint: "R:0603".to_owned(),
        fields: vec![field("Maker", "Any"), field("Footprint", "R:0603"), field("Datasheet", "")],
        sheet_fields: Vec::new(),
        part: 0,
        parts: vec![0],
        ids: vec![reference.to_owned()],
        sheet: 0,
        sheet_name: "/".to_owned(),
        sheet_path: "/".to_owned(),
        lib_id: "Device:R".to_owned(),
        description: String::new(),
        keywords: String::new(),
        filters: vec!["R_*".to_owned(), "r:*".to_owned()],
        in_bom: true,
        in_simulation: true,
        in_position_files: true,
        dnp: false,
        same_number_joined: false,
        jumpers: Vec::new(),
        classes: Vec::new(),
        units: Vec::new(),
        terminals: vec![terminal("1", "A"), terminal("2", "B")],
        variants: Vec::new(),
    }
}

fn footprint(reference: &str) -> String {
    let field = |name: &str, value: &str| format!(r#"(property "{name}" "{value}" (at 0 0) (layer "F.Fab"))"#);
    let fields = field("Reference", reference) + &field("Value", "10k") + &field("Maker", "Any");
    let fields = fields + &field("Datasheet", "~");
    let pad = |number: &str, x: f64, net: &str| {
        let place = format!(r#"(at {x} 0) (size 1 1) (layers "F.Cu")"#);
        format!(r#"(pad "{number}" smd rect {place} (net "{net}") (uuid "{reference}.{number}"))"#)
    };
    let pads = pad("1", -1.0, "A") + &pad("2", 1.0, "B");
    format!(r#"(footprint "R:0603" (layer "F.Cu") (at 5 5) (uuid "{reference}") (attr smd) {fields} {pads})"#)
}

fn found(name: &str, items: &str, components: &[Component]) -> Vec<Finding<Kind>> {
    let all = check_against(board(name, "", items), Some(components), true).findings;
    all.into_iter().filter(|f| PARITY.contains(&f.kind)).collect()
}

/// What is said if this is changed in the footprint of R1.
fn changed(from: &str, to: &str) -> Vec<String> {
    let part = footprint("R1");
    assert!(part.contains(from), "{from}");
    let found = found("changed", &part.replace(from, to), &[component("R1")]);
    messages(&found).into_iter().map(str::to_owned).collect()
}

#[test]
fn a_board_that_follows_its_schematic_is_fine() {
    let parts = footprint("R1") + &footprint("R2").replace("(at 5 5)", "(at 15 5)");
    assert!(found("same", &parts, &[component("R1"), component("R2")]).is_empty());
}

#[test]
fn without_a_schematic_nothing_is_said() {
    let twice = footprint("R1") + &footprint("R1");
    assert!(findings("alone", "", &twice, PARITY).is_empty());
}

#[test]
fn parts_can_be_missing_extra_or_there_twice() {
    let parts = footprint("R1") + &footprint("r1") + &footprint("H1") + &footprint("H2");
    let own = parts.replace(r#"(uuid "H2") (attr smd)"#, r#"(uuid "H2") (attr smd board_only)"#);
    let found = found("parts", &own, &[component("R1"), component("R7")]);
    let told: Vec<_> = found.iter().map(|f| (f.kind, f.items.iter().map(|i| &*i.uuid).collect())).collect();
    let wanted: [(Kind, Vec<&str>); 4] = [
        (Kind::MissingFootprint, vec![]),
        (Kind::DuplicateFootprints, vec!["r1", "r1"]),
        (Kind::ExtraFootprint, vec!["h1"]),
        (Kind::ExtraFootprint, vec!["r1"]),
    ];
    assert_eq!(told, wanted);
    assert_eq!(found[0].message, "Missing footprint R7 (10k)");
}

#[test]
fn settings_and_fields_are_compared() {
    assert_eq!(changed("10k", "22k"), ["Value (22k) doesn't match symbol value (10k)"]);
    let other = "R:0805 doesn't match footprint given by symbol (R:0603)";
    assert_eq!(changed("R:0603", "R:0805"), [other]);
    let foreign = [
        "X:R doesn't match footprint given by symbol (R:0603)",
        "X:R doesn't match symbol's footprint filters (R_* r:*)",
    ];
    assert_eq!(changed("R:0603", "X:R"), foreign);
    let attribute = |name| format!("Footprint attributes don't match symbol: '{name}' settings differ");
    assert_eq!(changed("(attr smd)", "(attr smd dnp)"), [attribute("Do not populate")]);
    let out = "(attr smd exclude_from_bom exclude_from_pos_files)";
    let both = ["Exclude from bill of materials", "Exclude from position files"].map(attribute);
    assert_eq!(changed("(attr smd)", out), both);
    let field = "Field 'Maker' differs (PCB: 'Other', Schematic: 'Any')";
    assert_eq!(changed("Any", "Other"), [field]);
    assert_eq!(changed(r#""Maker""#, r#""Seller""#), ["Missing symbol field 'Maker' in footprint"]);
}

#[test]
fn all_fields_that_differ_are_listed() {
    let part = footprint("R1").replace("Any", "Other").replace(r#""~""#, r#""a.pdf""#);
    let found = found("fields", &part, &[component("R1")]);
    assert_eq!(messages(&found), ["Field 'Maker' differs (PCB: 'Other', Schematic: 'Any')"]);
    assert_eq!(found[0].details, ["Field 'Datasheet' differs (PCB: 'a.pdf', Schematic: '')."]);
}

/// KiCad has one mark for all that is wrong with a part's settings.
#[test]
fn accepting_one_difference_does_not_hide_another() {
    let look = |part: &str| {
        let board = board("accepted", "", part);
        let found = check_against(board.clone(), Some(&[component("R1")]), true).findings;
        (board, found.into_iter().filter(|f| PARITY.contains(&f.kind)).collect::<Vec<_>>())
    };
    let part = footprint("R1").replace("(attr smd)", "(attr smd dnp)").replace("10k", "22k");
    let (board, found) = look(&part);
    let _ = std::fs::remove_file(board.path.with_extension("kicad_pro"));
    let fine = |found: &[Finding<Kind>]| found.iter().map(|f| f.excluded.is_some()).collect::<Vec<_>>();
    assert_eq!((found[0].at, found[0].items.clone()), (found[1].at, found[1].items.clone()));
    assert!(code(&found[0]) != code(&found[1]) && !is_same(&found[0], &found[1]));
    let mut decisions = Decisions::of(&board);
    decisions.exclude(&found[0], "");
    decisions.save(&board).unwrap();
    assert_eq!(fine(&look(&part).1), [true, false]);

    let mut decisions = Decisions::of(&board);
    decisions.exclude(&found[1], "");
    decisions.save(&board).unwrap();
    assert_eq!(fine(&look(&part).1), [true, true]);
    // Another value is another finding.
    assert!(found[1].message.starts_with("Value (22k)"));
    assert_eq!(fine(&look(&part.replace("22k", "33k")).1), [true, false]);
    let saved = std::fs::read_to_string(board.path.with_extension("kicad_pro")).unwrap();
    assert_eq!(saved.matches("footprint_symbol_mismatch|").count(), 2, "one for KiCad, one for the words: {saved}");
    let mut decisions = Decisions::of(&board);
    decisions.include(&found[0]);
    decisions.save(&board).unwrap();
    assert_eq!(fine(&look(&part).1), [false, true]);
}

#[test]
fn some_fields_are_always_there() {
    // KiCad 6 has fields without a place, and the description under another name.
    let old = r#"(property "Maker" "Any") (property "ki_description" "Small")"#;
    let part = footprint("R1").replace(r#"(property "Maker" "Any" (at 0 0) (layer "F.Fab"))"#, old);
    let found = found("old", &part, &[component("R1")]);
    assert_eq!(messages(&found), ["Field 'Description' differs (PCB: 'Small', Schematic: '')"]);
    let mut spaced = component("R1");
    spaced.fields.push(("Description".to_owned(), " Small\n".to_owned()));
    assert!(self::found("spaced", &part, &[spaced]).is_empty());
}

#[test]
fn pads_belong_on_the_nets_of_their_pins() {
    assert_eq!(changed(r#"(net "B")"#, r#"(net "C")"#), ["Pad net (C) doesn't match net given by schematic (B)"]);
    assert_eq!(changed(r#"(net "B")"#, ""), ["Pad missing net given by schematic (B)"]);
    let other = ["No pad found for pin 2 (B) in schematic", "No corresponding pin found in schematic"];
    assert_eq!(changed(r#"(pad "2""#, r#"(pad "3""#), other);
    let mut open = component("R1");
    open.terminals[1].net = "unconnected-(R1-Pad2)".to_owned();
    let part = footprint("R1").replace(r#"(net "B")"#, r#"(net "unconnected-(R1-Pad2)_1")"#);
    assert!(found("open", &part, &[open.clone()]).is_empty());
    let less = part.replace(r#"(pad "2""#, r#"(pad """#);
    let less = found("less", &less, &[open]);
    assert!(messages(&less).contains(&"No pad found for pin 2 in schematic"));
}

#[test]
fn a_shared_pin_counts_with_its_named_net() {
    let mut shared = component("R1");
    shared.terminals.insert(0, terminal("1", "Net-(R1-Pad1)"));
    assert!(found("shared", &footprint("R1"), &[shared]).is_empty());
}

#[test]
fn the_variant_of_the_board_counts() {
    let mut varied = component("R1");
    let value = vec![("Value".to_owned(), "0".to_owned())];
    varied.variants = vec![ComponentVariant {
        name: "Small".to_owned(),
        dnp: Some(true),
        fields: value,
        ..ComponentVariant::default()
    }];
    let part = footprint("R1").replace("(attr smd)", r#"(attr smd) (variant (name "Small") (dnp yes))"#);
    let look = |variant: &str| {
        let mut board = board("variant", "", &part);
        assert!(board.choose_variant(variant));
        let all = check_against(board, Some(&[varied.clone()]), true).findings;
        let all = all.into_iter().filter(|f| PARITY.contains(&f.kind));
        all.map(|f| f.message).collect::<Vec<_>>()
    };
    assert!(look("").is_empty());
    assert_eq!(look("Small"), ["Value (10k) doesn't match symbol value (0)"]);
}
