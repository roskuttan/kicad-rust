//! Compares results with those of KiCad 11's own code, point for point.
//!
//! `kicad.txt` holds a case on one line and KiCad's result on the next. A set is written as the
//! number of polygons, then for each the number of rings, then for each the number of points and
//! their coordinates. `POLY_CASES` names another file to check.

use ecad_geom::{Angle, Arc, Nm, Pt, pt};
use ecad_poly::*;
use std::str::{FromStr, SplitWhitespace};

struct Args<'a>(SplitWhitespace<'a>);

impl Args<'_> {
    fn get<T: FromStr>(&mut self) -> T {
        self.0.next().and_then(|w| w.parse().ok()).expect("a number")
    }

    fn int(&mut self) -> Nm {
        self.get()
    }

    fn point(&mut self) -> Pt {
        let x = self.get();
        pt(x, self.get())
    }

    fn corners(&mut self) -> Corners {
        match self.int() {
            0 => Corners::AllowAcute,
            1 => Corners::ChamferAcute,
            2 => Corners::RoundAcute,
            3 => Corners::ChamferAll,
            _ => Corners::RoundAll,
        }
    }

    fn fit(&mut self) -> Fit {
        if self.int() == 0 { Fit::Outside } else { Fit::Inside }
    }

    fn ring(&mut self) -> Ring {
        let mut ring: Ring = (0..self.int()).map(|_| self.point()).collect();
        // KiCad drops a repeated last point when it closes a ring.
        if ring.len() > 1 && ring.first() == ring.last() {
            ring.pop();
        }
        ring
    }

    fn set(&mut self) -> PolySet {
        let polygon = |args: &mut Self| {
            let holes = args.int() - 1;
            Polygon { outline: args.ring(), holes: (0..holes).map(|_| args.ring()).collect() }
        };
        PolySet { polygons: (0..self.int()).map(|_| polygon(self)).collect() }
    }

    fn result(&mut self) -> PolySet {
        let op: String = self.get();
        let combine: Option<fn(&mut PolySet, &PolySet)> = match op.as_str() {
            "union" => Some(PolySet::union),
            "subtract" => Some(PolySet::subtract),
            "intersect" => Some(PolySet::intersect),
            "xor" => Some(PolySet::xor),
            _ => None,
        };
        if let Some(combine) = combine {
            let mut a = self.set();
            combine(&mut a, &self.set());
            return a;
        }
        match op.as_str() {
            "simplify" => {
                let mut set = self.set();
                set.simplify();
                set
            }
            "fracture" | "unfracture" => {
                let mut set = self.set();
                set.fracture();
                if op == "unfracture" {
                    set.unfracture();
                }
                set
            }
            "inflate" => {
                let (amount, corners, error, join) =
                    (self.int(), self.corners(), self.int(), self.int());
                let mut set = self.set();
                if join == 0 {
                    set.inflate(amount, corners, error);
                } else {
                    set.inflate_joined(amount, corners, error);
                }
                set
            }
            "linked" => {
                let (amount, corners, error) = (self.int(), self.corners(), self.int());
                let mut set = self.set();
                set.inflate_fractured(amount, corners, error);
                set
            }
            "chain" => {
                let mut set = self.set();
                let tolerance = self.int();
                for ring in set.polygons.iter_mut().flat_map(Polygon::rings_mut) {
                    *ring = simplify_ring(ring, tolerance);
                }
                set
            }
            "circle" => circle(self.point(), self.int(), self.int(), self.fit()).into(),
            "oval" => oval(self.point(), self.point(), self.int(), self.int(), self.fit()),
            "ring" => ring(self.point(), self.int(), self.int(), self.int(), self.fit()),
            "arc" => {
                let along = Arc { start: self.point(), mid: self.point(), end: self.point() };
                arc(&along, self.int(), self.int(), self.fit())
            }
            "flat" => {
                let along = Arc { start: self.point(), mid: self.point(), end: self.point() };
                arc_points(&along, self.int(), self.int()).into()
            }
            "roundrect" => round_rect(self.point(), self.point(), self.int(), self.int()).into(),
            "trapezoid" => {
                let (center, size, turn) = (self.point(), self.point(), Angle(self.get()));
                trapezoid(center, size, turn, self.point(), self.int(), self.int(), self.fit())
                    .into()
            }
            "rect" => {
                let (center, size, turn) = (self.point(), self.point(), Angle(self.get()));
                let (radius, chamfer, corners) = (self.int(), self.get(), self.int());
                // KiCad's bits: top left, top right, bottom left, bottom right.
                let cut = [1, 2, 8, 4].map(|bit| corners & bit != 0);
                let look = CornerSet { radius, chamfer, cut };
                rect(center, size, turn, &look, self.int(), self.int(), self.fit()).into()
            }
            other => panic!("unknown case {other}"),
        }
    }
}

#[test]
fn same_points_as_kicad() {
    let path = std::env::var("POLY_CASES").unwrap_or_else(|_| "tests/kicad.txt".into());
    let text = std::fs::read_to_string(path).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    let (mut wrong, mut count) = (Vec::new(), 0);
    for case in lines.chunks_exact(2) {
        let ours = Args(case[0].split_whitespace()).result();
        let theirs = Args(case[1].split_whitespace()).set();
        count += 1;
        if ours != theirs {
            wrong.push(format!("{}\n  ours   {ours:?}\n  KiCad's {theirs:?}", case[0]));
        }
    }
    assert!(count > 0);
    if !wrong.is_empty() {
        let kinds: Vec<&str> = wrong.iter().filter_map(|w| w.split(' ').next()).collect();
        let mut names = kinds.clone();
        names.sort_unstable();
        names.dedup();
        for name in names {
            println!("{name}: {}", kinds.iter().filter(|k| **k == name).count());
            let shortest = wrong.iter().filter(|w| w.starts_with(name)).min_by_key(|w| w.len());
            println!("{}", shortest.unwrap());
        }
        panic!("{} of {count} differ", wrong.len());
    }
}
