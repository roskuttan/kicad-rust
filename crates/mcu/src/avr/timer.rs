//! The timers of an AVR: they count, compare, and make waves at pins by themselves. Between two
//! moments that matter nothing is worked out, only how often they ticked.

/// How far a timer counts, and which way.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
enum Way {
    /// To its end and over.
    #[default]
    Free,
    /// To the top and from zero again.
    Clear,
    /// The same, with a wave at its pins.
    Fast,
    /// Up and down again.
    Both,
}

/// What happened.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub(super) struct Happened {
    pub compare: [bool; 2],
    pub over: bool,
    pub capture: bool,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Timer {
    is_wide: bool,
    /// Timer 2 has steps of its own.
    is_second: bool,
    pub control: [u8; 2],
    pub count: u16,
    is_down: bool,
    /// Those that are written, and those that count now.
    pub compare: [u16; 2],
    active: [u16; 2],
    pub capture: u16,
    /// The levels of the waves.
    pub levels: [bool; 2],
    /// Up to here it has counted, in cycles.
    seen: u64,
    /// Cycles of the quartz for each of the processor.
    pub slow: u64,
    way: Way,
    top: u16,
}

impl Timer {
    pub fn new(is_wide: bool, is_second: bool) -> Timer {
        let end = if is_wide { 0xFFFF } else { 0xFF };
        Timer {
            is_wide,
            is_second,
            control: [0; 2],
            count: 0,
            is_down: false,
            compare: [0; 2],
            active: [0; 2],
            capture: 0,
            levels: [false; 2],
            seen: 0,
            slow: 1,
            way: Way::Free,
            top: end,
        }
    }

    fn end(&self) -> u16 {
        if self.is_wide { 0xFFFF } else { 0xFF }
    }

    /// Cycles for each tick. None if it stands, or counts what a pin does.
    pub fn divider(&self) -> Option<u64> {
        let clock = self.control[1] & 7;
        let by = match (clock, self.is_second) {
            (0, _) => return None,
            (1, _) => 1,
            (2, _) => 8,
            (3, false) => 64,
            (4, false) => 256,
            (5, false) => 1024,
            (_, false) => return None,
            (3, true) => 32,
            (4, true) => 64,
            (5, true) => 128,
            (6, true) => 256,
            (_, true) => 1024,
        };
        Some(by * self.slow)
    }

    /// The edge of its pin that it counts, if it does.
    pub fn counts_edge(&self) -> Option<bool> {
        match self.control[1] & 7 {
            6 if !self.is_second => Some(false),
            7 if !self.is_second => Some(true),
            _ => None,
        }
    }

    fn mode(&self) -> u8 {
        let [a, b] = self.control;
        if self.is_wide { a & 3 | b >> 1 & 12 } else { a & 3 | b >> 1 & 4 }
    }

    /// Reads the mode again after a register was written.
    pub fn set_up(&mut self) {
        let [a, _] = self.active;
        let end = self.end();
        (self.way, self.top) = match (self.is_wide, self.mode()) {
            (false, 1) => (Way::Both, 0xFF),
            (false, 2) => (Way::Clear, a),
            (false, 3) => (Way::Fast, 0xFF),
            (false, 5) => (Way::Both, a),
            (false, 7) => (Way::Fast, a),
            (true, m @ 1..=3) => (Way::Both, (0x100 << (m - 1)) - 1),
            (true, 4) => (Way::Clear, a),
            (true, m @ 5..=7) => (Way::Fast, (0x100 << (m - 5)) - 1),
            (true, 8 | 10) => (Way::Both, self.capture),
            (true, 9 | 11) => (Way::Both, a),
            (true, 12) => (Way::Clear, self.capture),
            (true, 14) => (Way::Fast, self.capture),
            (true, 15) => (Way::Fast, a),
            _ => (Way::Free, end),
        };
        if self.way != Way::Both {
            self.is_down = false;
        }
        // Without a wave, what is written counts at once.
        if matches!(self.way, Way::Free | Way::Clear) && self.active != self.compare {
            self.active = self.compare;
            self.set_up();
        }
    }

    /// What its two pins do: 0 nothing, 1 change, 2 low at the compare, 3 high at the compare.
    pub fn output(&self, which: usize) -> u8 {
        let own = self.control[0] >> (6 - 2 * which) & 3;
        let is_wave = matches!(self.way, Way::Fast | Way::Both);
        // Changing in a wave is only for the first pin, where the top is its own.
        let mode = self.mode();
        let can_change = if self.is_wide { matches!(mode, 9 | 11 | 14 | 15) } else { mode >= 5 };
        if own == 1 && is_wave && !(which == 0 && can_change) { 0 } else { own }
    }

    fn is_wave(&self) -> bool {
        matches!(self.way, Way::Fast | Way::Both)
    }

    /// Sets the levels as if a compare had just come.
    pub fn force(&mut self, which: usize) {
        if !self.is_wave() {
            self.at_compare(which, false);
        }
    }

    fn at_compare(&mut self, which: usize, is_down: bool) {
        match self.output(which) {
            1 => self.levels[which] = !self.levels[which],
            2 => self.levels[which] = is_down,
            3 => self.levels[which] = !is_down,
            _ => {}
        }
    }

    /// Ticks until it leaves the next value at which something happens.
    fn to_next(&self) -> u32 {
        let count = u32::from(self.count);
        let marks = [self.active[0], self.active[1], self.top, self.end(), 0].map(u32::from);
        let ahead = |m: &u32| if self.is_down { *m <= count } else { *m >= count };
        let far = |m: u32| if self.is_down { count - m } else { m - count };
        marks.into_iter().filter(ahead).map(far).min().unwrap_or(0) + 1
    }

    /// Leaves its value with one tick.
    fn leave(&mut self, out: &mut Happened) {
        let (count, end) = (self.count, self.end());
        if self.way == Way::Both {
            // It turns at both ends.
            if count >= self.top {
                self.is_down = true;
            } else if count == 0 {
                self.is_down = false;
            }
        }
        let is_down = self.is_down;
        for which in 0..2 {
            if count == self.active[which] {
                out.compare[which] = true;
                self.at_compare(which, is_down);
            }
        }
        if self.way == Way::Both {
            if count >= self.top {
                self.renew();
            }
            if count == 0 {
                out.over = true;
            }
            // A top of zero has nowhere to go.
            self.count = if self.top == 0 {
                0
            } else if is_down {
                count - 1
            } else {
                count + 1
            };
            return;
        }
        let is_top = count == self.top;
        if is_top && self.way == Way::Fast {
            out.over = true;
            self.renew();
            // Each turn begins with the other level.
            for which in 0..2 {
                match self.output(which) {
                    2 => self.levels[which] = true,
                    3 => self.levels[which] = false,
                    _ => {}
                }
            }
        }
        if is_top && self.top == self.capture && self.is_wide && matches!(self.mode(), 12 | 14) {
            out.capture = true;
        }
        if count == end && self.way != Way::Fast {
            out.over = true;
        }
        self.count = if is_top || count == end { 0 } else { count + 1 };
    }

    /// In waves, new values count from the start of a turn on.
    fn renew(&mut self) {
        if self.active != self.compare {
            self.active = self.compare;
            let is_down = self.is_down;
            self.set_up();
            self.is_down = is_down;
        }
    }

    pub fn tick(&mut self, times: u64, out: &mut Happened) {
        let mut left = times;
        while left > 0 {
            let next = u64::from(self.to_next());
            if next > left {
                let far = left as u16;
                self.count = if self.is_down { self.count - far } else { self.count + far };
                return;
            }
            let far = (next - 1) as u16;
            self.count = if self.is_down { self.count - far } else { self.count + far };
            self.leave(out);
            left -= next;
        }
    }

    /// Counts up to a cycle. The divider runs on by itself since the start.
    pub fn advance(&mut self, now: u64) -> Happened {
        let mut out = Happened::default();
        if let Some(divider) = self.divider() {
            self.tick(now / divider - self.seen / divider, &mut out);
        }
        self.seen = now;
        out
    }

    /// Stands still until a cycle, as when the quartz is off.
    pub fn skip(&mut self, now: u64) {
        self.seen = now;
    }

    /// The cycle at which something happens next.
    pub fn next(&self) -> u64 {
        let Some(divider) = self.divider() else { return u64::MAX };
        (self.seen / divider + u64::from(self.to_next())) * divider
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How long each level lasts, in cycles.
    fn wave(control: [u8; 2], compare: u16, is_wide: bool) -> Vec<(bool, u64)> {
        let mut t = Timer::new(is_wide, false);
        t.control = control;
        t.compare = [compare; 2];
        t.set_up();
        let mut out = Vec::new();
        let (mut since, mut level) = (0, t.levels[0]);
        while out.len() < 7 && t.seen < 10_000_000 {
            t.advance(t.next());
            if t.levels[0] != level {
                out.push((level, t.seen - since));
                (since, level) = (t.seen, t.levels[0]);
            }
        }
        out.split_off(3.min(out.len()))
    }

    #[test]
    fn waves_have_the_lengths_of_the_data_sheet() {
        // Fast, by 64, high for one tick more than the value: `analogWrite(6, 99)`.
        assert_eq!(wave([0x83, 3], 99, false)[..2], [(true, 6_400), (false, 9_984)]);
        // Up and down, by 64, 510 ticks: `analogWrite(9, 100)`, 490 Hz at 16 MHz.
        assert_eq!(wave([0x81, 3], 100, true)[..2], [(true, 12_800), (false, 19_840)]);
        // Changes at each match: `tone`.
        assert_eq!(wave([0x42, 2], 124, false)[..2], [(true, 1_000), (false, 1_000)]);
    }

    #[test]
    fn the_ends_of_a_wave_are_steady() {
        // Without the spike of the fast one, a value of zero is no light at all.
        let up_and_down = |compare| wave([0x81, 3], compare, true).len();
        assert_eq!((up_and_down(0), up_and_down(255)), (0, 0));
        assert_eq!(wave([0x83, 3], 0, false)[0], (true, 64));
    }
}
