//! The converters of an STM32F1, from voltages to numbers of 12 bits.

/// Twice the cycles that it looks at a voltage, by the setting of a channel.
const LOOKS: [u64; 8] = [3, 15, 27, 57, 83, 111, 143, 479];
/// Twice the cycles that it works on it.
const WORKS: u64 = 25;

const DONE: u32 = 1 << 1;
const DONE_FIRST: u32 = 1 << 2;

#[derive(Clone, Copy, Debug)]
struct Job {
    channel: u8,
    /// One of those that go before the others.
    is_first: bool,
    place: u32,
    /// When the voltage is taken, and when the number is there.
    taken: u64,
    ends: u64,
    value: Option<u16>,
}

#[derive(Clone, Copy, Default, Debug)]
pub(super) struct Sampler {
    pub status: u32,
    controls: [u32; 2],
    times: [u32; 2],
    offsets: [u32; 4],
    limits: [u32; 2],
    row: [u32; 3],
    first: u32,
    results: [u16; 4],
    data: u16,
    job: Option<Job>,
    /// Where the row goes on after those that go before.
    goes_on: Option<u32>,
    /// Half a cycle of its clock, in cycles of the processor.
    pub half: u64,
    /// A number is there that has to be moved away.
    pub is_new: bool,
}

impl Sampler {
    pub fn is_on(&self) -> bool {
        self.controls[1] & 1 != 0
    }

    fn length(&self) -> u32 {
        (self.row[0] >> 20 & 15) + 1
    }

    fn channel(&self, place: u32) -> u8 {
        (self.row[2 - (place / 6) as usize] >> (5 * (place % 6)) & 31) as u8
    }

    fn time(&self, channel: u8) -> u64 {
        let k = u32::from(channel);
        let bits = if k < 10 { self.times[1] >> (3 * k) } else { self.times[0] >> (3 * (k - 10)) };
        LOOKS[(bits & 7) as usize]
    }

    fn begin(&mut self, channel: u8, is_first: bool, place: u32, now: u64) {
        let taken = now + self.time(channel) * self.half;
        let ends = taken + WORKS * self.half;
        self.job = Some(Job { channel, is_first, place, taken, ends, value: None });
    }

    /// Begins with the row of channels.
    pub fn start(&mut self, now: u64) {
        if self.is_on() && self.job.is_none() {
            self.status |= 1 << 4;
            self.begin(self.channel(0), false, 0, now);
        }
    }

    fn first_channel(&self, place: u32) -> u8 {
        // The last ones of the four places are used if there are fewer.
        let from = 3 - (self.first >> 20 & 3);
        (self.first >> (5 * (from + place)) & 31) as u8
    }

    pub fn start_first(&mut self, now: u64) {
        if !self.is_on() {
            return;
        }
        if let Some(job) = self.job.filter(|j| !j.is_first) {
            self.goes_on = Some(job.place);
        }
        self.status |= 1 << 3;
        self.begin(self.first_channel(0), true, 0, now);
    }

    /// What begins the row from outside, if the program allows it.
    pub fn trigger(&self) -> Option<u32> {
        (self.is_on() && self.controls[1] & 1 << 20 != 0).then_some(self.controls[1] >> 17 & 7)
    }

    pub fn next(&self) -> u64 {
        self.job.map_or(u64::MAX, |j| if j.value.is_none() { j.taken } else { j.ends })
    }

    /// Does what is due. Gives the channel whose voltage it has to know now.
    pub fn look(&mut self, now: u64) -> Option<u8> {
        let job = self.job?;
        if job.value.is_none() {
            return (job.taken <= now).then_some(job.channel);
        }
        if job.ends > now {
            return None;
        }
        let value = job.value.unwrap_or(0);
        let left = self.controls[1] & 1 << 11 != 0;
        let is_row = self.controls[0] & 1 << 8 != 0;
        self.job = None;
        self.guard(job, value);
        if job.is_first {
            let offset = self.offsets[job.place as usize & 3] as i32;
            let out = i32::from(value) - offset;
            self.results[job.place as usize & 3] = (if left { out << 3 } else { out }) as u16;
            if is_row && job.place < (self.first >> 20 & 3) {
                self.begin(self.first_channel(job.place + 1), true, job.place + 1, job.ends);
                return None;
            }
            self.status |= DONE | DONE_FIRST;
            if let Some(place) = self.goes_on.take() {
                self.begin(self.channel(place), false, place, job.ends);
            }
            return None;
        }
        self.data = if left { value << 4 } else { value };
        self.is_new = self.controls[1] & 1 << 8 != 0;
        let is_last = !is_row || job.place + 1 >= self.length();
        if !is_last {
            self.begin(self.channel(job.place + 1), false, job.place + 1, job.ends);
            return None;
        }
        self.status |= DONE;
        if self.controls[0] & 1 << 10 != 0 {
            self.start_first(job.ends);
        } else if self.controls[1] & 2 != 0 {
            self.begin(self.channel(0), false, 0, job.ends);
        }
        None
    }

    /// Says when a voltage leaves its limits.
    fn guard(&mut self, job: Job, value: u16) {
        let one = self.controls[0];
        let listens = one >> if job.is_first { 22 } else { 23 } & 1 != 0;
        let is_meant = one & 1 << 9 == 0 || one & 31 == u32::from(job.channel);
        let [high, low] = self.limits;
        if listens && is_meant && !(low..=high).contains(&value.into()) {
            self.status |= 1;
        }
    }

    pub fn give(&mut self, part: f64) {
        if let Some(job) = &mut self.job
            && job.value.is_none()
        {
            job.value = Some((part * 4096.0).clamp(0.0, 4095.0) as u16);
        }
    }

    pub fn read(&mut self, at: u32) -> u32 {
        match at {
            0x00 => self.status,
            0x04 => self.controls[0],
            0x08 => self.controls[1] & !(1 << 3 | 1 << 2 | 1 << 21 | 1 << 22),
            0x0C | 0x10 => self.times[(at as usize - 0x0C) / 4],
            0x14..=0x20 => self.offsets[(at as usize - 0x14) / 4],
            0x24 | 0x28 => self.limits[(at as usize - 0x24) / 4],
            0x2C..=0x34 => self.row[(at as usize - 0x2C) / 4],
            0x38 => self.first,
            0x3C..=0x48 => self.results[(at as usize - 0x3C) / 4].into(),
            0x4C => {
                self.status &= !DONE;
                self.is_new = false;
                self.data.into()
            }
            _ => 0,
        }
    }

    pub fn write(&mut self, at: u32, value: u32, now: u64) {
        match at {
            0x00 => self.status &= value,
            0x04 => self.controls[0] = value,
            0x08 => {
                let (was, bit) = (self.controls[1], |k: u32| value >> k & 1 != 0);
                self.controls[1] = value;
                if !bit(0) {
                    (self.job, self.goes_on) = (None, None);
                    return;
                }
                if bit(21) && bit(15) && value >> 12 & 7 == 7 {
                    self.start_first(now);
                }
                // Switching it on again without any other change begins too.
                let again = was & 1 != 0 && was & 0xFF_FFFF == value & 0xFF_FFFF && !bit(22);
                if bit(22) && bit(20) && value >> 17 & 7 == 7 || again {
                    self.start(now);
                }
            }
            0x0C | 0x10 => self.times[(at as usize - 0x0C) / 4] = value,
            0x14..=0x20 => self.offsets[(at as usize - 0x14) / 4] = value & 0xFFF,
            0x24 | 0x28 => self.limits[(at as usize - 0x24) / 4] = value & 0xFFF,
            0x2C..=0x34 => self.row[(at as usize - 0x2C) / 4] = value,
            0x38 => self.first = value,
            _ => {}
        }
    }

    pub fn asks(&self) -> bool {
        let one = self.controls[0];
        self.status & DONE != 0 && one & 1 << 5 != 0
            || self.status & DONE_FIRST != 0 && one & 1 << 7 != 0
            || self.status & 1 != 0 && one & 1 << 6 != 0
    }
}
