//! Where the parts of an assembly are, and in which units.

use super::file::{File, Value};

type Vector = [f64; 3];

/// Turns, scales and shifts.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Placement {
    /// Where the three axes end up.
    pub axes: [Vector; 3],
    pub origin: Vector,
}

/// What a length and an angle of 1 are, in millimetres and radians.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Units {
    pub length: f64,
    pub angle: f64,
}

pub const HERE: Placement =
    Placement { axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], origin: [0.0; 3] };

fn add(a: Vector, b: Vector, k: f64) -> Vector {
    std::array::from_fn(|i| a[i] + b[i] * k)
}

fn dot(a: Vector, b: Vector) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: Vector, b: Vector) -> Vector {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn unit(a: Vector) -> Option<Vector> {
    let length = dot(a, a).sqrt();
    (length > 1e-12 && length.is_finite()).then(|| a.map(|v| v / length))
}

impl Placement {
    pub fn point(&self, p: Vector) -> Vector {
        (0..3).fold(self.origin, |sum, i| add(sum, self.axes[i], p[i]))
    }

    fn direction(&self, d: Vector) -> Vector {
        (0..3).fold([0.0; 3], |sum, i| add(sum, self.axes[i], d[i]))
    }

    /// The other way around, for axes of length 1.
    pub fn inside(&self, p: Vector) -> Vector {
        let from = add(p, self.origin, -1.0);
        self.axes.map(|a| dot(a, from))
    }

    /// First `inner`, then this one.
    pub fn after(&self, inner: &Placement) -> Placement {
        Placement { axes: inner.axes.map(|a| self.direction(a)), origin: self.point(inner.origin) }
    }

    /// The way back, for axes of length 1 at right angles.
    fn back(&self) -> Placement {
        let axes = std::array::from_fn(|i| std::array::from_fn(|j| self.axes[j][i]));
        let turned = Placement { axes, origin: [0.0; 3] };
        Placement { origin: turned.point(self.origin).map(|v| -v), ..turned }
    }

    /// Brings `from` to `to`.
    pub fn between(from: &Placement, to: &Placement) -> Placement {
        to.after(&from.back())
    }

    /// Reads `AXIS2_PLACEMENT_3D` or `CARTESIAN_TRANSFORMATION_OPERATOR_3D`.
    pub fn read(file: &File, id: u64, units: &Units) -> Option<Placement> {
        let e = file.entity(id)?;
        let vector = |v: Option<&Value>| {
            let e = file.entity(v?.id()?)?;
            let list = e.values().get(1)?.list();
            let at = |i: usize| list.get(i).map_or(Some(0.0), Value::number);
            Some([at(0)?, at(1)?, at(2)?])
        };
        let (origin, x, z, scale) = if let Some(v) = e.get("AXIS2_PLACEMENT_3D") {
            (v.get(1), v.get(3), v.get(2), 1.0)
        } else {
            let v = e.get("CARTESIAN_TRANSFORMATION_OPERATOR_3D")?;
            // Alone it has all values, otherwise the name and those of its parents are apart.
            let own = match e.get("CARTESIAN_TRANSFORMATION_OPERATOR") {
                Some(own) => own,
                None => v.get(v.len().checked_sub(5)?..)?,
            };
            let scale = own.get(3).and_then(Value::number).unwrap_or(1.0);
            (own.get(2), own.first(), v.last(), scale)
        };
        let origin = vector(origin)?.map(|v| v * units.length);
        let z = vector(z).and_then(unit).unwrap_or([0.0, 0.0, 1.0]);
        let level = |v: Vector| unit(add(v, z, -dot(v, z)));
        let other = if z[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
        let x = vector(x).and_then(level).or_else(|| level(other))?;
        let axes = [x, cross(z, x), z].map(|a| a.map(|v| v * scale));
        Some(Placement { axes, origin })
    }
}

impl Units {
    /// Those of a representation's context.
    pub fn read(file: &File, context: Option<u64>) -> Units {
        let mut out = Units { length: 1.0, angle: 1.0 };
        let Some(e) = context.and_then(|c| file.entity(c)) else { return out };
        let Some(list) = e.get("GLOBAL_UNIT_ASSIGNED_CONTEXT") else { return out };
        for id in list.first().map_or(&[][..], Value::list).iter().filter_map(Value::id) {
            let Some(unit) = file.entity(id) else { continue };
            let Some(size) = size(file, id, 0) else { continue };
            if unit.has("LENGTH_UNIT") {
                out.length = size * 1000.0;
            } else if unit.has("PLANE_ANGLE_UNIT") {
                out.angle = size;
            }
        }
        out
    }
}

/// In metres or radians.
fn size(file: &File, id: u64, depth: u32) -> Option<f64> {
    let e = file.entity(id)?;
    if let Some(v) = e.get("SI_UNIT") {
        return Some(match v.first() {
            Some(Value::Word("KILO")) => 1e3,
            Some(Value::Word("DECI")) => 1e-1,
            Some(Value::Word("CENTI")) => 1e-2,
            Some(Value::Word("MILLI")) => 1e-3,
            Some(Value::Word("MICRO")) => 1e-6,
            Some(Value::Word("NANO")) => 1e-9,
            _ => 1.0,
        });
    }
    let measure = file.entity(e.get("CONVERSION_BASED_UNIT")?.get(1)?.id()?)?;
    let v = measure.get("MEASURE_WITH_UNIT").unwrap_or(measure.values());
    let factor = v.first()?.number()?;
    let base = if depth < 8 { size(file, v.get(1)?.id()?, depth + 1)? } else { 1.0 };
    Some(factor * base)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn goes_from_one_place_to_another() {
        let file = File::new(
            "#1=AXIS2_PLACEMENT_3D('',#2,#3,#4);#2=CARTESIAN_POINT('',(1.,2.,3.));\
             #3=DIRECTION('',(1.,0.,0.));#4=DIRECTION('',(0.,2.,0.));\
             #5=AXIS2_PLACEMENT_3D('',#6,$,$);#6=CARTESIAN_POINT('',(0.,0.,1.));",
        )
        .unwrap();
        let units = Units { length: 25.4, angle: 1.0 };
        let a = Placement::read(&file, 1, &units).unwrap();
        let b = Placement::read(&file, 5, &units).unwrap();
        let way = Placement::between(&a, &b);
        let near = |a: Vector, b: Vector| (0..3).all(|i| (a[i] - b[i]).abs() < 1e-9);
        assert!(near(way.point(a.origin), b.origin));
        // Along x of the first is along x of the second.
        assert!(near(way.point([25.4, 2.0 * 25.4 + 1.0, 3.0 * 25.4]), [1.0, 0.0, 25.4]));
        assert!(near(Placement::between(&b, &b).point([1.0, 2.0, 3.0]), [1.0, 2.0, 3.0]));
    }

    #[test]
    fn reads_units() {
        let file = File::new(
            "#1=(GLOBAL_UNIT_ASSIGNED_CONTEXT((#2,#5)) REPRESENTATION_CONTEXT('',''));\
             #2=(CONVERSION_BASED_UNIT('INCH',#3) LENGTH_UNIT() NAMED_UNIT(#9));\
             #3=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4),#4);\
             #4=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));\
             #5=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));",
        )
        .unwrap();
        let units = Units::read(&file, Some(1));
        assert!((units.length - 25.4).abs() < 1e-9 && units.angle == 1.0);
    }
}
