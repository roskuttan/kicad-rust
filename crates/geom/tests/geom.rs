use ecad_geom::*;

#[test]
fn reads_lengths_exactly() {
    for (s, v) in [
        ("0", 0),
        ("-0", 0),
        ("1.5", 1_500_000),
        ("-.25", -250_000),
        ("+3.", 3_000_000),
        ("0.000001", 1),
        ("2147.483647", i32::MAX),
        ("9999", i32::MAX),
        ("-1e4", i32::MIN),
        ("1e-3", 1000),
        ("0.0000005", 1),
        ("-0.0000005", -1),
        ("1.12345649", 1_123_456),
    ] {
        assert_eq!(parse_mm(s), Some(v), "{s}");
    }
    for s in ["", "-", ".", "nan", "inf", "1.2.3", "1mm", "yes"] {
        assert_eq!(parse_mm(s), None, "{s}");
    }
}

#[test]
fn writes_what_it_reads() {
    // A coarse prime step reaches every digit pattern without visiting 4 billion values.
    let mut v = i32::MIN as i64;
    while v <= i32::MAX as i64 {
        let s = format_mm(v as i32);
        assert_eq!(parse_mm(&s), Some(v as i32), "{s}");
        // KiCad reads through f64. Both must agree.
        assert_eq!(round(s.parse::<f64>().unwrap() * 1e6), v as i32, "{s}");
        v += 99_991;
    }
}

#[test]
fn quarter_turns_are_exact() {
    let p = pt(3, 5);
    assert_eq!(p.rotated(Angle(90.0)), pt(5, -3));
    assert_eq!(p.rotated(Angle(-90.0)), pt(-5, 3));
    assert_eq!(p.rotated(Angle(540.0)), pt(-3, -5));
    assert_eq!(p.rotated(Angle(360.0)), p);
}

#[test]
fn transform_inverts() {
    let t = Transform {
        translate: pt(100 * MM, -7 * MM),
        rotate: Angle(33.3),
        scale: (2.0, 0.5),
    };
    let p = pt(12_345_678, -9_876_543);
    let q = t.invert(t.apply(p));
    assert!((q.x - p.x).abs() <= 2 && (q.y - p.y).abs() <= 2, "{q:?}");
}

#[test]
fn arcs() {
    // Far from the origin, where a naive circle formula loses precision.
    let o = pt(1_500_000_000, 1_500_000_000);
    let arc = Arc {
        start: o + pt(MM, 0),
        mid: o + pt(0, MM),
        end: o + pt(-MM, 0),
    };
    let c = arc.circle().unwrap();
    assert!((c.center - o.vec()).length() < 1e-3);
    assert!((c.radius - 1e6).abs() < 1e-3);
    assert!((c.sweep - std::f64::consts::PI).abs() < 1e-9);
    assert_eq!(
        arc.bounds(),
        Rect {
            min: o + pt(-MM, 0),
            max: o + pt(MM, MM)
        }
    );
    let back = Arc {
        start: arc.end,
        end: arc.start,
        ..arc
    };
    assert!(back.circle().unwrap().sweep < 0.0);
    assert_eq!(back.bounds(), arc.bounds());
    for w in arc.points(1000.0).windows(2) {
        let mid = Vec2::new(
            (w[0].x as f64 + w[1].x as f64) / 2.0,
            (w[0].y as f64 + w[1].y as f64) / 2.0,
        );
        assert!(c.radius - (mid - c.center).length() <= 1002.0);
    }
    let flat = Arc {
        start: pt(0, 0),
        mid: pt(5, 5),
        end: pt(10, 10),
    };
    assert_eq!(flat.points(1.0), [pt(0, 0), pt(10, 10)]);
}

#[test]
fn chains_keep_arcs_in_place() {
    let mut c = Chain::default();
    c.push(pt(0, 0));
    c.push(pt(MM, 0));
    c.push_arc(Arc {
        start: pt(MM, 0),
        mid: pt(2 * MM, MM),
        end: pt(MM, 2 * MM),
    });
    c.push(pt(0, 2 * MM));
    assert_eq!(c.points().len(), 4);
    assert_eq!(c.arc_count(), 1);
    assert_eq!(
        c.bounds(),
        Rect {
            min: pt(0, 0),
            max: pt(2 * MM, 2 * MM)
        }
    );
    let flat = c.flat(1000.0);
    assert!(flat.len() > 10);
    assert_eq!((flat[1], *flat.last().unwrap()), (pt(MM, 0), pt(0, 2 * MM)));
}
