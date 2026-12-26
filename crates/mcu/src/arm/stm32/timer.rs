//! The timers of an STM32: they count, compare, catch edges and make waves. Between two moments that
//! matter nothing is worked out, only how often they ticked.

const RUNS: u32 = 1;
const NO_UPDATE: u32 = 1 << 1;
const ONLY_OVERFLOW: u32 = 1 << 2;
const ONCE: u32 = 1 << 3;
const DOWN: u32 = 1 << 4;
const TOP_LATER: u32 = 1 << 7;

/// What happened since the last look, a bit for each: 0 is an update, 1 to 4 the channels.
pub(super) type Happened = u8;

#[derive(Clone, Copy, Debug)]
pub(super) struct Timer {
    /// Timer 1, with outputs that need to be let go and their opposites.
    is_big: bool,
    control: u32,
    master: u32,
    slave: u32,
    pub listens: u32,
    pub status: u32,
    modes: [u32; 2],
    channels: u32,
    count: u32,
    is_down: bool,
    /// Those that are written, and those that count now.
    prescale: u32,
    divides: u32,
    top: u32,
    end: u32,
    compare: [u32; 4],
    active: [u32; 4],
    repeat: u32,
    left: u32,
    brake: u32,
    burst: u32,
    /// The waves before their direction is chosen.
    waves: [bool; 4],
    /// The levels at its pins when they are inputs.
    around: [bool; 4],
    /// Edges that a channel lets pass until it catches one.
    skipped: [u8; 4],
    /// The moment at which it got to its count.
    seen: u64,
    /// Cycles of the processor for each of the timer.
    pub slow: u64,
    pub happened: Happened,
    /// Whether the converter begins by it.
    pub is_wanted: bool,
}

impl Timer {
    pub fn new(is_big: bool) -> Timer {
        Timer {
            is_big,
            control: 0,
            master: 0,
            slave: 0,
            listens: 0,
            status: 0,
            modes: [0; 2],
            channels: 0,
            count: 0,
            is_down: false,
            prescale: 0,
            divides: 0,
            top: 0xFFFF,
            end: 0xFFFF,
            compare: [0; 4],
            active: [0; 4],
            repeat: 0,
            left: 0,
            brake: 0,
            burst: 0,
            waves: [false; 4],
            around: [false; 4],
            skipped: [0; 4],
            seen: 0,
            slow: 1,
            happened: 0,
            is_wanted: false,
        }
    }

    /// The eight bits that say what a channel does.
    fn mode(&self, k: usize) -> u32 {
        self.modes[k / 2] >> (8 * (k % 2)) & 0xFF
    }

    fn is_output(&self, k: usize) -> bool {
        self.mode(k) & 3 == 0
    }

    fn is_centered(&self) -> bool {
        self.control >> 5 & 3 != 0
    }

    /// It counts what comes from outside, and not its clock.
    fn is_outer(&self) -> bool {
        matches!(self.slave & 7, 1..=3 | 7)
    }

    fn is_open(&self) -> bool {
        self.slave & 7 != 5 || self.trigger_level()
    }

    fn runs(&self) -> bool {
        self.control & RUNS != 0 && !self.is_outer() && self.end != 0 && self.is_open()
    }

    fn tick(&self) -> u64 {
        self.slow * u64::from(self.divides + 1)
    }

    /// Ticks until it gets to a count that matters. `all` also counts channels that nobody looks at.
    fn far(&self, all: bool) -> u32 {
        let (count, end) = (self.count, self.end);
        let up = !self.is_down;
        let over = match (self.is_centered(), up) {
            (true, true) if count < end => end - count,
            (true, false) if count > 0 => count,
            (true, _) => 1,
            (false, true) if count <= end => end - count + 1,
            (false, true) => 0x1_0000 - count.min(0xFFFF),
            (false, false) => count + 1,
        };
        let heard = self.listens | self.listens >> 8;
        (0..4).fold(over, |least, k| {
            let on = self.channels >> (4 * k) & 5 != 0 || heard >> (k + 1) & 1 != 0;
            if !self.is_output(k) || !(all || on || self.is_wanted) {
                return least;
            }
            let at = self.active[k];
            match up {
                true if at > count => least.min(at - count),
                false if at < count => least.min(count - at),
                _ => least,
            }
        })
    }

    /// The cycle at which something happens that somebody has to know.
    pub fn next(&self) -> u64 {
        let drives = self.channels & 0x5555 != 0;
        if !self.runs() || !(drives || self.listens != 0 || self.is_wanted) {
            return u64::MAX;
        }
        self.seen + u64::from(self.far(false)) * self.tick()
    }

    /// Counts up to a moment.
    pub fn catch_up(&mut self, now: u64) {
        if !self.runs() {
            self.seen = now;
            return;
        }
        loop {
            let ticks = (now.saturating_sub(self.seen) / self.tick()) as u32;
            let far = self.far(true);
            if ticks < far {
                self.count = if self.is_down { self.count - ticks } else { self.count + ticks };
                self.seen += u64::from(ticks) * self.tick();
                return;
            }
            self.seen += u64::from(far) * self.tick();
            self.walk(far);
            if !self.runs() {
                self.seen = now;
                return;
            }
        }
    }

    /// Goes so many ticks, to a count that matters.
    fn walk(&mut self, far: u32) {
        let mut turns = false;
        let mut over = false;
        if self.is_down {
            if far > self.count {
                (self.count, over) = (self.end, true);
            } else {
                self.count -= far;
                turns = self.is_centered() && self.count == 0;
            }
        } else {
            self.count += far;
            if self.is_centered() {
                turns = self.count >= self.end;
            } else if self.count > self.end && (self.count == self.end + 1 || self.count > 0xFFFF) {
                over = true;
                self.count = 0;
            }
        }
        if over || turns {
            // A compare that is never reached counts as reached at the end.
            for k in 0..4 {
                if self.is_output(k) && self.active[k] > self.end {
                    self.flag(k);
                }
            }
            self.is_down ^= turns;
            if self.left == 0 {
                self.update(true);
            } else {
                self.left -= 1;
            }
        }
        self.arrive();
    }

    fn flag(&mut self, k: usize) {
        self.status |= 2 << k;
        self.happened |= 2 << k;
    }

    /// It has a new count.
    fn arrive(&mut self) {
        for k in 0..4 {
            if !self.is_output(k) {
                continue;
            }
            if self.count == self.active[k] {
                let tells = match self.control >> 5 & 3 {
                    1 => self.is_down,
                    2 => !self.is_down,
                    _ => true,
                };
                if tells {
                    self.flag(k);
                }
                match self.mode(k) >> 4 & 7 {
                    1 => self.waves[k] = true,
                    2 => self.waves[k] = false,
                    3 => self.waves[k] ^= true,
                    _ => {}
                }
            }
        }
        self.see_waves();
    }

    /// Those waves that follow from the count alone.
    fn see_waves(&mut self) {
        for k in 0..4 {
            if !self.is_output(k) {
                continue;
            }
            let (count, at) = (self.count, self.active[k]);
            let is_on = if self.is_down { count <= at } else { count < at };
            self.waves[k] = match self.mode(k) >> 4 & 7 {
                4 => false,
                5 => true,
                6 => is_on,
                7 => !is_on,
                _ => self.waves[k],
            };
        }
    }

    /// What is written counts from now on.
    fn update(&mut self, tells: bool) {
        if self.control & NO_UPDATE != 0 {
            return;
        }
        self.divides = self.prescale;
        self.end = self.top;
        self.active = self.compare;
        self.left = if self.is_big { self.repeat } else { 0 };
        if tells {
            self.status |= 1;
            self.happened |= 1;
        }
        if self.control & ONCE != 0 {
            self.control &= !RUNS;
        }
    }

    fn restart(&mut self) {
        self.count = 0;
        self.is_down = self.control & DOWN != 0 && !self.is_centered();
        let is_once = self.control & ONCE;
        self.control &= !ONCE;
        self.update(self.control & ONLY_OVERFLOW == 0);
        self.control |= is_once;
        if self.is_down {
            self.count = self.end;
        }
        self.arrive();
    }

    pub fn read(&mut self, at: u32, now: u64) -> u32 {
        self.catch_up(now);
        match at {
            0x00 => self.control & !DOWN | if self.is_down { DOWN } else { 0 },
            0x04 => self.master,
            0x08 => self.slave,
            0x0C => self.listens,
            0x10 => self.status,
            0x18 | 0x1C => self.modes[(at as usize - 0x18) / 4],
            0x20 => self.channels,
            0x24 => self.count,
            0x28 => self.prescale,
            0x2C => self.top,
            0x30 => self.repeat,
            0x34..=0x40 => {
                let k = (at as usize - 0x34) / 4;
                if !self.is_output(k) {
                    self.status &= !(2 << k);
                }
                self.compare[k]
            }
            0x44 => self.brake,
            0x48 => self.burst,
            _ => 0,
        }
    }

    pub fn write(&mut self, at: u32, value: u32, now: u64) {
        self.catch_up(now);
        let short = value & 0xFFFF;
        match at {
            0x00 => {
                self.control = short;
                if !self.is_centered() {
                    self.is_down = short & DOWN != 0;
                }
            }
            0x04 => self.master = short,
            0x08 => self.slave = short,
            0x0C => self.listens = short,
            0x10 => self.status &= short,
            0x14 => {
                if short & 1 != 0 {
                    self.restart();
                }
                for k in (0..4).filter(|k| short >> (k + 1) & 1 != 0) {
                    if !self.is_output(k) {
                        self.compare[k] = self.count;
                    }
                    self.flag(k);
                }
                if short & 1 << 6 != 0 {
                    self.status |= 1 << 6;
                }
            }
            0x18 | 0x1C => self.modes[(at as usize - 0x18) / 4] = short,
            0x20 => self.channels = short,
            0x24 => self.count = short,
            0x28 => self.prescale = short,
            0x2C => {
                self.top = short;
                if self.control & TOP_LATER == 0 {
                    self.end = short;
                }
            }
            0x30 => self.repeat = value & 0xFF,
            0x34..=0x40 => {
                let k = (at as usize - 0x34) / 4;
                self.compare[k] = short;
                if self.is_output(k) && self.mode(k) & 8 == 0 {
                    self.active[k] = short;
                }
            }
            0x44 => self.brake = short,
            0x48 => self.burst = short,
            _ => {}
        }
        self.see_waves();
    }

    /// Whether the program gave it a pin.
    pub fn drives(&self, k: usize, opposite: bool) -> bool {
        let bit = 4 * k + if opposite { 2 } else { 0 };
        self.is_output(k) && self.channels >> bit & 1 != 0
    }

    /// The level at a pin of its own, or None if it lets go of it. `opposite` is the second pin.
    pub fn level(&self, k: usize, opposite: bool) -> Option<bool> {
        let bits = self.channels >> (4 * k);
        let bits = if opposite { bits >> 2 } else { bits };
        if !self.is_output(k) {
            return None;
        }
        if self.is_big && (self.brake & 1 << 15 == 0 || bits & 1 == 0) {
            return None;
        }
        Some(bits & 1 != 0 && self.waves[k] ^ (bits & 2 != 0) ^ opposite)
    }

    /// Whether it asks for the processor, and which transfers it asks for.
    pub fn asks(&self) -> u32 {
        self.status & self.listens & 0x7F
    }

    pub fn transfers(&self, happened: Happened) -> u32 {
        u32::from(happened) & self.listens >> 8
    }

    /// Something happened that begins a conversion if it follows this timer.
    pub fn sends_out(&self, happened: Happened) -> bool {
        match self.master >> 4 & 7 {
            2 => happened & 1 != 0,
            3 => happened & 2 != 0,
            k @ 4..=7 => happened >> (k - 3) & 1 != 0 && self.waves[k as usize - 4],
            _ => false,
        }
    }

    fn polarity(&self, k: usize) -> bool {
        self.channels >> (4 * k + 1) & 1 != 0
    }

    /// Its input while it is only open now and then.
    fn trigger_level(&self) -> bool {
        match self.slave >> 4 & 7 {
            5 => self.around[0] != self.polarity(0),
            6 => self.around[1] != self.polarity(1),
            _ => false,
        }
    }

    /// The level at one of its pins changes.
    pub fn see(&mut self, input: usize, level: bool, now: u64) {
        if self.around[input] == level {
            return;
        }
        self.catch_up(now);
        self.around[input] = level;
        for k in 0..4 {
            // A channel listens to its own pin, or to that of its neighbour.
            let from = match self.mode(k) & 3 {
                1 => k,
                2 => k ^ 1,
                _ => continue,
            };
            let is_on = self.channels >> (4 * k) & 1 != 0;
            if from != input || !is_on || level == self.polarity(k) {
                continue;
            }
            self.skipped[k] += 1;
            if self.skipped[k] >= 1 << (self.mode(k) >> 2 & 3) {
                self.skipped[k] = 0;
                self.compare[k] = self.count;
                if self.status & 2 << k != 0 {
                    self.status |= 0x200 << k;
                }
                self.flag(k);
            }
        }
        if input > 1 {
            return;
        }
        let which = self.slave >> 4 & 7;
        let rises = level != self.polarity(input);
        let is_trigger = match which {
            4 => input == 0,
            5 => input == 0 && rises,
            6 => input == 1 && rises,
            _ => false,
        };
        let on = self.control & RUNS != 0;
        match self.slave & 7 {
            mode @ 1..=3 if on => {
                // Mode 1 counts the edges of the second pin, mode 2 those of the first, mode 3 both.
                if mode == 3 || (mode == 1) == (input == 1) {
                    let [a, b] = [0, 1].map(|k| self.around[k] != self.polarity(k));
                    self.is_down = if input == 0 { a == b } else { a != b };
                    self.count_one();
                }
            }
            4 if is_trigger => {
                self.status |= 1 << 6;
                self.restart();
            }
            6 if is_trigger => {
                self.status |= 1 << 6;
                self.control |= RUNS;
            }
            7 if is_trigger && on => self.count_one(),
            _ => {}
        }
    }

    fn count_one(&mut self) {
        if self.end == 0 {
            return;
        }
        // Also for counts that don't matter otherwise.
        if self.is_down && self.count > 0 {
            self.count -= 1;
            self.arrive();
        } else if !self.is_down && self.count < self.end {
            self.count += 1;
            self.arrive();
        } else {
            self.walk(1);
        }
    }
}
