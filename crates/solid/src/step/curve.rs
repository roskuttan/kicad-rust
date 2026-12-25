//! Points along the edges of a face.

use super::file::{Entity, File, Value};
use super::placement::{Placement, Units};
use crate::Fineness;
use std::f64::consts::TAU;

pub type Vector = [f64; 3];

/// Reads a point in millimetres.
fn point(file: &File, id: u64, units: &Units) -> Option<Vector> {
    let e = file.entity(id)?;
    let list = e.get("CARTESIAN_POINT")?.get(1)?.list();
    let at = |i: usize| list.get(i).and_then(Value::number).map(|v| v * units.length);
    Some([at(0)?, at(1)?, at(2)?])
}

/// The points of a loop in order, the first not repeated at the end.
pub fn ring(file: &File, id: u64, units: &Units, fineness: &Fineness) -> Option<Vec<Vector>> {
    let e = file.entity(id)?;
    if let Some(v) = e.get("POLY_LOOP") {
        return v.get(1)?.ids().map(|p| point(file, p, units)).collect();
    }
    let mut out: Vec<Vector> = Vec::new();
    for edge in e.get("EDGE_LOOP")?.get(1)?.ids() {
        let e = file.entity(edge)?;
        let v = e.get("ORIENTED_EDGE")?;
        let mut points = edge_points(file, v.get(3)?.id()?, units, fineness)?;
        if v.get(4) == Some(&Value::Word("F")) {
            points.reverse();
        }
        points.pop();
        out.extend(points);
    }
    Some(out)
}

/// From the start of an edge to its end.
fn edge_points(file: &File, id: u64, units: &Units, fineness: &Fineness) -> Option<Vec<Vector>> {
    let e = file.entity(id)?;
    let v = e.get("EDGE_CURVE")?;
    let corner = |i: usize| {
        let vertex = file.entity(v.get(i)?.id()?)?;
        point(file, vertex.get("VERTEX_POINT")?.get(1)?.id()?, units)
    };
    let (start, end) = (corner(1)?, corner(2)?);
    let forward = v.get(4) != Some(&Value::Word("F"));
    let (a, b) = if forward { (start, end) } else { (end, start) };
    let mut points = between(file, v.get(3)?.id()?, a, b, units, fineness, 0);
    if !forward {
        points.reverse();
    }
    Some(points)
}

/// Along a curve in its own direction. Kinds that are not known here become straight lines.
fn between(
    file: &File,
    curve: u64,
    a: Vector,
    b: Vector,
    units: &Units,
    fineness: &Fineness,
    depth: u32,
) -> Vec<Vector> {
    let straight = vec![a, b];
    let Some(e) = file.entity(curve).filter(|_| depth < 5) else { return straight };
    let round = e.get("CIRCLE").map(|v| (v, 2)).or_else(|| e.get("ELLIPSE").map(|v| (v, 3)));
    if let Some((v, second)) = round {
        let place = v.get(1).and_then(|p| Placement::read(file, p.id()?, units));
        let radius = |i: usize| v.get(i).and_then(Value::number).map(|r| r * units.length);
        let (Some(place), Some(r1), Some(r2)) = (place, radius(2), radius(second)) else {
            return straight;
        };
        let angle = |p| {
            let p = place.inside(p);
            (p[1] / r2).atan2(p[0] / r1)
        };
        let (from, to) = (angle(a), angle(b));
        let mut turn = (to - from).rem_euclid(TAU);
        if turn < 1e-7 || distance(a, b) < 1e-7 {
            turn = TAU;
        }
        let steps = (turn / step(r1.max(r2), fineness)).ceil().max(1.0) as usize;
        let mut out = vec![a];
        for i in 1..steps {
            let (sin, cos) = (from + turn * i as f64 / steps as f64).sin_cos();
            out.push(place.point([r1 * cos, r2 * sin, 0.0]));
        }
        out.push(b);
        return out;
    }
    for wrapped in ["SURFACE_CURVE", "SEAM_CURVE", "INTERSECTION_CURVE", "TRIMMED_CURVE"] {
        if let Some(inner) = e.get(wrapped).and_then(|v| v.get(1)?.id()) {
            return between(file, inner, a, b, units, fineness, depth + 1);
        }
    }
    match Spline::read(file, &e, units) {
        Some(s) => s.between(a, b),
        None => straight,
    }
}

/// The angle between two points on a circle.
pub fn step(radius: f64, fineness: &Fineness) -> f64 {
    let flat = 2.0 * (1.0 - (fineness.distance / radius.abs().max(1e-9)).min(0.5)).acos();
    flat.min(fineness.angle).max(0.02)
}

fn distance(a: Vector, b: Vector) -> f64 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f64>().sqrt()
}

struct Spline {
    degree: usize,
    /// With their weights.
    poles: Vec<[f64; 4]>,
    /// Each as often as it counts.
    knots: Vec<f64>,
}

impl Spline {
    fn read(file: &File, e: &Entity, units: &Units) -> Option<Spline> {
        let alone = e.get("B_SPLINE_CURVE_WITH_KNOTS")?;
        // In a complex record each part has only its own values.
        let (curve, own) = match e.get("B_SPLINE_CURVE") {
            Some(curve) => (curve, alone),
            None => (alone.get(1..)?, alone.get(6..)?),
        };
        let degree = curve.first()?.number()? as usize;
        let weights = e.get("RATIONAL_B_SPLINE_CURVE").and_then(|v| v.first());
        let weights: Vec<f64> =
            weights.map_or(Vec::new(), |w| w.list().iter().filter_map(Value::number).collect());
        let poles: Vec<[f64; 4]> = curve
            .get(1)?
            .ids()
            .enumerate()
            .map(|(i, p)| {
                let [x, y, z] = point(file, p, units)?;
                Some([x, y, z, weights.get(i).copied().unwrap_or(1.0)])
            })
            .collect::<Option<_>>()?;
        let times = own.first()?.list().iter().filter_map(Value::number);
        let values = own.get(1)?.list().iter().filter_map(Value::number);
        let knots: Vec<f64> = values
            .zip(times)
            .flat_map(|(k, n)| std::iter::repeat_n(k, n.min(64.0) as usize))
            .collect();
        let good = (1..=24).contains(&degree)
            && poles.len() > degree
            && knots.len() == poles.len() + degree + 1;
        good.then_some(Spline { degree, poles, knots })
    }

    fn at(&self, t: f64) -> Vector {
        let p = self.degree;
        let last = self.poles.len() - 1;
        let k = self.knots[p + 1..=last].partition_point(|k| *k <= t) + p;
        let mut d: Vec<[f64; 4]> = (0..=p)
            .map(|j| {
                let [x, y, z, w] = self.poles[k - p + j];
                [x * w, y * w, z * w, w]
            })
            .collect();
        for r in 1..=p {
            for j in (r..=p).rev() {
                let (low, high) = (self.knots[j + k - p], self.knots[j + 1 + k - r]);
                let a = if high > low { (t - low) / (high - low) } else { 0.0 };
                d[j] = std::array::from_fn(|i| d[j - 1][i] * (1.0 - a) + d[j][i] * a);
            }
        }
        let [x, y, z, w] = d[p];
        [x / w, y / w, z / w]
    }

    /// The part between two points that lie on it, or near.
    fn between(&self, a: Vector, b: Vector) -> Vec<Vector> {
        let (first, last) = (self.knots[self.degree], self.knots[self.poles.len()]);
        let steps = (self.poles.len() * 6).clamp(12, 400);
        let all: Vec<Vector> = (0..=steps)
            .map(|i| self.at(first + (last - first) * i as f64 / steps as f64))
            .collect();
        let near = |p: Vector| {
            let by = |i: &usize, j: &usize| distance(all[*i], p).total_cmp(&distance(all[*j], p));
            (0..all.len()).min_by(by).unwrap_or(0)
        };
        let (mut from, mut to) = (near(a), near(b));
        if distance(a, b) < 1e-7 || from == to {
            (from, to) = (0, steps);
        }
        let mut out = vec![a];
        if from < to {
            out.extend(&all[from + 1..to]);
        } else {
            // Over the seam of a closed curve.
            out.extend(&all[from + 1..steps]);
            out.extend(&all[..to]);
        }
        out.push(b);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UNITS: Units = Units { length: 1.0, angle: 1.0 };

    #[test]
    fn walks_along_curves() {
        let file = File::new(
            "#1=CIRCLE('',#2,2.);#2=AXIS2_PLACEMENT_3D('',#3,$,$);#3=CARTESIAN_POINT('',(0.,0.,1.));\
             #4=B_SPLINE_CURVE_WITH_KNOTS('',2,(#5,#6,#7),.UNSPECIFIED.,.F.,.F.,(3,3),(0.,1.),\
             .UNSPECIFIED.);#5=CARTESIAN_POINT('',(0.,0.,0.));#6=CARTESIAN_POINT('',(1.,2.,0.));\
             #7=CARTESIAN_POINT('',(2.,0.,0.));",
        )
        .unwrap();
        let walk = |id, a, b| between(&file, id, a, b, &UNITS, &Fineness::default(), 0);
        let quarter = walk(1, [2.0, 0.0, 1.0], [0.0, 2.0, 1.0]);
        assert!(quarter.iter().all(|p| (p[0].hypot(p[1]) - 2.0).abs() < 1e-9 && p[2] == 1.0));
        assert!(quarter.iter().all(|p| p[0] >= 0.0 && p[1] >= 0.0));
        let rest = walk(1, [0.0, 2.0, 1.0], [2.0, 0.0, 1.0]);
        assert!(rest.len() > 2 * quarter.len());
        let bow = walk(4, [0.0; 3], [2.0, 0.0, 0.0]);
        let top = bow.iter().map(|p| p[1]).fold(0.0, f64::max);
        assert!((top - 1.0).abs() < 1e-6, "{top}");
    }
}
