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
    })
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
    ]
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
    for casing in all() {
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
    for casing in all() {
        for p in casing.solid(&["A1"]).pieces {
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
