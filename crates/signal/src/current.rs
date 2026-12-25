//! Copper that carries current: how warm it gets, how much voltage is lost, and the inductance of
//! the way down through a board. Lengths are in millimetres.

use std::f64::consts::PI;

/// Of copper at 20 °C, in ohm millimetres, and how much it grows with each degree.
const RESISTIVITY: f64 = 1.724e-5;
const PER_DEGREE: f64 = 0.003_93;
/// Heat that copper conducts, in watts per millimetre and degree.
const CONDUCTIVITY: f64 = 0.39;
const MIL: f64 = 0.0254;
/// Usual copper on the wall of a hole.
pub const PLATING: f64 = 0.02;

/// Copper with the same cut all along.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Bar {
    pub width: f64,
    pub thickness: f64,
    pub is_inner: bool,
}

/// How a warming goes with current, width and thickness, `k I^a W^b T^c` with sizes in mils.
///
/// Douglas Brooks and Johannes Adam fitted this to the measurements of IPC-2152, which are for a
/// single track without copper near it. Planes take heat away, so real tracks stay cooler.
struct Fit {
    k: f64,
    a: f64,
    b: f64,
    c: f64,
}

impl Bar {
    fn fit(&self) -> Fit {
        if !self.is_inner {
            return Fit { k: 215.3, a: 2.0, b: -1.15, c: -1.0 };
        }
        // Inner layers were fitted for each copper weight on its own.
        let (k, a, b) = match self.thickness / 0.035 {
            t if t < 0.75 => (120.0, 2.0, -1.10),
            t if t < 1.5 => (200.0, 1.9, -1.10),
            t if t < 2.5 => (300.0, 2.0, -1.15),
            _ => (262.5, 1.9, -1.15),
        };
        Fit { k, a, b, c: -1.52 }
    }

    /// How much warmer than the board's surroundings a long track gets, in degrees.
    pub fn warming(&self, amps: f64) -> f64 {
        let f = self.fit();
        f.k * amps.abs().powf(f.a) * (self.width / MIL).powf(f.b) * (self.thickness / MIL).powf(f.c)
    }

    /// The current that warms a long track by so many degrees.
    pub fn amps_for(&self, degrees: f64) -> f64 {
        let f = self.fit();
        (degrees / (f.k * (self.width / MIL).powf(f.b) * (self.thickness / MIL).powf(f.c)))
            .powf(1.0 / f.a)
    }

    /// The width that keeps a long track within so many degrees.
    pub fn width_for(&self, amps: f64, degrees: f64) -> f64 {
        let f = self.fit();
        MIL * (degrees / (f.k * amps.abs().powf(f.a) * (self.thickness / MIL).powf(f.c)))
            .powf(1.0 / f.b)
    }

    /// The same for a track of some length between wide copper, which takes heat from both ends.
    /// Short necks stay much cooler than long tracks.
    pub fn neck_warming(&self, amps: f64, length: f64) -> f64 {
        let long = self.warming(amps);
        if long <= 0.0 {
            return 0.0;
        }
        // The heat that leaves the track over its length follows from how warm a long one gets.
        let made = amps * amps * self.ohms_per_mm(20.0);
        let reach = (CONDUCTIVITY * self.width * self.thickness * long / made).sqrt();
        long * (1.0 - 1.0 / (length / (2.0 * reach)).cosh())
    }

    pub fn ohms_per_mm(&self, celsius: f64) -> f64 {
        RESISTIVITY * (1.0 + PER_DEGREE * (celsius - 20.0)) / (self.width * self.thickness)
    }
}

/// The copper wall of a hole.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Barrel {
    /// Across the finished hole.
    pub hole: f64,
    pub plating: f64,
    pub length: f64,
}

impl Barrel {
    pub fn area(&self) -> f64 {
        PI * (self.hole + self.plating) * self.plating
    }

    pub fn ohms(&self, celsius: f64) -> f64 {
        RESISTIVITY * (1.0 + PER_DEGREE * (celsius - 20.0)) * self.length / self.area()
    }

    /// The current that a track with as much copper could carry. The wall is cooled at least as
    /// well as that, by what it is joined to at both ends.
    pub fn amps_for(&self, degrees: f64) -> f64 {
        let thickness = 0.035;
        Bar { width: self.area() / thickness, thickness, is_inner: false }.amps_for(degrees)
    }

    /// Of the loop through this hole and back through another at some distance, in nanohenries.
    pub fn loop_inductance(&self, distance: f64) -> f64 {
        let across = self.hole + 2.0 * self.plating;
        // Mu0 / pi, in nanohenries per millimetre.
        0.4 * self.length * (distance / across).max(1.0).acosh()
    }
}

/// The inductance of a flat loop: a track with its way back in a plane below, in nanohenries for
/// each millimetre.
pub fn loop_over_plane(width: f64, height: f64) -> f64 {
    // Wheeler's strip over a plane, without insulation, which magnetic fields do not notice.
    let u = width / height;
    let f = 6.0 + (2.0 * PI - 6.0) * (-(30.666 / u).powf(0.7528)).exp();
    0.2 * (f / u + (1.0 + 4.0 / (u * u)).sqrt()).ln()
}
