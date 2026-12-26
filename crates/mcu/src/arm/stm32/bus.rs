//! SPI of an STM32: a clock, a wire out and a wire in, bit by bit.

const HEARD: u32 = 1;
const EMPTY: u32 = 2;
const WRONG: u32 = 1 << 5;
const OVERRUN: u32 = 1 << 6;
const BUSY: u32 = 1 << 7;

#[derive(Clone, Copy, Debug)]
struct Frame {
    out: u32,
    heard: u32,
    begun: u64,
    /// Halves of the clock that are over.
    halves: u32,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Bus {
    controls: [u32; 2],
    status: u32,
    check: u32,
    waits: Option<u16>,
    frame: Option<Frame>,
    data: u16,
    out: bool,
    pub input: bool,
    pub slow: u64,
}

impl Default for Bus {
    fn default() -> Bus {
        Bus {
            controls: [0; 2],
            status: EMPTY,
            check: 7,
            waits: None,
            frame: None,
            data: 0,
            out: false,
            input: false,
            slow: 1,
        }
    }
}

impl Bus {
    /// It is on, and makes the clock.
    pub fn leads(&self) -> bool {
        self.controls[0] & 0x44 == 0x44
    }

    fn half(&self) -> u64 {
        self.slow << (self.controls[0] >> 3 & 7)
    }

    fn width(&self) -> u32 {
        if self.controls[0] & 1 << 11 != 0 { 16 } else { 8 }
    }

    fn begin(&mut self, value: u16, now: u64) {
        // The first bit that goes out is the highest one here.
        let value = u32::from(value);
        let out = match (self.width(), self.controls[0] & 1 << 7 != 0) {
            (8, false) => value << 24,
            (8, true) => value.reverse_bits(),
            (_, false) => value << 16,
            (_, true) => value.reverse_bits(),
        };
        self.frame = Some(Frame { out, heard: 0, begun: now, halves: 0 });
        self.status |= EMPTY;
        if self.controls[0] & 1 == 0 {
            self.out = out >> 31 != 0;
        }
    }

    pub fn clock(&self) -> bool {
        let rests = self.controls[0] & 2 != 0;
        self.frame.is_some_and(|f| f.halves % 2 != 0) != rests
    }

    pub fn output(&self) -> bool {
        self.out
    }

    pub fn next(&self) -> u64 {
        self.frame.map_or(u64::MAX, |f| f.begun + self.half() * u64::from(f.halves + 1))
    }

    pub fn look(&mut self, now: u64) {
        let late = self.controls[0] & 1 != 0;
        while let Some(f) = &mut self.frame {
            let half = self.slow << (self.controls[0] >> 3 & 7);
            let at = f.begun + half * u64::from(f.halves + 1);
            if at > now {
                return;
            }
            f.halves += 1;
            // Bits are read at the first change of the clock and put out at the second, or the other
            // way round.
            let first = f.halves % 2 != 0;
            if first != late {
                f.heard = f.heard << 1 | u32::from(self.input);
            } else if late || f.halves / 2 < if self.controls[0] & 1 << 11 != 0 { 16 } else { 8 } {
                self.out = f.out << (f.halves / 2) >> 31 != 0;
            }
            if f.halves < self.width() * 2 {
                continue;
            }
            let Some(f) = self.frame.take() else { return };
            let heard = if self.controls[0] & 1 << 7 != 0 {
                f.heard.reverse_bits() >> (32 - self.width())
            } else {
                f.heard
            };
            if self.status & HEARD != 0 {
                self.status |= OVERRUN;
            } else {
                self.data = heard as u16;
                self.status |= HEARD;
            }
            match self.waits.take() {
                Some(value) => self.begin(value, at),
                None => self.status &= !BUSY,
            }
        }
    }

    pub fn read(&mut self, at: u32) -> u32 {
        match at {
            0x00 | 0x04 => self.controls[at as usize / 4],
            0x08 => {
                let status = self.status;
                if self.status & HEARD == 0 {
                    self.status &= !OVERRUN;
                }
                status
            }
            0x0C => {
                self.status &= !HEARD;
                self.data.into()
            }
            0x10 => self.check,
            _ => 0,
        }
    }

    pub fn write(&mut self, at: u32, value: u32, now: u64) {
        match at {
            0x00 => {
                self.controls[0] = value & 0xFFFF;
                self.status &= !WRONG;
                // It leads only while its choosing pin is high, and that may be done inside.
                if value & 4 != 0 && value & 1 << 9 != 0 && value & 1 << 8 == 0 {
                    self.controls[0] &= !0x44;
                    self.status |= WRONG;
                }
            }
            0x04 => self.controls[1] = value & 0xFF,
            0x0C if self.leads() => {
                self.status |= BUSY;
                if self.frame.is_none() {
                    self.begin(value as u16, now);
                } else {
                    self.waits = Some(value as u16);
                    self.status &= !EMPTY;
                }
            }
            0x10 => self.check = value & 0xFFFF,
            _ => {}
        }
    }

    pub fn asks(&self) -> bool {
        let two = self.controls[1];
        self.status & EMPTY != 0 && two & 1 << 7 != 0
            || self.status & HEARD != 0 && two & 1 << 6 != 0
            || self.status & (OVERRUN | WRONG) != 0 && two & 1 << 5 != 0
    }

    /// Whether it wants a transfer: out, and in.
    pub fn transfers(&self) -> (bool, bool) {
        let two = self.controls[1];
        let sends = two & 2 != 0 && self.leads() && self.status & EMPTY != 0;
        (sends, two & 1 != 0 && self.status & HEARD != 0)
    }
}
