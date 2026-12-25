//! Cuts faces on planes, cylinders, cones, balls and rings into triangles, for those that the
//! kernel gives up on.

use super::curve::{Vector, ring, step};
use super::cut::Cut;
use super::file::{File, Value};
use super::placement::{Placement, Units};
use crate::Fineness;
use earcut::Earcut;
use std::f64::consts::{FRAC_PI_2, TAU};

/// A place on a surface, by two parameters. For round ones the first is an angle.
type Uv = [f64; 2];

#[derive(Clone, Copy)]
enum Kind {
    Plane,
    Cylinder {
        radius: f64,
    },
    /// The second parameter is the height.
    Cone {
        radius: f64,
        slope: f64,
    },
    Ball {
        radius: f64,
    },
    Ring {
        large: f64,
        small: f64,
    },
}

struct Surface {
    place: Placement,
    kind: Kind,
}

impl Surface {
    fn read(file: &File, id: u64, units: &Units) -> Option<Surface> {
        let e = file.entity(id)?;
        let v = e.values();
        let place = Placement::read(file, v.get(1)?.id()?, units)?;
        let number = |i: usize| v.get(i).and_then(Value::number);
        let length = |i: usize| number(i).map(|n| n * units.length);
        let kind = match e.names().next()? {
            "PLANE" => Kind::Plane,
            "CYLINDRICAL_SURFACE" => Kind::Cylinder { radius: length(2)? },
            "CONICAL_SURFACE" => {
                Kind::Cone { radius: length(2)?, slope: (number(3)? * units.angle).tan() }
            }
            "SPHERICAL_SURFACE" => Kind::Ball { radius: length(2)? },
            "TOROIDAL_SURFACE" | "DEGENERATE_TOROIDAL_SURFACE" => {
                Kind::Ring { large: length(2)?, small: length(3)? }
            }
            _ => return None,
        };
        Some(Surface { place, kind })
    }

    fn uv(&self, p: Vector) -> Uv {
        let [x, y, z] = self.place.inside(p);
        match self.kind {
            Kind::Plane => [x, y],
            Kind::Cylinder { .. } | Kind::Cone { .. } => [y.atan2(x), z],
            Kind::Ball { .. } => [y.atan2(x), z.atan2(x.hypot(y))],
            Kind::Ring { large, .. } => [y.atan2(x), z.atan2(x.hypot(y) - large)],
        }
    }

    /// A point and the direction away from the surface.
    fn at(&self, [u, v]: Uv) -> (Vector, Vector) {
        let (sin, cos) = u.sin_cos();
        let (p, n) = match self.kind {
            Kind::Plane => ([u, v, 0.0], [0.0, 0.0, 1.0]),
            Kind::Cylinder { radius } => ([radius * cos, radius * sin, v], [cos, sin, 0.0]),
            Kind::Cone { radius, slope } => {
                let r = radius + v * slope;
                let side = if r < 0.0 { -1.0 } else { 1.0 };
                let k = side / slope.hypot(1.0);
                ([r * cos, r * sin, v], [cos * k, sin * k, -slope * k * side])
            }
            Kind::Ball { radius } => {
                let (up, out) = v.sin_cos();
                let n = [out * cos, out * sin, up];
                (n.map(|c| c * radius), n)
            }
            Kind::Ring { large, small } => {
                let (up, out) = v.sin_cos();
                let r = large + small * out;
                ([r * cos, r * sin, small * up], [out * cos, out * sin, up])
            }
        };
        let turned = Placement { origin: [0.0; 3], ..self.place };
        (self.place.point(p), turned.point(n))
    }

    /// Where all angles meet in one point, above or below.
    fn tip(&self, above: bool) -> Option<f64> {
        match self.kind {
            Kind::Ball { .. } => Some(if above { FRAC_PI_2 } else { -FRAC_PI_2 }),
            Kind::Cone { radius, slope } if slope != 0.0 && (slope < 0.0) == above => {
                Some(-radius / slope)
            }
            _ => None,
        }
    }

    fn is_at_tip(&self, [_, v]: Uv) -> bool {
        [true, false].iter().filter_map(|a| self.tip(*a)).any(|t| (t - v).abs() < 1e-6)
    }
}

pub fn cut(file: &File, context: Option<u64>, face: u64, fineness: &Fineness) -> Option<Cut> {
    let units = Units::read(file, context);
    let e = file.entity(face)?;
    let v = e.get("ADVANCED_FACE").or_else(|| e.get("FACE_SURFACE"))?;
    let surface = Surface::read(file, v.get(2)?.id()?, &units)?;
    // Outlines run to the left when seen from outside, holes to the right.
    let outside = v.get(3) != Some(&Value::Word("F"));
    let mut rings = Vec::new();
    for bound in v.get(1)?.ids() {
        let e = file.entity(bound)?;
        let v = e.values();
        let mut points = ring(file, v.get(1)?.id()?, &units, fineness)?;
        if (v.get(2) == Some(&Value::Word("F"))) == outside {
            points.reverse();
        }
        if points.len() >= 2 {
            rings.push(points);
        }
    }
    let areas = match surface.kind {
        Kind::Plane => {
            let flat = rings.iter().map(|r| r.iter().map(|p| surface.uv(*p)).collect());
            areas(flat.collect())
        }
        _ => round_areas(&surface, &rings)?,
    };
    let mut out = Cut::default();
    for area in &areas {
        for part in slices(&surface, area, fineness) {
            triangles(&surface, &part, outside, &mut out);
        }
    }
    (!out.triangles.is_empty()).then_some(out)
}

/// An outline and its holes.
type Area = Vec<Vec<Uv>>;

fn size(ring: &[Uv]) -> f64 {
    let next = ring.iter().cycle().skip(1);
    ring.iter().zip(next).map(|(a, b)| a[0] * b[1] - b[0] * a[1]).sum::<f64>() / 2.0
}

/// Takes the largest ring as the outline of the others.
fn areas(mut rings: Vec<Vec<Uv>>) -> Vec<Area> {
    rings.sort_by(|a, b| size(b).abs().total_cmp(&size(a).abs()));
    if rings.is_empty() { Vec::new() } else { vec![rings] }
}

/// Unrolls the rings of a round surface.
fn round_areas(surface: &Surface, rings: &[Vec<Vector>]) -> Option<Vec<Area>> {
    let two_ways = matches!(surface.kind, Kind::Ring { .. });
    let mut closed = Vec::new();
    // Those that go around the surface once: to the left and to the right.
    let mut around: [Vec<Vec<Uv>>; 2] = Default::default();
    for ring in rings {
        let mut flat: Vec<Uv> = Vec::with_capacity(ring.len() + 3);
        let start = ring.iter().position(|p| !surface.is_at_tip(surface.uv(*p)))?;
        let points = ring[start..].iter().chain(&ring[..=start]);
        let mut tip = None;
        for p in points {
            let mut uv = surface.uv(*p);
            if surface.is_at_tip(uv) {
                tip = Some(uv[1]);
                continue;
            }
            if let Some(&last) = flat.last() {
                let near = |new: f64, old: f64| new + TAU * ((old - new) / TAU).round();
                uv[0] = near(uv[0], last[0]);
                if two_ways {
                    uv[1] = near(uv[1], last[1]);
                }
                if let Some(v) = tip.take() {
                    // Outlines run to the left at the top and to the right at the bottom.
                    let turn = (uv[0] - last[0]).rem_euclid(TAU);
                    let turn = if v > last[1] && turn > 1e-9 { turn - TAU } else { turn };
                    uv[0] = last[0] + turn;
                    flat.extend([[last[0], v], [uv[0], v]]);
                }
            }
            flat.push(uv);
        }
        let (first, last) = (flat[0], flat[flat.len() - 1]);
        if two_ways && (last[1] - first[1]).abs() > 1.0 {
            return None;
        }
        match ((last[0] - first[0]) / TAU).round() as i32 {
            0 => {
                flat.pop();
                closed.push(flat);
            }
            1 => around[0].push(flat),
            -1 => around[1].push(flat),
            _ => return None,
        }
    }

    let [mut left, mut right] = around;
    if left.is_empty() && right.is_empty() {
        let mut all = areas(closed);
        for area in &mut all {
            into_reach(area);
        }
        return Some(all);
    }
    // The surface lies above rings that go around to larger angles, and below the others.
    if left.is_empty() || right.is_empty() {
        let is_above = right.is_empty();
        let known = left.pop().or_else(|| right.pop())?;
        let v = surface.tip(is_above)?;
        let (a, b) = (known[0][0], known[known.len() - 1][0]);
        let end = vec![[b, v], [a, v]];
        if is_above {
            (left, right) = (vec![known], vec![end])
        } else {
            (left, right) = (vec![end], vec![known])
        }
    }
    if left.len() != 1 || right.len() != 1 {
        return None;
    }
    let (low, mut high) = (left.pop()?, right.pop()?);
    if two_ways && mean(&high) < mean(&low) {
        high.iter_mut().for_each(|p| p[1] += TAU);
    }
    // The upper ring starts where the lower one ends.
    let end = low[low.len() - 1][0];
    let by = |p: &Uv| (p[0] - end).rem_euclid(TAU).min((end - p[0]).rem_euclid(TAU));
    let start = (0..high.len() - 1).min_by(|i, j| by(&high[*i]).total_cmp(&by(&high[*j])))?;
    let shift = TAU * ((end - high[start][0]) / TAU).round();
    let mut outline = low;
    outline.extend(high[start..].iter().map(|p| [p[0] + shift, p[1]]));
    outline.extend(high[1..=start].iter().map(|p| [p[0] + shift - TAU, p[1]]));
    let mut area = vec![outline];
    area.extend(closed);
    into_reach(&mut area);
    Some(vec![area])
}

fn mean(ring: &[Uv]) -> f64 {
    ring.iter().map(|p| p[1]).sum::<f64>() / ring.len() as f64
}

/// Turns holes by whole turns until they are where the outline is.
fn into_reach(area: &mut Area) {
    let Some((outline, holes)) = area.split_first_mut() else { return };
    let low = outline.iter().map(|p| p[0]).fold(f64::MAX, f64::min);
    for hole in holes {
        let least = hole.iter().map(|p| p[0]).fold(f64::MAX, f64::min);
        let shift = TAU * ((low - 1e-9 - least) / TAU).ceil();
        hole.iter_mut().for_each(|p| p[0] += shift);
    }
}

/// Cuts an area into parts that are flat enough.
fn slices(surface: &Surface, area: &Area, fineness: &Fineness) -> Vec<Area> {
    let (across, up) = match surface.kind {
        Kind::Plane => return vec![area.clone()],
        Kind::Cylinder { radius } => (step(radius, fineness), 0.0),
        Kind::Cone { radius, slope } => {
            let most = area[0].iter().map(|p| (radius + p[1] * slope).abs()).fold(0.0, f64::max);
            (step(most, fineness), 0.0)
        }
        Kind::Ball { radius } => (step(radius, fineness), step(radius, fineness)),
        Kind::Ring { large, small } => (step(large + small, fineness), step(small, fineness)),
    };
    let mut parts = vec![area.clone()];
    for (axis, step) in [(0, across), (1, up)] {
        if step > 0.0 {
            parts = parts.iter().flat_map(|p| strips(p, axis, step)).collect();
        }
    }
    parts
}

fn strips(area: &Area, axis: usize, step: f64) -> Vec<Area> {
    let values = || area[0].iter().map(|p| p[axis]);
    let (low, high) = (values().fold(f64::MAX, f64::min), values().fold(f64::MIN, f64::max));
    let count = ((high - low) / step - 1e-6).ceil().clamp(1.0, 2000.0) as usize;
    let line = |i: usize| low + (high - low) * i as f64 / count as f64;
    (0..count)
        .map(|i| {
            let side = |ring: &Vec<Uv>| {
                let above = if i == 0 { ring.clone() } else { half(ring, axis, line(i), 1.0) };
                if i + 1 == count { above } else { half(&above, axis, line(i + 1), -1.0) }
            };
            area.iter().map(side).filter(|r| r.len() >= 3).collect::<Area>()
        })
        .filter(|a| !a.is_empty())
        .collect()
}

/// The part of a ring on one side of a line.
fn half(ring: &[Uv], axis: usize, line: f64, side: f64) -> Vec<Uv> {
    let mut out = Vec::with_capacity(ring.len() + 4);
    let next = ring.iter().cycle().skip(1);
    for (a, b) in ring.iter().zip(next) {
        let (da, db) = ((a[axis] - line) * side, (b[axis] - line) * side);
        if da >= 0.0 {
            out.push(*a);
        }
        if (da > 0.0 && db < 0.0) || (da < 0.0 && db > 0.0) {
            let k = da / (da - db);
            let mut p = [a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k];
            p[axis] = line;
            out.push(p);
        }
    }
    out
}

fn triangles(surface: &Surface, area: &Area, outside: bool, out: &mut Cut) {
    let mut holes = Vec::new();
    let mut flat: Vec<Uv> = Vec::new();
    for (i, ring) in area.iter().enumerate() {
        if i > 0 {
            holes.push(flat.len() as u32);
        }
        flat.extend(ring);
    }
    let mut indices: Vec<u32> = Vec::new();
    Earcut::new().earcut(flat.iter().copied(), &holes, &mut indices);
    let first = out.points.len() as u32;
    for uv in &flat {
        let (p, n) = surface.at(*uv);
        out.points.push(p);
        out.normals.push(n.map(|c| if outside { c as f32 } else { -c as f32 }));
    }
    for t in indices.as_chunks::<3>().0 {
        let [a, b, c] = [t[0], t[1], t[2]];
        let corners = [a, b, c].map(|i| flat[i as usize]);
        let turned = (size(&corners) < 0.0) == outside;
        let t = if turned { [a, c, b] } else { [a, b, c] };
        out.triangles.push(t.map(|i| first + i));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two half circles from pole to pole, circles at two heights, and what lies between.
    const TEXT: &str = "#1=CARTESIAN_POINT('',(0.,0.,0.));#2=DIRECTION('',(0.,0.,1.));\
        #3=DIRECTION('',(1.,0.,0.));#4=AXIS2_PLACEMENT_3D('',#1,#2,#3);\
        #5=SPHERICAL_SURFACE('',#4,2.);#6=CYLINDRICAL_SURFACE('',#4,2.);#7=PLANE('',#4);\
        #10=CARTESIAN_POINT('',(0.,0.,-2.));#11=CARTESIAN_POINT('',(0.,0.,2.));\
        #12=VERTEX_POINT('',#10);#13=VERTEX_POINT('',#11);#14=DIRECTION('',(0.,-1.,0.));\
        #15=AXIS2_PLACEMENT_3D('',#1,#14,#3);#16=CIRCLE('',#15,2.);\
        #17=EDGE_CURVE('',#12,#13,#16,.T.);#18=EDGE_CURVE('',#13,#12,#16,.T.);\
        #19=ORIENTED_EDGE('',*,*,#17,.T.);#20=ORIENTED_EDGE('',*,*,#18,.T.);\
        #21=EDGE_LOOP('',(#19,#20));#22=FACE_OUTER_BOUND('',#21,.T.);\
        #23=ADVANCED_FACE('',(#22),#5,.T.);\
        #30=CARTESIAN_POINT('',(2.,0.,0.));#31=VERTEX_POINT('',#30);#32=CIRCLE('',#4,2.);\
        #33=EDGE_CURVE('',#31,#31,#32,.T.);#34=ORIENTED_EDGE('',*,*,#33,.T.);\
        #35=EDGE_LOOP('',(#34));#36=FACE_OUTER_BOUND('',#35,.T.);\
        #40=CARTESIAN_POINT('',(0.,0.,3.));#41=AXIS2_PLACEMENT_3D('',#40,#2,#3);\
        #42=CIRCLE('',#41,2.);#43=CARTESIAN_POINT('',(2.,0.,3.));#44=VERTEX_POINT('',#43);\
        #45=EDGE_CURVE('',#44,#44,#42,.T.);#46=ORIENTED_EDGE('',*,*,#45,.F.);\
        #47=EDGE_LOOP('',(#46));#48=FACE_BOUND('',#47,.T.);\
        #50=ADVANCED_FACE('',(#36,#48),#6,.T.);#51=ADVANCED_FACE('',(#36),#7,.T.);\
        #52=ADVANCED_FACE('',(#36),#5,.T.);";

    /// Area, and whether all triangles run around the direction of their corners.
    fn area(face: u64) -> (f64, bool) {
        let file = File::new(TEXT).unwrap();
        let fine = Fineness { distance: 0.001, angle: 0.1 };
        let cut = cut(&file, None, face, &fine).unwrap();
        let mut sum = 0.0;
        let mut good = true;
        for t in &cut.triangles {
            let [a, b, c] = t.map(|i| cut.points[i as usize]);
            let u: Vector = std::array::from_fn(|i| b[i] - a[i]);
            let v: Vector = std::array::from_fn(|i| c[i] - a[i]);
            let n =
                [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
            sum += n.iter().map(|c| c * c).sum::<f64>().sqrt() / 2.0;
            let normal = cut.normals[t[0] as usize];
            good &= (0..3).map(|i| n[i] * normal[i] as f64).sum::<f64>() >= -1e-12;
        }
        (sum, good)
    }

    #[test]
    fn cuts_round_surfaces() {
        let pi = std::f64::consts::PI;
        for (face, wanted) in [(23, 8.0 * pi), (50, 12.0 * pi), (51, 4.0 * pi), (52, 8.0 * pi)] {
            let (got, good) = area(face);
            assert!((got / wanted - 1.0).abs() < 0.01, "#{face}: {got} instead of {wanted}");
            assert!(good, "#{face}");
        }
    }
}
