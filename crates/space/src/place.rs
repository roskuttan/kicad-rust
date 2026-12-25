/// Turns, scales and shifts: where the three axes and the zero point of something end up.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Place {
    pub axes: [[f32; 3]; 3],
    pub origin: [f32; 3],
}

impl Default for Place {
    fn default() -> Place {
        Place::scale([1.0; 3])
    }
}

impl Place {
    pub fn scale([x, y, z]: [f32; 3]) -> Place {
        Place { axes: [[x, 0.0, 0.0], [0.0, y, 0.0], [0.0, 0.0, z]], origin: [0.0; 3] }
    }

    pub fn shift(origin: [f32; 3]) -> Place {
        Place { origin, ..Place::default() }
    }

    /// Around axis 0, 1 or 2, by degrees, to the left if the axis points at the viewer.
    pub fn turn(axis: usize, degrees: f64) -> Place {
        let quarter = (degrees / 90.0).round();
        let (sin, cos) = if quarter * 90.0 == degrees {
            // Exact, so that boxes stay straight.
            [(0.0, 1.0), (1.0, 0.0), (0.0, -1.0), (-1.0, 0.0)][quarter.rem_euclid(4.0) as usize]
        } else {
            let (sin, cos) = degrees.to_radians().sin_cos();
            (sin as f32, cos as f32)
        };
        let mut out = Place::default();
        let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
        out.axes[u][u] = cos;
        out.axes[u][v] = sin;
        out.axes[v][u] = -sin;
        out.axes[v][v] = cos;
        out
    }

    pub fn direction(&self, d: [f32; 3]) -> [f32; 3] {
        let [a, b, c] = self.axes;
        std::array::from_fn(|i| a[i] * d[0] + b[i] * d[1] + c[i] * d[2])
    }

    pub fn point(&self, p: [f32; 3]) -> [f32; 3] {
        let d = self.direction(p);
        std::array::from_fn(|i| d[i] + self.origin[i])
    }

    /// First `inner`, then this one.
    pub fn after(&self, inner: &Place) -> Place {
        Place { axes: inner.axes.map(|a| self.direction(a)), origin: self.point(inner.origin) }
    }

    /// The other way round. `None` if everything ends up in one plane.
    pub fn back(&self) -> Option<Place> {
        let [a, b, c] = self.axes;
        let cross = |u: [f32; 3], v: [f32; 3]| {
            [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]]
        };
        let rows = [cross(b, c), cross(c, a), cross(a, b)];
        let size: f32 = (0..3).map(|i| a[i] * rows[0][i]).sum();
        if size == 0.0 || !size.is_finite() {
            return None;
        }
        let axes = std::array::from_fn(|k| std::array::from_fn(|i| rows[i][k] / size));
        let turned = Place { axes, origin: [0.0; 3] };
        Some(Place { origin: turned.direction(self.origin.map(|v| -v)), ..turned })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turns_and_goes_back() {
        assert_eq!(Place::turn(2, 90.0).point([1.0, 0.0, 0.0]), [0.0, 1.0, 0.0]);
        assert_eq!(Place::turn(1, -270.0).point([0.0, 0.0, 1.0]), [1.0, 0.0, 0.0]);
        let place = Place::shift([1.0, 2.0, 3.0])
            .after(&Place::turn(0, 33.0))
            .after(&Place::scale([2.0, 3.0, 4.0]));
        let p = place.back().unwrap().point(place.point([5.0, 6.0, 7.0]));
        assert!((0..3).all(|i| (p[i] - [5.0, 6.0, 7.0][i]).abs() < 1e-4), "{p:?}");
        assert!(Place::scale([1.0, 0.0, 1.0]).back().is_none());
    }
}
