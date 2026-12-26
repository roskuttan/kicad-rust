use ecad_package::{Density, Form, Package, Pins, Size, row_name};

fn size(text: &str) -> Size {
    text.parse().unwrap()
}

fn qfn() -> Package {
    Package::NoLead {
        name: "QFN".into(),
        body: [size("5"), size("5")],
        lead_length: [size("0.3..0.5"); 2],
        lead_width: size("0.18..0.3"),
        inset: Size::default(),
        pitch: 0.5,
        pins: Pins { rows: 8, columns: 8, ..Pins::default() },
        middle: Some([size("3.1"), size("3.1")]),
        is_turned: false,
    }
}

fn header() -> Package {
    Package::Through {
        name: "PinHeader".into(),
        body: [size("5.08"), size("10.16")],
        lead: 0.8,
        pitch: 2.54,
        rows: 4,
        between: Some(2.54),
        in_pairs: true,
    }
}

#[test]
fn sizes_are_read_as_datasheets_write_them() {
    for (text, min, nominal, max) in [
        ("3.9", 3.9, 3.9, 3.9),
        ("3.8 .. 4.0", 3.8, 3.9, 4.0),
        ("3.8...3.95...4.0 mm", 3.8, 3.95, 4.0),
        ("3.9±0.1", 3.8, 3.9, 4.0),
        ("3,9 +/- 0,1", 3.8, 3.9, 4.0),
        ("3.8–4.0", 3.8, 3.9, 4.0),
        ("3.9 +0.1 -0.2", 3.7, 3.9, 4.0),
        ("3.9-0.2+0.1", 3.7, 3.9, 4.0),
    ] {
        let s = size(text);
        let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
        assert!(near(s.min, min) && near(s.nominal, nominal) && near(s.max, max), "{text}: {s:?}");
    }
    for text in ["", "x", "4..3", "-1", "1..2..3..4", "NaN", "inf", "3-4", "3+1+1"] {
        assert!(text.parse::<Size>().is_err(), "{text}");
    }
}

#[test]
fn pins_are_counted_against_the_clock() {
    let made = qfn().footprint(Density::Nominal).unwrap();
    assert_eq!(made.name, "QFN-32-1EP_5x5mm_P0.5mm_EP3.1x3.1mm");
    assert_eq!(made.pads.len(), 33);
    let at = |n: usize| made.pads[n - 1].1.at;
    assert!(at(1).0 < 0.0 && at(1).1 < 0.0 && at(8).1 > 0.0);
    assert!(at(9).0 < 0.0 && at(9).1 > 0.0 && at(17).0 > 0.0 && at(17).1 > 0.0);
    assert!(at(25).0 > 0.0 && at(25).1 < 0.0);
    assert_eq!(at(33), (0.0, 0.0));
}

#[test]
fn headers_are_counted_in_pairs() {
    let made = header().footprint(Density::Nominal).unwrap();
    assert_eq!(made.pads[0].1.at, (0.0, 0.0));
    assert_eq!(made.pads[1].1.at, (2.54, 0.0));
    assert_eq!(made.pads[2].1.at, (0.0, 2.54));
    assert!(made.text.contains("(drill 1)"));
}

#[test]
fn rows_of_balls_have_letters() {
    let names: Vec<String> = [0, 7, 8, 19, 20, 39, 40].into_iter().map(row_name).collect();
    assert_eq!(names, ["A", "H", "J", "Y", "AA", "AY", "BA"]);
}

#[test]
fn slips_are_explained() {
    let Package::NoLead { name, body, lead_length, lead_width, inset, middle, .. } = qfn() else {
        unreachable!()
    };
    let with = |pitch, rows| Package::NoLead {
        name: name.clone(),
        body,
        lead_length,
        lead_width,
        inset,
        pitch,
        pins: Pins { rows, columns: 8, ..Pins::default() },
        middle,
        is_turned: false,
    };
    for package in
        [with(0.2, 8), with(0.5, 40), with(0.0, 8), with(f64::NAN, 8), with(0.5, u32::MAX)]
    {
        let e = package.footprint(Density::Nominal).unwrap_err();
        assert!(e.0.ends_with('.'), "{e}");
    }
}

/// Density changes the pads, never the numbers.
#[test]
fn more_solder_means_larger_pads() {
    let length = |d| qfn().footprint(d).unwrap().pads[0].1.size.0;
    assert!(length(Density::Least) < length(Density::Nominal));
    assert!(length(Density::Nominal) < length(Density::Most));
}

#[test]
fn the_height_is_written_down() {
    let made = qfn().footprint(Density::Nominal).unwrap();
    let with = made.clone().with_height(0.85).unwrap();
    let doc = ecad_sexpr::Doc::parse(with.text.as_str()).unwrap();
    let fields: Vec<_> = doc
        .find_all(doc.root(), "property")
        .map(|p| [0, 1].map(|i| doc.text(doc.arg(p, i).unwrap()).into_owned()))
        .collect();
    assert!(fields.contains(&["Height".to_owned(), "0.85mm".to_owned()]), "{fields:?}");
    assert_eq!(with.pads, made.pads);
    assert!(made.with_height(0.0).is_err());
}

/// SOT-143, sizes of JEDEC TO-253: the first lead is twice as wide and stands a little inwards.
#[test]
fn a_wide_first_lead_stands_nearer_to_the_middle() {
    let answers = [
        ("pins", "4"),
        ("body", "1.2..1.4 x 2.8..3"),
        ("span", "2.25..2.55"),
        ("lead", "0.3..0.5"),
        ("width", "0.3..0.5"),
        ("pitch", "1.9"),
        ("first", "0.75..0.9 x 0.2"),
    ];
    let get = |key: &str| answers.iter().find(|a| a.0 == key).map_or("", |a| a.1);
    let made = Form::TwoSides.footprint("SOT-143", Density::Nominal, get).unwrap();
    let ys: Vec<f64> = made.pads.iter().map(|p| p.1.at.1).collect();
    assert_eq!(ys, [-0.75, 0.95, 0.95, -0.95]);
    let wide: Vec<f64> = made.pads.iter().map(|p| p.1.size.1).collect();
    assert!((wide[0] - wide[1] - 0.425).abs() < 1e-9 && wide[1] == wide[2], "{wide:?}");
    // The outer edges are nearly in one line, as those of the leads are.
    let edge = |i: usize| ys[i].abs() + wide[i] / 2.0;
    assert!((edge(0) - edge(3)).abs() < 0.03, "{} {}", edge(0), edge(3));
}

/// DFN of 1 x 1 mm: four contacts around a square that stands on its corner.
#[test]
fn contacts_make_room_for_turned_metal() {
    let make = |pad: &'static str| {
        let answers = [
            ("pins", "4"),
            ("body", "1 x 1"),
            ("lead", "0.2..0.3"),
            ("width", "0.2..0.3"),
            ("pitch", "0.65"),
            ("pad", pad),
            ("turned", "yes"),
        ];
        let get = move |key: &str| answers.iter().find(|a| a.0 == key).map_or("", |a| a.1);
        Form::NoLeadTwo.footprint("DFN", Density::Nominal, get)
    };
    let made = make("0.48 x 0.48").unwrap();
    assert_eq!(made.pads.len(), 5);
    assert!(made.text.contains("(at 0 0 45)"), "{}", made.text);
    assert_eq!(made.text.matches("gr_poly").count(), 4, "{}", made.text);
    assert!(make("0.9 x 0.9").is_err());
}
