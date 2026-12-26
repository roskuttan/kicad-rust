use super::*;
use std::collections::HashMap;

pub(crate) fn soic8() -> Casing {
    Casing::GullWing(GullWing {
        body: [3.9, 4.9],
        span: [6.0, 6.0],
        height: 1.75,
        standoff: 0.15,
        lead_width: 0.42,
        lead_length: 0.7,
        lead_thickness: 0.21,
        pins: Pins { rows: 4, columns: 0, pitch: 1.27, gaps: vec![] },
        middle: None,
        first: None,
    })
}

fn dip8() -> Dual {
    Dual {
        body: [6.35, 9.8],
        between: 7.62,
        height: 4.0,
        standoff: 0.5,
        lead_width: 0.46,
        lead_thickness: 0.25,
        pitch: 2.54,
        rows: 4,
    }
}

fn all() -> Vec<Casing> {
    let qfn = NoLead {
        body: [5.0, 5.0],
        height: 0.85,
        lead_width: 0.25,
        lead_length: 0.4,
        lead_thickness: 0.2,
        pins: Pins { rows: 8, columns: 8, pitch: 0.5, gaps: vec![] },
        middle: Some([3.45, 3.45]),
        is_joined: false,
        is_turned: false,
    };
    let bga = Balls {
        body: [8.0, 8.0],
        height: 1.2,
        standoff: 0.3,
        ball: 0.45,
        pitch: [0.8, 0.8],
        columns: 9,
        rows: 9,
        without: vec![(4, 4)],
    };
    let chip = |kind| Chip { kind, length: 1.6, width: 0.8, height: 0.5, contact: 0.3 };
    vec![
        soic8(),
        Casing::NoLead(qfn),
        Casing::Balls(bga),
        Casing::Chip(chip(ChipKind::Resistor)),
        Casing::Chip(chip(ChipKind::Capacitor)),
        Casing::Dual(dip8()),
        Casing::Header(Header { height: 8.5, pin: 0.64, pitch: 2.54, pins: [2, 5] }),
        Casing::Strip(Strip { height: 8.5, pin: 0.64, pitch: 2.54, pins: [1, 4] }),
        radio(Antenna::Printed, false),
        radio(Antenna::Chip, false),
        radio(Antenna::Patch, false),
        radio(Antenna::Socket, false),
        radio(Antenna::Pin, true),
    ]
}

fn radio(antenna: Antenna, is_open: bool) -> Casing {
    let reach = if matches!(antenna, Antenna::Printed | Antenna::Chip) { 6.0 } else { 0.0 };
    let (body, height, board) = ([18.0, 25.5], 3.1, 0.8);
    Casing::Radio(Radio { body, height, board, antenna, reach, mask: Mask::Blue, is_open })
}

/// Pads of a module: at its three edges, and one below it.
fn around() -> Vec<[P2; 2]> {
    let side = |x: f32| (0..14).map(move |i| [[x, 5.0 - i as f32 * 1.27], [0.75, 0.45]]);
    let below = (0..10).map(|i| [[i as f32 * 1.27 - 5.7, -12.7], [0.45, 0.75]]);
    side(-8.75).chain(side(8.75)).chain(below).chain([[[0.0, 0.0], [2.0, 2.0]]]).collect()
}

/// A module is as large as its maker says, with contacts and solder where the pads are.
#[test]
fn modules_stand_on_their_pads() {
    for antenna in [Antenna::Printed, Antenna::Chip, Antenna::Socket, Antenna::Pin] {
        let solid = radio(antenna, false).soldered(&["ESP32"], &around());
        let [low, high] = solid.bounds().unwrap();
        assert!((high[2] - 3.1).abs() < 0.01 && low[2] >= 0.0, "{low:?} {high:?}");
        // Solder goes on to the ends of the pads.
        assert!((high[0] - 9.49).abs() < 0.02 && (low[1] + 13.44).abs() < 0.02, "{low:?} {high:?}");
        assert!((high[1] - 12.75).abs() < 0.01);
        let gold = solid.pieces.iter().find(|p| p.material == GOLD).unwrap();
        for [at, _] in &around()[..38] {
            let near = |p: &[f32; 3]| (p[0] - at[0]).abs() < 1.0 && (p[1] - at[1]).abs() < 1.0;
            assert!(gold.points.iter().any(near), "nothing at {at:?}");
        }
    }
}

fn dpak() -> Tab {
    Tab {
        body: [6.1, 6.6],
        span: 9.9,
        out: 1.1,
        height: 2.3,
        standoff: 0.05,
        lead: [0.76, 1.5, 0.5],
        pitch: 2.29,
        rows: 3,
        cut: vec![2],
        tab: [5.4, 5.2],
    }
}

/// From TO-252 and SOT-223 to all kinds that stand upright.
fn power() -> Vec<Casing> {
    let bent = Tab {
        body: [3.5, 6.5],
        span: 7.0,
        out: 1.75,
        height: 1.7,
        lead: [0.7, 0.9, 0.28],
        cut: vec![],
        tab: [0.9, 3.0],
        ..dpak()
    };
    let upright = |back, body, height, pitch, behind| {
        let lead = [0.8, 0.5];
        Casing::Upright(Upright { back, body, height, lead, pitch, rows: 3, behind })
    };
    let flat = NoLead {
        body: [6.0, 5.0],
        height: 1.0,
        lead_width: 0.42,
        lead_length: 0.6,
        lead_thickness: 0.25,
        pins: Pins { rows: 4, columns: 0, pitch: 1.27, gaps: vec![] },
        middle: Some([3.6, 3.9]),
        is_joined: true,
        is_turned: false,
    };
    vec![
        Casing::Tab(dpak()),
        Casing::Tab(bent),
        upright(Back::Tab, [10.2, 4.5], 19.0, 2.54, 2.6),
        upright(Back::Plastic, [10.0, 4.5], 17.0, 2.54, 2.6),
        upright(Back::Plate, [15.9, 5.0], 25.0, 5.45, 2.4),
        upright(Back::Round, [4.8, 3.7], 8.0, 1.27, 1.4),
        Casing::NoLead(flat),
    ]
}

/// The leads of a transistor end on their pads, the tab too, and nothing stands out further.
#[test]
fn transistors_have_their_size() {
    let [low, high] = Casing::Tab(dpak()).solid(&["X"]).bounds().unwrap();
    assert!((high[0] - low[0] - 9.9).abs() < 0.02, "{low:?} {high:?}");
    assert!((high[0] - 4.15).abs() < 0.02 && (high[2] - 2.3).abs() < 0.02, "{high:?}");
    for casing in &power()[2..6] {
        let Casing::Upright(u) = casing else { unreachable!() };
        let [low, high] = casing.solid(&["X"]).bounds().unwrap();
        assert!((high[2] - u.height).abs() < 0.02, "{:?}: {high:?}", u.back);
        assert!((high[0] - low[0] - u.body[0]).abs() < 0.02, "{:?}: {low:?} {high:?}", u.back);
        assert!((high[1] - u.behind).abs() < 0.02, "{:?}: {high:?}", u.back);
        assert!(low[2] < -2.0, "its leads go through the board");
    }
}

/// A body has exactly the size that the datasheet gives.
#[test]
fn sizes_are_exact() {
    let sizes =
        [[6.0, 4.9, 1.75], [5.0, 5.0, 0.85], [8.0, 8.0, 1.2], [1.6, 0.8, 0.5], [1.6, 0.8, 0.5]];
    for (casing, size) in all().iter().zip(sizes) {
        let [low, high] = casing.solid(&["TEST"]).bounds().unwrap();
        assert!(low[2].abs() < 1e-3, "{casing:?} is at {}", low[2]);
        for i in 0..3 {
            let now = high[i] - low[i];
            assert!((now - size[i]).abs() < 0.013, "{casing:?}: {now} is not {}", size[i]);
        }
    }
}

/// What is written down says the same when it is read.
#[test]
fn words_keep_all() {
    for casing in all().into_iter().chain(power()) {
        assert_eq!(casing.to_string().parse(), Ok(casing));
    }
    for wrong in
        ["", "gull", "gull body=4x5", "resistor size=1x1xNaN contact=0.2", "flat body=9e9x1"]
    {
        assert!(wrong.parse::<Casing>().is_err(), "{wrong}");
    }
}

/// All triangles face the way that their normals say.
#[test]
fn faces_look_outwards() {
    for casing in all().into_iter().chain(power()) {
        for p in casing.soldered(&["A1"], &around()).pieces {
            for t in &p.triangles {
                let [a, b, c] = t.map(|i| p.points[i as usize]);
                let (u, v) = ([0, 1, 2].map(|i| b[i] - a[i]), [0, 1, 2].map(|i| c[i] - a[i]));
                let n = [
                    u[1] * v[2] - u[2] * v[1],
                    u[2] * v[0] - u[0] * v[2],
                    u[0] * v[1] - u[1] * v[0],
                ];
                let area = n.iter().map(|c| c * c).sum::<f32>().sqrt();
                if area < 1e-7 {
                    continue;
                }
                let m = p.normals[t[0] as usize];
                let same = (0..3).map(|i| n[i] * m[i]).sum::<f32>() / area;
                assert!(same > 0.3, "{:?}: {same} at {a:?}, {n:?} {m:?}", p.material);
            }
        }
    }
}

/// Leads have no holes: each edge of a closed surface belongs to two triangles.
#[test]
fn leads_are_closed() {
    let side = lead_side(1.9, 0.95, 3.0, 0.7, 0.21);
    let mut m = Mesh::default();
    m.strip(&Outline::polygon(&side), 0.42, 0.02, TIN, |p| p);
    let solid = m.done();
    let p = &solid.pieces[0];
    let key = |i: u32| p.points[i as usize].map(|c| (c * 1e4).round() as i32);
    let mut edges: HashMap<_, i32> = HashMap::new();
    for t in &p.triangles {
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            let (a, b) = (key(a), key(b));
            if a != b {
                *edges.entry((a.min(b), a.max(b))).or_default() += if a < b { 1 } else { -1 };
            }
        }
    }
    let open = edges.values().filter(|&&n| n != 0).count();
    assert_eq!(open, 0, "of {}", edges.len());
}

/// Leads through the board are where the footprint has its holes: from the first pin on.
#[test]
fn leads_meet_their_holes() {
    let solid = Casing::Dual(dip8()).solid(&[]);
    let [low, high] = solid.bounds().unwrap();
    assert!((high[2] - 4.0).abs() < 0.01 && low[2] < -3.0, "{low:?} {high:?}");
    let tin = solid.pieces.iter().find(|p| p.material == TIN).unwrap();
    for (x, y) in [0.0, 7.62].into_iter().flat_map(|x| (0..4).map(move |i| (x, i as f32 * -2.54))) {
        let near = |p: &&[f32; 3]| p[2] < -3.0 && (p[0] - x).abs() < 0.3 && (p[1] - y).abs() < 0.3;
        assert!(tin.points.iter().any(|p| near(&p)), "nothing at {x}, {y}");
    }
}

/// The answers for a footprint give the body too, once the height is known.
#[test]
fn footprints_have_a_body() {
    use ecad_package::{Density, Form};
    for form in Form::ALL {
        let get = |key: &str| {
            let field = form.fields().iter().find(|f| f.key == key);
            field.map_or("", |f| f.example)
        };
        let family = if form == Form::Chip { "R" } else { form.name() };
        let made = footprint(form, family, Density::default(), get).unwrap();
        let text = made.text.split("\"Body\" \"").nth(1).and_then(|t| t.split('"').next());
        let body: Casing = text.unwrap_or_else(|| panic!("{form:?}")).parse().unwrap();
        assert!(body.solid(&["X"]).bounds().is_some());
        let without = |key: &str| if key == "height" { "" } else { get(key) };
        let made = footprint(form, family, Density::default(), without).unwrap();
        assert!(!made.text.contains("\"Body\""));
    }
}

/// The wide lead of SOT-143 stands nearer to the middle, and the words say both.
#[test]
fn first_lead_and_turned_metal_stay_in_the_words() {
    let sot = "gull body=1.3x2.9 span=2.4x2.4 height=1.15 standoff=0.05 lead=0.4x0.4x0.12 \
               pitch=1.9 pins=2x0 first=0.825x0.2";
    let dfn =
        "flat body=1x1 height=0.4 lead=0.25x0.25x0.1 pitch=0.65 pins=2x0 middle=0.48x0.48 turned=1";
    for words in [sot, dfn] {
        let casing: Casing = words.parse().unwrap();
        assert_eq!(casing.to_string().parse::<Casing>().unwrap(), casing);
        let lines = casing.to_string();
        assert!(lines.contains("first=0.825x0.2") || lines.contains("turned=1"), "{lines}");
    }
}
