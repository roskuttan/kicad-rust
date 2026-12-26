//! Moves bytes between memory and the parts without the processor (DMA).

#[derive(Clone, Copy, Default, Debug)]
pub(super) struct Channel {
    pub control: u32,
    pub count: u32,
    part: u32,
    memory: u32,
    /// How many it moves in a round, and how many of them are moved.
    whole: u32,
}

/// One thing to move.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Move {
    pub from: u32,
    pub to: u32,
    /// Bytes to read and to write, as powers of two.
    pub sizes: (u32, u32),
}

#[derive(Clone, Copy, Default, Debug)]
pub(super) struct Mover {
    status: u32,
    pub channels: [Channel; 7],
}

impl Channel {
    pub fn is_on(&self) -> bool {
        self.control & 1 != 0 && self.count != 0
    }

    /// It copies from memory to memory, and waits for nobody.
    pub fn is_copy(&self) -> bool {
        self.is_on() && self.control & 1 << 14 != 0
    }

    fn urgency(&self) -> u32 {
        self.control >> 12 & 3
    }
}

impl Mover {
    /// The channel that goes first, of those that something asks for.
    pub fn first(&self, asked: u8) -> Option<usize> {
        let may = |k: &usize| {
            let c = &self.channels[*k];
            c.is_on() && (asked >> k & 1 != 0 || c.is_copy())
        };
        (0..7).filter(may).max_by_key(|k| (self.channels[*k].urgency(), 7 - k))
    }

    /// Takes one thing to move from a channel.
    pub fn take(&mut self, k: usize) -> Move {
        let c = &mut self.channels[k];
        let done = c.whole - c.count;
        let (part, memory) = (c.control >> 8 & 3, c.control >> 10 & 3);
        let step = |bit: u32, size: u32| if c.control >> bit & 1 != 0 { done << size } else { 0 };
        let at_part = c.part.wrapping_add(step(6, part)) & !((1 << part) - 1);
        let at_memory = c.memory.wrapping_add(step(7, memory)) & !((1 << memory) - 1);
        c.count -= 1;
        let to_part = c.control & 1 << 4 != 0;
        let mut flags = 0;
        if c.count == c.whole - c.whole.div_ceil(2) && c.whole > 1 {
            flags |= 4;
        }
        if c.count == 0 {
            flags |= 2;
            if c.control & 1 << 5 != 0 {
                c.count = c.whole;
            }
        }
        if flags != 0 {
            self.status |= (flags | 1) << (4 * k);
        }
        if to_part {
            Move { from: at_memory, to: at_part, sizes: (memory, part) }
        } else {
            Move { from: at_part, to: at_memory, sizes: (part, memory) }
        }
    }

    pub fn read(&self, at: u32) -> u32 {
        if at < 8 {
            return if at == 0 { self.status } else { 0 };
        }
        let Some(c) = self.channels.get((at as usize - 8) / 20) else { return 0 };
        match (at - 8) % 20 {
            0 => c.control,
            4 => c.count,
            8 => c.part,
            12 => c.memory,
            _ => 0,
        }
    }

    pub fn write(&mut self, at: u32, value: u32) {
        if at < 8 {
            if at == 4 {
                // The first flag of a channel clears all of them.
                let all = (0..7).filter(|k| value >> (4 * k) & 1 != 0);
                self.status &= !(value | all.fold(0, |sum, k| sum | 15 << (4 * k)));
            }
            return;
        }
        let Some(c) = self.channels.get_mut((at as usize - 8) / 20) else { return };
        let is_on = c.control & 1 != 0;
        match (at - 8) % 20 {
            0 => {
                if value & 1 != 0 && !is_on {
                    c.whole = c.count;
                }
                c.control = value & 0x7FFF;
            }
            4 if !is_on => c.count = value & 0xFFFF,
            8 if !is_on => c.part = value,
            12 if !is_on => c.memory = value,
            _ => {}
        }
    }

    /// The channels that ask for the processor.
    pub fn asks(&self) -> u32 {
        (0..7).fold(0, |all, k| {
            let flags = self.status >> (4 * k) & self.channels[k].control & 14;
            all | u32::from(flags != 0) << k
        })
    }
}
