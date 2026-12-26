//! I²C of an STM32F1 as a master, bit by bit on two lines that everybody only pulls low.

const STARTED: u32 = 1;
const ADDRESSED: u32 = 1 << 1;
const FINISHED: u32 = 1 << 2;
const HEARD: u32 = 1 << 6;
const EMPTY: u32 = 1 << 7;
const LOST: u32 = 1 << 9;
const REFUSED: u32 = 1 << 10;

const LEADS: u32 = 1;
const BUSY: u32 = 1 << 1;
const SENDS: u32 = 1 << 2;

const START: u32 = 1 << 8;
const STOP: u32 = 1 << 9;
const ANSWER: u32 = 1 << 10;
const NEXT: u32 = 1 << 11;

/// What it is doing on the lines.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Does {
    Rests,
    /// Both lines are let go, then the data line falls.
    Begins(u8),
    /// The clock is low, and the program has to say how it goes on.
    Waits,
    /// A bit of a byte, the ninth being the answer: just fallen, low, going up, or high.
    Falls(u8),
    Low(u8),
    Rises(u8),
    High(u8),
    Ends(u8),
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Wire {
    controls: [u32; 2],
    own: [u32; 2],
    speed: u32,
    rise: u32,
    status: u32,
    second: u32,
    was_read: bool,
    data: u8,
    waits: Option<u8>,
    shift: u8,
    /// The byte is an address.
    is_address: bool,
    /// The address asked the other one to talk.
    was_for_hearing: bool,
    /// It hears a byte instead of sending one.
    hears: bool,
    /// A byte that came while the last one wasn't read yet.
    second_byte: Option<u8>,
    /// What it answers to this byte, and what it was told to answer as the byte began.
    answers: bool,
    ahead: bool,
    does: Does,
    due: u64,
    /// What it does to the lines: false pulls them low.
    pub clock: bool,
    pub line: bool,
    /// The levels that they have.
    pub around: [bool; 2],
    pub slow: u64,
}

impl Default for Wire {
    fn default() -> Wire {
        Wire {
            controls: [0; 2],
            own: [0; 2],
            speed: 0,
            rise: 2,
            status: 0,
            second: 0,
            was_read: false,
            data: 0,
            waits: None,
            shift: 0,
            is_address: false,
            was_for_hearing: false,
            hears: false,
            second_byte: None,
            answers: false,
            ahead: false,
            does: Does::Rests,
            due: u64::MAX,
            clock: true,
            line: true,
            around: [true; 2],
            slow: 1,
        }
    }
}

impl Wire {
    pub fn is_on(&self) -> bool {
        self.controls[0] & 1 != 0
    }

    /// Cycles for which the clock is low, and high.
    fn times(&self) -> (u64, u64) {
        let step = u64::from(self.speed & 0xFFF).max(1) * self.slow;
        match self.speed >> 14 {
            0 | 1 => (step, step),
            2 => (2 * step, step),
            _ => (16 * step, 9 * step),
        }
    }

    /// Cycles by which its data comes after the clock has fallen. If both fell at once, others could
    /// take it for the start or the end of a talk.
    fn hold(&self) -> u64 {
        (4 * self.slow).min(self.times().0 / 4)
    }

    pub fn next(&self) -> u64 {
        self.due
    }

    fn go(&mut self, does: Does, due: u64) {
        (self.does, self.due) = (does, due);
    }

    /// Holds the clock low until the program has done its part.
    fn wait(&mut self, now: u64) {
        self.clock = false;
        self.go(Does::Waits, u64::MAX);
        self.go_on(now);
    }

    /// Begins with a byte, if the program has done its part.
    fn go_on(&mut self, now: u64) {
        let one = self.controls[0];
        match self.does {
            Does::Rests if one & START != 0 && self.around == [true; 2] => {
                self.go(Does::Begins(1), now + self.times().1);
            }
            Does::Waits if self.status & (STARTED | ADDRESSED) == 0 => {
                if one & (START | STOP) != 0 && self.waits.is_none() {
                    let low = self.times().0;
                    if one & STOP != 0 {
                        self.go(Does::Ends(0), now + low / 2);
                    } else {
                        self.go(Does::Begins(0), now + low);
                    }
                } else if self.second & SENDS != 0 {
                    if let Some(byte) = self.waits.take() {
                        self.status |= EMPTY;
                        self.byte(byte, now);
                    }
                } else if self.was_for_hearing && self.second_byte.is_none() && !self.is_over() {
                    self.hears = true;
                    self.byte(0xFF, now);
                }
            }
            _ => {}
        }
    }

    /// The other one was refused or told that nothing more is wanted.
    fn is_over(&self) -> bool {
        self.hears && !self.answers
    }

    fn byte(&mut self, value: u8, now: u64) {
        self.status &= !FINISHED;
        self.shift = value;
        self.ahead = self.controls[0] & ANSWER != 0;
        self.put(0);
        self.go(Does::Low(0), now + self.times().0);
    }

    /// Puts a bit on the line while the clock is low.
    fn put(&mut self, bit: u8) {
        self.clock = false;
        self.line = match (bit, self.hears) {
            (8, true) => !self.answers,
            (8, false) | (_, true) => true,
            _ => self.shift >> 7 != 0,
        };
    }

    pub fn look(&mut self, now: u64) {
        if self.due > now {
            return;
        }
        let (low, high) = self.times();
        match self.does {
            Does::Rests | Does::Waits => self.due = u64::MAX,
            // For a start in the middle of a talk both lines go up first.
            Does::Begins(0) => {
                (self.clock, self.line) = (true, true);
                self.go(Does::Begins(1), now + high + low / 2);
            }
            Does::Begins(1) => {
                self.line = false;
                self.go(Does::Begins(2), now + high);
            }
            Does::Begins(_) => {
                self.controls[0] &= !START;
                self.status = self.status & !(FINISHED | EMPTY) | STARTED;
                self.second = LEADS | BUSY;
                (self.is_address, self.hears, self.second_byte) = (true, false, None);
                self.wait(now);
            }
            Does::Falls(bit) => {
                self.put(bit);
                self.go(Does::Low(bit), now + low - self.hold());
            }
            Does::Low(bit) => {
                self.clock = true;
                self.go(Does::Rises(bit), u64::MAX);
                if self.around[0] {
                    self.rose(now);
                }
            }
            // The other one holds the clock low until it is ready.
            Does::Rises(_) => self.due = u64::MAX,
            Does::High(bit) => self.after(bit, now),
            Does::Ends(0) => {
                self.line = false;
                self.go(Does::Ends(1), now + low / 2);
            }
            Does::Ends(1) => {
                self.clock = true;
                self.go(Does::Ends(2), now + high);
            }
            Does::Ends(_) => {
                self.line = true;
                self.controls[0] &= !STOP;
                self.status &= !(EMPTY | FINISHED);
                self.second = 0;
                self.waits = None;
                self.go(Does::Rests, u64::MAX);
                self.go_on(now);
            }
        }
    }

    fn rose(&mut self, now: u64) {
        if let Does::Rises(bit) = self.does {
            self.go(Does::High(bit), now + self.times().1);
        }
    }

    /// The clock was high for long enough.
    fn after(&mut self, bit: u8, now: u64) {
        let level = self.around[1];
        if bit < 8 {
            self.shift = self.shift << 1 | u8::from(level);
            if !self.hears && self.line && !level {
                // Somebody else talks as well.
                self.status |= LOST;
                self.second = 0;
                (self.clock, self.line) = (true, true);
                self.go(Does::Rests, u64::MAX);
                return;
            }
            if bit == 7 && self.hears {
                // It can be told a byte ahead.
                let is_ahead = self.controls[0] & NEXT != 0;
                self.answers = if is_ahead { self.ahead } else { self.controls[0] & ANSWER != 0 };
            }
            self.clock = false;
            self.go(Does::Falls(bit + 1), now + self.hold());
            return;
        }
        self.clock = false;
        self.line = true;
        if self.hears {
            if self.status & HEARD == 0 {
                self.data = self.shift;
                self.status |= HEARD;
            } else {
                self.second_byte = Some(self.shift);
                self.status |= FINISHED;
            }
        } else if level {
            self.status |= REFUSED;
            self.status &= !FINISHED;
            self.is_address = false;
            self.was_for_hearing = false;
            // Nothing more goes out until the program ends or begins again.
            self.waits = None;
        } else if self.is_address {
            self.is_address = false;
            self.status |= ADDRESSED;
            // The lowest bit of the address says who talks.
            if self.was_for_hearing {
                self.answers = true;
            } else {
                self.second |= SENDS;
                self.status |= EMPTY;
            }
        } else if self.waits.is_none() {
            self.status |= FINISHED;
        }
        self.wait(now);
    }

    /// The levels of the two lines change.
    pub fn see(&mut self, which: usize, level: bool, now: u64) {
        self.around[which] = level;
        if which == 0 && level {
            self.rose(now);
        }
        self.go_on(now);
    }

    pub fn read(&mut self, at: u32, now: u64) -> u32 {
        match at {
            0x00 | 0x04 => self.controls[at as usize / 4],
            0x08 | 0x0C => self.own[(at as usize - 8) / 4],
            0x10 => {
                if self.status & HEARD != 0 {
                    self.status &= !(HEARD | FINISHED);
                    let value = self.data;
                    if let Some(byte) = self.second_byte.take() {
                        self.data = byte;
                        self.status |= HEARD;
                    }
                    self.go_on(now);
                    return value.into();
                }
                self.data.into()
            }
            0x14 => {
                // Only a look that shows the answer to the address counts. ST's own library reads the
                // second register first, so that nothing is cleared too early.
                self.was_read = self.status & ADDRESSED != 0;
                self.status
            }
            0x18 => {
                if std::mem::take(&mut self.was_read) && self.status & ADDRESSED != 0 {
                    self.status &= !ADDRESSED;
                    self.go_on(now);
                }
                let is_low = self.around != [true; 2];
                self.second | if is_low { BUSY } else { 0 }
            }
            0x1C => self.speed,
            0x20 => self.rise,
            _ => 0,
        }
    }

    pub fn write(&mut self, at: u32, value: u32, now: u64) {
        match at {
            0x00 => {
                if value & 1 << 15 != 0 || value & 1 == 0 {
                    // Lets go of everything.
                    let (own, speed, rise) = (self.own, self.speed, self.rise);
                    let second = self.controls[1];
                    let (around, slow) = (self.around, self.slow);
                    *self = Wire { own, speed, rise, around, slow, ..Wire::default() };
                    self.controls = [value & 0xFFFF, second];
                    return;
                }
                self.controls[0] = value & 0xFFFF;
                if value & NEXT == 0 && self.second_byte.is_none() && self.does == Does::Waits {
                    self.answers |= value & ANSWER != 0;
                }
                self.go_on(now);
            }
            0x04 => self.controls[1] = value & 0x1FFF,
            0x08 | 0x0C => self.own[(at as usize - 8) / 4] = value & 0xFFFF,
            0x10 => {
                let byte = value as u8;
                if self.status & STARTED != 0 {
                    // It is the address.
                    self.status &= !STARTED;
                    self.was_for_hearing = byte & 1 != 0;
                    self.byte(byte, now);
                    return;
                }
                self.status &= !(EMPTY | FINISHED);
                self.waits = Some(byte);
                self.go_on(now);
            }
            0x14 => self.status &= value | 0xFF,
            0x1C => self.speed = value & 0xFFFF,
            0x20 => self.rise = value & 0x3F,
            _ => {}
        }
    }

    /// Whether it asks for the processor: for its work, and because of a mistake.
    pub fn asks(&self) -> (bool, bool) {
        let two = self.controls[1];
        let bytes = if two & 1 << 10 != 0 { HEARD | EMPTY } else { 0 };
        let events = self.status & (STARTED | ADDRESSED | FINISHED | 1 << 4 | bytes) != 0;
        let wrong = self.status & (LOST | REFUSED | 1 << 8 | 1 << 11) != 0;
        (events && two & 1 << 9 != 0, wrong && two & 1 << 8 != 0)
    }

    /// Whether it wants a transfer: out, and in.
    pub fn transfers(&self) -> (bool, bool) {
        let on = self.controls[1] & 1 << 11 != 0;
        let sends = self.second & SENDS != 0 && self.status & (EMPTY | ADDRESSED) == EMPTY;
        (on && sends, on && self.status & HEARD != 0)
    }
}
