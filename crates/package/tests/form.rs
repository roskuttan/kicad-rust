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
    assert_eq!(made.each_ref().map(|m| m.1), [8, 48, 9, 33, 64, 2, 8, 10, 3, 3, 8], "{made:?}");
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
    assert!(why(Form::TwoSides, &[("pins", "7")]).starts_with("pins: One side"));
    let odd = [("pins", "7"), ("without", "9")];
    assert_eq!(why(Form::TwoSides, &odd), "Place 9 cannot be empty: there are only 8 places.");
    let twice = [("pins", "6"), ("without", "7 7")];
    assert_eq!(why(Form::TwoSides, &twice), "Place 7 is named twice.");
    assert!(why(Form::TwoSides, &[("without", "A1")]).starts_with("without: 'A1'"));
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
        ("SOT-23-5", Form::TwoSides),
        ("SC70", Form::TwoSides),
    ] {
        assert_eq!(Form::named(name), Some(shape));
    }
    assert!(Form::ALL.iter().all(|s| Form::named(s.name()) == Some(*s)));
    for (name, shape) in [
        ("TO-220", Form::Upright),
        ("TO-92", Form::Upright),
        ("PowerPAK SO-8", Form::Joined),
        ("LFPAK56", Form::Tab),
        ("TO-252", Form::Tab),
        // Its fourth lead is a wide one.
        ("SOT-223", Form::Tab),
    ] {
        assert_eq!(Form::named(name), Some(shape));
    }
}

#[test]
fn the_tab_has_the_number_of_its_lead() {
    let numbers = |made: &ecad_package::Made| -> Vec<String> {
        made.pads.iter().map(|p| p.0.clone()).collect()
    };
    // The middle lead is cut short.
    let dpak = make(Form::Tab, &[]).unwrap();
    assert_eq!(numbers(&dpak), ["1", "3", "2"]);
    assert!(dpak.name.starts_with("TO-252-2_"), "{}", dpak.name);
    let whole = make(Form::Tab, &[("without", ""), ("joined", "2")]).unwrap();
    assert_eq!(numbers(&whole), ["1", "2", "3", "2"]);
    assert!(whole.name.ends_with("_TabPin2"), "{}", whole.name);
    let own = make(Form::Tab, &[("without", "")]).unwrap();
    assert_eq!(numbers(&own), ["1", "2", "3", "4"]);
    // Pads next to each other keep their distance.
    let areas: Vec<_> = dpak.pads.iter().map(|p| p.1).collect();
    let edge = |i: usize, side: f64| areas[i].at.0 + side * areas[i].size.0 / 2.0;
    assert!(edge(2, -1.0) - edge(0, 1.0) > 0.49, "{areas:?}");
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

#[test]
fn sides_can_have_places_without_a_pin() {
    let sot = |family, pins| {
        let answer = |key: &str| match key {
            "pins" => pins,
            "body" => "1.6 x 2.9",
            "span" => "2.8",
            "lead" => "0.3..0.6",
            "width" => "0.3..0.5",
            "pitch" => "0.95",
            _ => "",
        };
        Form::TwoSides.footprint(family, Density::default(), answer).unwrap()
    };
    // Where each pad is: its number, left or right, above or below.
    let places = |m: &ecad_package::Made| -> Vec<(String, i32, i32)> {
        let side = |v: f64| if v.abs() < 0.01 { 0 } else { v.signum() as i32 };
        m.pads.iter().map(|(n, a)| (n.clone(), side(a.at.0), side(a.at.1))).collect()
    };
    let of = |n: &str, x, y| (n.to_owned(), x, y);
    let five = sot("SOT-23", "5");
    let all = [of("1", -1, -1), of("2", -1, 0), of("3", -1, 1), of("4", 1, 1), of("5", 1, -1)];
    assert_eq!(places(&five), all);
    assert_eq!(places(&sot("SOT-23", "3")), [of("1", -1, -1), of("2", -1, 1), of("3", 1, 0)]);
    assert_eq!(five.name, "SOT-23-5_1.6x2.9mm_P0.95mm");
    assert_eq!(sot("SOT-23-5", "5").name, five.name);

    let numbers = |answers: &[_]| {
        let made = make(Form::TwoSides, answers).unwrap();
        made.pads.iter().map(|p| p.0.as_str()).collect::<Vec<_>>().join(" ")
    };
    let seven = [("pins", "7"), ("without", "7")];
    assert_eq!(numbers(&seven), "1 2 3 4 5 6 7");
    let skipping = [seven[0], seven[1], ("skip", "yes"), ("pad", "2 x 3")];
    assert_eq!(numbers(&skipping), "1 2 3 4 5 6 8 9");
}

#[test]
fn the_metal_is_one_with_a_row() {
    let made = make(Form::Joined, &[]).unwrap();
    let numbers: Vec<&str> = made.pads.iter().map(|p| p.0.as_str()).collect();
    assert_eq!(numbers, ["1", "2", "3", "4", "5", "6", "7", "8", "5"]);
    let span = |i: usize| {
        let a = made.pads[i].1;
        [a.at.0 - a.size.0 / 2.0, a.at.0 + a.size.0 / 2.0]
    };
    // The second row touches the metal, the first one doesn't.
    assert!(span(4)[0] < span(8)[1] && span(4)[1] > span(8)[1], "{:?} {:?}", span(4), span(8));
    assert!(span(8)[0] - span(0)[1] > 0.19, "{:?} {:?}", span(0), span(8));
    let one = make(Form::Joined, &[("joined", "5")]).unwrap();
    assert!(one.pads[4..].iter().all(|p| p.0 == "5"));
    assert!(make(Form::Joined, &[("pad", "5.2 x 3.9")]).is_err());
}
