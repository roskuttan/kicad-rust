//! Tidies pages made here and checks that nothing is connected differently.

use ecad_geom::{Pt, pt};
use ecad_neat::{FaultKind, faults, tidy};
use ecad_schematic::{Design, Nets, Page};
use ecad_sexpr::Style;
use rayon::prelude::*;
use std::collections::BTreeSet;
use std::fmt::Write;
use std::path::Path;

const LIB: &str = r##"(lib_symbols
 (symbol "T:R" (pin_numbers (hide yes)) (pin_names (offset 0)) (in_bom yes) (on_board yes)
  (property "Reference" "R" (at 2.032 0 90) (effects (font (size 1.27 1.27))))
  (property "Value" "R" (at 0 0 90) (effects (font (size 1.27 1.27))))
  (symbol "R_0_1" (rectangle (start -1.016 -2.54) (end 1.016 2.54) (stroke (width 0.254) (type default)) (fill (type none))))
  (symbol "R_1_1"
   (pin passive line (at 0 3.81 270) (length 1.27) (name "~" (effects (font (size 1.27 1.27)))) (number "1" (effects (font (size 1.27 1.27)))))
   (pin passive line (at 0 -3.81 90) (length 1.27) (name "~" (effects (font (size 1.27 1.27)))) (number "2" (effects (font (size 1.27 1.27)))))))
 (symbol "T:GND" (power) (pin_numbers (hide yes)) (pin_names (offset 0) (hide yes)) (in_bom yes) (on_board yes)
  (property "Reference" "#PWR" (at 0 -6.35 0) (hide yes) (effects (font (size 1.27 1.27))))
  (property "Value" "GND" (at 0 -3.81 0) (effects (font (size 1.27 1.27))))
  (symbol "GND_0_1" (polyline (pts (xy 0 0) (xy 0 -1.27) (xy 1.27 -1.27) (xy 0 -2.54) (xy -1.27 -1.27) (xy 0 -1.27)) (stroke (width 0) (type default)) (fill (type none))))
  (symbol "GND_1_1" (pin power_in line (at 0 0 270) (length 0) (name "~" (effects (font (size 1.27 1.27)))) (number "1" (effects (font (size 1.27 1.27))))))))"##;

/// A page that is written piece by piece. Places are in steps of 1.27 mm.
#[derive(Default)]
struct Sheet {
    text: String,
    count: usize,
}

impl Sheet {
    fn id(&mut self) -> String {
        self.count += 1;
        format!("00000000-0000-0000-0000-{:012}", self.count)
    }

    fn part(&mut self, lib: &str, name: &str, value: &str, x: f64, y: f64, angle: u32) {
        let id = self.id();
        let (x, y) = (x * 1.27, y * 1.27);
        let hide = if name.starts_with('#') { "(hide yes) " } else { "" };
        write!(
            self.text,
            r#"(symbol (lib_id "T:{lib}") (at {x:.4} {y:.4} {angle}) (unit 1) (uuid "{id}")
 (property "Reference" "{name}" (at {:.4} {y:.4} 0) {hide}(effects (font (size 1.27 1.27)) (justify left)))
 (property "Value" "{value}" (at {:.4} {:.4} 0) (effects (font (size 1.27 1.27)) (justify left)))
 (instances (project "t" (path "/10000000-0000-0000-0000-000000000000" (reference "{name}") (unit 1)))))
"#,
            x + 2.54, x + 2.54, y + 2.0
        )
        .unwrap();
    }

    fn wire(&mut self, a: (f64, f64), b: (f64, f64), style: &str) {
        let id = self.id();
        let [ax, ay, bx, by] = [a.0, a.1, b.0, b.1].map(|v| v * 1.27);
        writeln!(
            self.text,
            r#"(wire (pts (xy {ax:.4} {ay:.4}) (xy {bx:.4} {by:.4})) (stroke (width 0) (type {style})) (uuid "{id}"))"#
        )
        .unwrap();
    }

    fn design(&self) -> Design {
        let text = format!(
            r#"(kicad_sch (version 20250114) (generator "eeschema") (generator_version "9.0")
 (uuid "10000000-0000-0000-0000-000000000000") (paper "A4") {LIB}
{} (sheet_instances (path "/" (page "1"))))"#,
            self.text
        );
        Design::new(Path::new("t.kicad_sch"), Page::parse(text).unwrap())
    }
}

type Pins = Vec<(String, BTreeSet<String>)>;

fn nets(d: &Design) -> Pins {
    let pins = |n: &ecad_schematic::Net| {
        n.nodes.iter().map(|n| format!("{}.{}", n.reference, n.pin)).collect()
    };
    let mut all: Pins = Nets::new(d).all.iter().map(|n| (n.name.clone(), pins(n))).collect();
    all.sort();
    all
}

fn on([a, b]: [Pt; 2], p: Pt) -> bool {
    let (ax, ay, bx, by, x, y) =
        (a.x as i64, a.y as i64, b.x as i64, b.y as i64, p.x as i64, p.y as i64);
    (bx - ax) * (y - ay) == (by - ay) * (x - ax)
        && (ax.min(bx)..=ax.max(bx)).contains(&x)
        && (ay.min(by)..=ay.max(by)).contains(&y)
}

/// Pairs of pins that somebody would take for connected who joins all wires that touch.
/// This knows nothing of how the crate looks at a page.
fn seem_joined(d: &Design) -> BTreeSet<(String, String)> {
    let lines: Vec<[Pt; 2]> = d.page(0).lines.iter().map(|l| [l.from, l.to]).collect();
    let mut set: Vec<usize> = (0..lines.len()).collect();
    for i in 0..lines.len() {
        for j in 0..lines.len() {
            if on(lines[j], lines[i][0]) || on(lines[j], lines[i][1]) {
                let (a, b) = (set[i], set[j]);
                set.iter_mut().filter(|s| **s == a).for_each(|s| *s = b);
            }
        }
    }
    let mut pins: Vec<(String, Pt, Vec<usize>)> = Vec::new();
    for p in &d.parts {
        for q in d.pins(p) {
            let on_lines =
                (0..lines.len()).filter(|&i| on(lines[i], q.at)).map(|i| set[i]).collect();
            pins.push((format!("{}.{}", p.reference, q.pin.number), q.at, on_lines));
        }
    }
    let mut out = BTreeSet::new();
    for (a, at, x) in &pins {
        for (b, bt, y) in &pins {
            if a < b && (at == bt || x.iter().any(|s| y.contains(s))) {
                out.insert((a.clone(), b.clone()));
            }
        }
    }
    out
}

/// Tidies, checks everything that must hold on any page, and gives the design as it is then.
fn checked(mut d: Design, what: &str) -> Design {
    let (old, text, joined) = (nets(&d), d.pages[0].1.doc.write(Style::Normal), seem_joined(&d));
    let done = tidy(&mut d, 0).unwrap();
    assert_eq!(nets(&d), old, "{what}: other nets");
    let extra: Vec<_> = seem_joined(&d).difference(&joined).cloned().collect();
    assert!(extra.is_empty(), "{what}: these touch now: {extra:?}");
    assert!(done.after.score() <= done.before.score(), "{what}: harder to read");
    assert_eq!(faults(&d, 0).score(), done.after.score(), "{what}: not what it says");
    if !done.is_nothing() {
        let mut back = d.clone();
        assert_eq!(back.undo().map(|u| u.1).as_deref(), Some("Tidy up"), "{what}");
        assert_eq!(back.pages[0].1.doc.write(Style::Normal), text, "{what}: not one step to undo");
    }
    d
}

#[test]
fn random_circuits_stay_connected_as_they_were() {
    let mut seed = 0x9E37_79B9_7F4A_7C15u64;
    let mut dice = |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 20) % n
    };
    let circuits: Vec<Sheet> = (0..32)
        .map(|_| {
            let mut s = Sheet::default();
            let mut ends = Vec::new();
            for i in 0..12 {
                // Two of them may lie on each other, which is part of the test.
                let (x, y) = (20 + 2 * dice(40) as i32, 20 + 2 * dice(30) as i32);
                if i % 4 == 3 {
                    s.part("GND", &format!("#PWR{i}"), "GND", x.into(), y.into(), 0);
                    ends.push((x, y));
                } else if dice(2) == 0 {
                    s.part("R", &format!("R{i}"), "10k", x.into(), y.into(), 0);
                    ends.extend([(x, y - 3), (x, y + 3)]);
                } else {
                    s.part("R", &format!("R{i}"), "10k", x.into(), y.into(), 90);
                    ends.extend([(x - 3, y), (x + 3, y)]);
                }
            }
            for _ in 0..10 {
                let (a, b) = (
                    ends[dice(ends.len() as u64) as usize],
                    ends[dice(ends.len() as u64) as usize],
                );
                let f = |p: (i32, i32)| (f64::from(p.0), f64::from(p.1));
                let corner = (a.0, b.1);
                for (p, q) in [(a, corner), (corner, b)] {
                    if p != q {
                        s.wire(f(p), f(q), "default");
                    }
                }
            }
            s
        })
        .collect();
    let better = circuits.par_iter().enumerate().filter(|(i, s)| {
        let d = s.design();
        let before = faults(&d, 0).score();
        faults(&checked(d, &format!("circuit {i}")), 0).score() < before
    });
    let better = better.count();
    assert!(better >= 20, "only {better} of 32 got better");
}

/// Two resistors in a row with a ground symbol, the wires with needless bends.
fn crooked(style: &str, off: f64) -> Sheet {
    let mut s = Sheet::default();
    s.part("R", "R1", "10k", 40.0, 40.0, 0);
    s.part("R", "R2", "22k", 42.0 + off, 54.0, 0);
    s.part("GND", "#PWR1", "GND", 48.0, 56.0, 0);
    s.wire((40.0, 43.0), (40.0, 47.0), style);
    s.wire((40.0, 47.0), (42.0 + off, 47.0), "default");
    s.wire((42.0 + off, 47.0), (42.0 + off, 51.0), "default");
    s.wire((42.0 + off, 57.0), (42.0 + off, 60.0), "default");
    s.wire((42.0 + off, 60.0), (45.0, 60.0), style);
    s.wire((45.0, 60.0), (45.0, 56.0), "default");
    s.wire((45.0, 56.0), (48.0, 56.0), "default");
    s
}

#[test]
fn crooked_wires_get_straight() {
    // Old files say "solid" for some wires, and some parts lie a hair beside the grid.
    for (style, off) in [("default", 0.0), ("solid", 0.0), ("default", 0.01)] {
        let d = checked(crooked(style, off).design(), style);
        assert_eq!(faults(&d, 0).bends, 0, "{style} {off}");
        let at = |name: &str| d.symbol(d.parts.iter().find(|p| p.reference == name).unwrap()).at;
        let gap = at("#PWR1") - at("R2");
        assert!(gap.x.abs() < 100_000 && gap.y > 0, "ground is not below its part: {gap:?}");
    }
}

#[test]
fn tidying_again_changes_little() {
    let mut d = checked(crooked("default", 0.0).design(), "first");
    let again = tidy(&mut d, 0).unwrap();
    assert!(again.is_nothing(), "{again:?}");
}

#[test]
fn slanted_stubs_are_left_alone() {
    let mut s = Sheet::default();
    s.part("R", "R1", "10k", 40.0, 40.0, 0);
    s.part("R", "R2", "10k", 42.0, 50.0, 0);
    s.wire((40.0, 43.0), (40.0, 45.0), "default");
    s.wire((40.0, 45.0), (42.0, 47.0), "default");
    let d = checked(s.design(), "stub");
    let slanted = d.page(0).lines.iter().any(|l| l.to - l.from == pt(2_540_000, 2_540_000));
    assert!(slanted, "the stub is gone");
    assert_eq!(faults(&d, 0).count(FaultKind::SlantedWire), 0);
}
