//! The lamp behind a display, which programs dim by switching it on and off quickly.

/// So long it is watched until it is known how bright it is, in seconds.
const LOOKS: f64 = 0.01;
/// After this time without a change it is on or off.
const RESTS: f64 = 0.05;

#[derive(Clone, Copy, Debug, Default)]
pub struct Glow {
    /// The levels at its two pins. The second one is low if it leads nowhere.
    pins: [bool; 2],
    changed: f64,
    /// Since when it is watched, and for how much of that it was on.
    since: f64,
    on: f64,
    /// The part of the time for which it was on lately.
    part: f64,
}

impl Glow {
    fn is_on(&self) -> bool {
        self.pins == [true, false]
    }

    pub fn edge(&mut self, now: f64, pin: usize, is_high: bool) {
        if self.is_on() {
            self.on += now - self.changed;
        }
        let was_still = now - self.changed > RESTS;
        self.changed = now;
        self.pins[pin] = is_high;
        // From a change to the same change again.
        if was_still {
            (self.since, self.on, self.part) = (now, 0.0, f64::from(u8::from(self.is_on())));
        } else if now - self.since > LOOKS && self.is_on() {
            self.part = self.on / (now - self.since);
            (self.since, self.on) = (now, 0.0);
        }
    }

    /// How bright it looks, from 0 to 1.
    pub fn light(&self, now: f64) -> f64 {
        let part =
            if now - self.changed > RESTS { f64::from(u8::from(self.is_on())) } else { self.part };
        // Eyes see half the light as three quarters.
        part.clamp(0.0, 1.0).powf(0.45)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_as_bright_as_it_is_long_on() {
        let mut glow = Glow::default();
        glow.edge(0.0, 0, true);
        assert_eq!(glow.light(1.0), 1.0);
        // 490 times a second, for a quarter of the time.
        for k in 0..100 {
            let at = 1.0 + f64::from(k) / 490.0;
            glow.edge(at, 0, true);
            glow.edge(at + 0.25 / 490.0, 0, false);
        }
        assert!((glow.light(1.21) - 0.25_f64.powf(0.45)).abs() < 1e-6);
        assert_eq!(glow.light(2.0), 0.0);
        // On again, and then its other pin lets go.
        glow.edge(2.0, 0, true);
        assert_eq!(glow.light(2.5), 1.0);
        glow.edge(3.0, 1, true);
        assert_eq!(glow.light(4.0), 0.0);
    }
}
