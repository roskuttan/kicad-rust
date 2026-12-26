//! The sizes of packages that a standard fixes (JEDEC). Many data sheets only name the package.

use crate::outline::Outline;
use crate::sold::Sold;
use ecad_package::{Form, Size};
use std::collections::BTreeMap;

struct Standard {
    /// The number of the standard.
    name: &'static str,
    families: &'static [&'static str],
    form: Form,
    /// Across: the body, and from tip to tip.
    body: [f64; 2],
    span: [f64; 2],
    pitch: f64,
    width: [f64; 2],
    lead: [f64; 2],
    thick: [f64; 2],
    gap: [f64; 2],
    height: f64,
    /// Number of pins and length of the body, as it is usually, and how much it can be off.
    lengths: &'static [(u32, f64)],
    off: f64,
}

const TWO: Form = Form::TwoSides;

const ALL: [Standard; 14] = [
    Standard {
        name: "MO-194",
        families: &["TVSOP"],
        form: TWO,
        body: [4.3, 4.5],
        span: [6.2, 6.6],
        pitch: 0.4,
        width: [0.13, 0.23],
        lead: [0.45, 0.75],
        thick: [0.09, 0.2],
        gap: [0.05, 0.15],
        height: 1.2,
        lengths: &[(14, 3.6), (16, 3.6), (20, 5.0), (24, 5.0), (48, 9.7), (56, 11.3)],
        off: 0.1,
    },
    Standard {
        name: "MS-012",
        families: &["SOIC", "SOP"],
        form: TWO,
        body: [3.8, 4.0],
        span: [5.8, 6.2],
        pitch: 1.27,
        width: [0.31, 0.51],
        lead: [0.4, 1.27],
        thick: [0.17, 0.25],
        gap: [0.1, 0.25],
        height: 1.75,
        lengths: &[(8, 4.9), (14, 8.65), (16, 9.9)],
        off: 0.1,
    },
    Standard {
        name: "MS-013",
        families: &["SOIC", "SOP"],
        form: TWO,
        body: [7.4, 7.6],
        span: [10.0, 10.6],
        pitch: 1.27,
        width: [0.31, 0.51],
        lead: [0.4, 1.27],
        thick: [0.2, 0.33],
        gap: [0.1, 0.3],
        height: 2.65,
        lengths: &[(16, 10.3), (18, 11.55), (20, 12.8), (24, 15.4), (28, 17.9)],
        off: 0.1,
    },
    Standard {
        name: "MO-153",
        families: &["TSSOP"],
        form: TWO,
        body: [4.3, 4.5],
        span: [6.2, 6.6],
        pitch: 0.65,
        width: [0.19, 0.3],
        lead: [0.45, 0.75],
        thick: [0.09, 0.2],
        gap: [0.05, 0.15],
        height: 1.2,
        lengths: &[(8, 3.0), (14, 5.0), (16, 5.0), (20, 6.5), (24, 7.8), (28, 9.7)],
        off: 0.1,
    },
    Standard {
        name: "MO-153",
        families: &["TSSOP"],
        form: TWO,
        body: [6.0, 6.2],
        span: [7.9, 8.3],
        pitch: 0.5,
        width: [0.17, 0.27],
        lead: [0.45, 0.75],
        thick: [0.09, 0.2],
        gap: [0.05, 0.15],
        height: 1.2,
        lengths: &[(48, 12.5), (56, 14.0), (64, 17.0)],
        off: 0.1,
    },
    Standard {
        name: "MO-187",
        families: &["MSOP"],
        form: TWO,
        body: [2.9, 3.1],
        span: [4.75, 5.05],
        pitch: 0.65,
        width: [0.22, 0.38],
        lead: [0.4, 0.8],
        thick: [0.08, 0.23],
        gap: [0.0, 0.15],
        height: 1.1,
        lengths: &[(8, 3.0)],
        off: 0.1,
    },
    Standard {
        name: "MO-187",
        families: &["MSOP"],
        form: TWO,
        body: [2.9, 3.1],
        span: [4.75, 5.05],
        pitch: 0.5,
        width: [0.17, 0.27],
        lead: [0.4, 0.8],
        thick: [0.08, 0.23],
        gap: [0.0, 0.15],
        height: 1.1,
        lengths: &[(10, 3.0)],
        off: 0.1,
    },
    Standard {
        name: "MO-137",
        families: &["QSOP"],
        form: TWO,
        body: [3.8, 4.0],
        span: [5.8, 6.2],
        pitch: 0.635,
        width: [0.2, 0.3],
        lead: [0.41, 1.27],
        thick: [0.18, 0.25],
        gap: [0.1, 0.25],
        height: 1.75,
        lengths: &[(16, 4.9), (20, 8.65), (24, 8.65), (28, 9.9)],
        off: 0.1,
    },
    Standard {
        name: "MO-150",
        families: &["SSOP"],
        form: TWO,
        body: [5.0, 5.6],
        span: [7.4, 8.2],
        pitch: 0.65,
        width: [0.22, 0.38],
        lead: [0.55, 0.95],
        thick: [0.09, 0.25],
        gap: [0.05, 0.21],
        height: 2.0,
        lengths: &[(14, 6.2), (16, 6.2), (20, 7.2), (24, 8.2), (28, 10.2)],
        off: 0.3,
    },
    Standard {
        name: "MO-118",
        families: &["SSOP"],
        form: TWO,
        body: [7.4, 7.6],
        span: [10.03, 10.67],
        pitch: 0.635,
        width: [0.2, 0.34],
        lead: [0.51, 1.02],
        thick: [0.13, 0.25],
        gap: [0.2, 0.4],
        height: 2.79,
        lengths: &[(48, 15.88), (56, 18.42)],
        off: 0.13,
    },
    Standard {
        name: "MO-178",
        families: &["SOT-23", "SOT23"],
        form: TWO,
        body: [1.5, 1.7],
        span: [2.6, 3.0],
        pitch: 0.95,
        width: [0.3, 0.5],
        lead: [0.3, 0.6],
        thick: [0.08, 0.22],
        gap: [0.0, 0.15],
        height: 1.45,
        lengths: &[(5, 2.9), (6, 2.9)],
        off: 0.1,
    },
    Standard {
        name: "MO-203",
        families: &["SC-70", "SC70"],
        form: TWO,
        body: [1.15, 1.35],
        span: [1.8, 2.4],
        pitch: 0.65,
        width: [0.15, 0.3],
        lead: [0.26, 0.46],
        thick: [0.08, 0.22],
        gap: [0.0, 0.1],
        height: 1.1,
        lengths: &[(5, 2.0), (6, 2.0)],
        off: 0.15,
    },
    Standard {
        name: "MS-001",
        families: &["PDIP", "DIP"],
        form: Form::Through,
        body: [6.1, 7.11],
        span: [7.62, 7.62],
        pitch: 2.54,
        width: [0.36, 0.56],
        lead: [2.92, 3.81],
        thick: [0.2, 0.36],
        gap: [0.38, 0.38],
        height: 5.33,
        lengths: &[(8, 9.5), (14, 19.1), (16, 19.1), (18, 22.9), (20, 25.9)],
        off: 0.5,
    },
    Standard {
        name: "MS-011",
        families: &["PDIP", "DIP"],
        form: Form::Through,
        body: [12.32, 14.73],
        span: [15.24, 15.24],
        pitch: 2.54,
        width: [0.36, 0.56],
        lead: [2.92, 5.08],
        thick: [0.2, 0.38],
        gap: [0.39, 0.39],
        height: 6.35,
        lengths: &[(28, 37.4), (40, 51.75)],
        off: 1.5,
    },
];

/// The package of a family with so many pins, if a standard has exactly one.
pub fn find(family: &str, pins: u32) -> Option<Outline> {
    let fits =
        |s: &&Standard| s.families.contains(&family) && s.lengths.iter().any(|(n, _)| *n == pins);
    let mut all = ALL.iter().filter(fits);
    // 16 pins come in a narrow and in a wide SOIC.
    let (s, None) = (all.next()?, all.next()) else { return None };
    let (_, long) = s.lengths.iter().find(|(n, _)| *n == pins)?;
    let mut out = with(s, family, pins, *long);
    out.doubts.push(format!(
        "the sheet has no sizes, so those of the standard JEDEC {} were taken",
        s.name
    ));
    Some(out)
}

/// The package that a maker's list describes: the body and the pitch are from there, and what the
/// list leaves out is from the standard with that body.
pub fn sized(sold: &Sold) -> Option<Outline> {
    let (family, form) = crate::outline::family(&sold.kind)?;
    let (long, wide, pins) = (sold.length, sold.width, sold.pins);
    if !(long > 0.0 && wide > 0.0 && sold.pitch > 0.0 && pins > 2) {
        return None;
    }
    if form == Form::FourSides {
        return flat(family, sold);
    }
    let near = |a: f64, b: f64, room: f64| (a - b).abs() < room;
    // A short part can be wider than it is long.
    let fits = |s: &&Standard| {
        let body = (s.body[0] + s.body[1]) / 2.0;
        let usual = s.lengths.iter().find(|l| l.0 == pins);
        let is_body = |across: f64, along: f64| {
            near(across, body, 0.16) && usual.is_none_or(|l| near(along, l.1, s.off + 0.35))
        };
        s.form == form
            && near(sold.pitch, s.pitch, 0.04)
            && (is_body(wide, long) || is_body(long, wide))
    };
    let mut all = ALL.iter().filter(fits);
    let (s, None) = (all.next()?, all.next()) else { return None };
    let along = if near(wide, (s.body[0] + s.body[1]) / 2.0, 0.16) { long } else { wide };
    let row = f64::from(pins.div_ceil(2) - 1) * s.pitch;
    (pins % 2 == 0 && row < along && along - row < 3.5 * s.pitch + 1.0)
        .then(|| with(s, family, pins, along))
}

/// A flat package with leads at four sides, by JEDEC MS-026.
fn flat(family: &str, sold: &Sold) -> Option<Outline> {
    let width = match (sold.pitch * 100.0).round() as u32 {
        40 => [0.13, 0.23],
        50 => [0.17, 0.27],
        65 => [0.22, 0.38],
        80 => [0.30, 0.45],
        100 => [0.35, 0.50],
        _ => return None,
    };
    // Thicker ones are older and have longer leads.
    if sold.height > 1.7 || !sold.pins.is_multiple_of(4) || sold.length != sold.width {
        return None;
    }
    let row = f64::from(sold.pins / 4 - 1) * sold.pitch;
    if row > sold.width - 0.8 || sold.width - row > 4.5 {
        return None;
    }
    let size = |[min, max]: [f64; 2]| Size::between(min, max);
    let (body, span) = (Size::exact(sold.width), Size::exact(sold.width + 2.0));
    let sizes = [
        ("body", vec![body; 2]),
        ("span", vec![span; 2]),
        ("pitch", vec![Size::exact(sold.pitch)]),
        ("width", vec![size(width)]),
        ("lead", vec![size([0.45, 0.75])]),
        ("thick", vec![size([0.09, 0.2])]),
        ("gap", vec![size([0.05, 0.15])]),
        (
            "height",
            vec![Size::exact(if sold.height > 0.0 && sold.height < 1.3 { 1.2 } else { 1.6 })],
        ),
    ];
    Some(Outline {
        family: family.to_owned(),
        title: "JEDEC MS-026".to_owned(),
        code: sold.code.clone(),
        pins: sold.pins,
        form: Form::FourSides,
        letters: BTreeMap::new(),
        sizes: sizes.into(),
        doubts: Vec::new(),
        page: 0,
    })
}

fn with(s: &Standard, family: &str, pins: u32, long: f64) -> Outline {
    let size = |[min, max]: [f64; 2]| Size::between(min, max);
    let mut sizes: BTreeMap<&'static str, Vec<Size>> = BTreeMap::new();
    sizes.insert("body", vec![size(s.body), Size::within(long, s.off)]);
    sizes.insert("pitch", vec![Size::exact(s.pitch)]);
    sizes.insert("height", vec![Size::exact(s.height)]);
    if s.form == Form::Through {
        sizes.insert("between", vec![size(s.span)]);
        sizes.insert("lead", vec![Size::exact(s.width[1].hypot(s.thick[1]))]);
    } else {
        sizes.insert("span", vec![size(s.span)]);
        sizes.insert("width", vec![size(s.width)]);
        sizes.insert("lead", vec![size(s.lead)]);
        sizes.insert("thick", vec![size(s.thick)]);
        sizes.insert("gap", vec![size(s.gap)]);
    }
    Outline {
        family: family.to_owned(),
        title: format!("JEDEC {}", s.name),
        code: String::new(),
        pins,
        form: s.form,
        letters: BTreeMap::new(),
        sizes,
        doubts: Vec::new(),
        page: 0,
    }
}
