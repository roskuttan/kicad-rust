//! Footprints from answers in words.

use ecad_package::{Density, Form, PinTable, Unmatched, match_pads};

fn make(shape: Form, answers: &[(&str, &str)]) -> Result<ecad_package::Made, String> {
    let get = |key: &str| {
        let own = answers.iter().find(|(k, _)| *k == key).map(|(_, v)| *v);
        let usual = shape.fields().iter().find(|f| f.key == key).map(|f| f.example);
        own.or(usual).unwrap_or_else(|| panic!("{shape:?} has no field {key}"))
    };
    shape.footprint("", Density::default(), get).map_err(|m| m.to_string())
}

#[test]
fn the_examples_of_every_shape_are_a_part() {
    let made = Form::ALL.map(|s| {
        let made = make(s, &[]).unwrap_or_else(|e| panic!("{s:?}: {e}"));
        assert!(made.text.contains("Height"));
        let numbers: std::collections::BTreeSet<_> = made.pads.iter().map(|p| &p.0).collect();
        (made.name, numbers.iter().filter(|n| !n.is_empty()).count())
    });
    // Those with a metal area have one pad more.
    assert_eq!(made.each_ref().map(|m| m.1), [8, 48, 9, 33, 64, 2, 8, 10], "{made:?}");
    assert_eq!(made[0].0, "SOIC-8_3.9x4.9mm_P1.27mm");
}

#[test]
fn sides_can_differ() {
    let pads = |m: ecad_package::Made| m.pads.len();
    let body = ("body", "10 x 8");
    let uneven = make(Form::NoLeadFour, &[("pins", "10 x 6"), body, ("pad", "")]);
    assert_eq!(pads(uneven.unwrap()), 32);
    assert_eq!(pads(make(Form::Header, &[("pins", "6"), ("body", "")]).unwrap()), 6);
    let holes = make(Form::Balls, &[("without", "a1, H8")]).unwrap();
    assert!(!holes.pads.iter().any(|p| p.0 == "A1" || p.0 == "H8"));
}

#[test]
fn says_which_answer_is_wrong() {
    let why = |shape, answers: &[_]| make(shape, answers).unwrap_err();
    assert_eq!(
        why(Form::Chip, &[("length", "")]),
        "length: This is missing. It looks like 1.5..1.7"
    );
    assert!(why(Form::TwoSides, &[("pins", "7")]).starts_with("pins: "));
    assert!(why(Form::FourSides, &[("pins", "50")]).contains("10 x 6"));
    assert!(why(Form::TwoSides, &[("body", "3.9 x wide")]).starts_with("body: 'wide'"));
    assert!(why(Form::Header, &[("pins", "3 x 5")]).starts_with("pins: "));
}

#[test]
fn knows_the_names_of_packages() {
    for (name, shape) in [
        ("TSSOP", Form::TwoSides),
        ("lqfp", Form::FourSides),
        ("WSON", Form::NoLeadTwo),
        ("VQFN", Form::NoLeadFour),
        ("WLCSP", Form::Balls),
        ("PDIP", Form::Through),
    ] {
        assert_eq!(Form::named(name), Some(shape));
    }
    assert!(Form::ALL.iter().all(|s| Form::named(s.name()) == Some(*s)));
    assert_eq!(Form::named("TO-220"), None);
}

#[test]
fn the_metal_area_is_a_pin_of_the_table() {
    let made = make(Form::NoLeadTwo, &[("pins", "4")]).unwrap();
    let pins = |text: &str| PinTable::read(text, 0).pins;
    let mut all = pins("1\tVIN\n2\tGND\n3\tFB\n4\tOUT\nEP\tGND");
    assert_eq!(match_pads(&mut all, &made), Unmatched::default());
    assert_eq!(all[4].number, "5");
    let mut some = pins("1\tVIN\n2\tGND\n3\tFB\n6\tOUT");
    let lone = match_pads(&mut some, &made);
    assert_eq!((lone.pins, lone.pads), (vec!["6".into()], vec!["4".into(), "5".into()]));
}
