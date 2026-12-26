//! The ways of interrupts: 77 sources, each led to one of 31 lines, and which of those comes first.

/// Where the controller has its registers.
const PRIORITIES: u32 = 0x10;
const LEAST: u32 = 0x90;

#[derive(Clone, Copy, Debug)]
pub struct Lines {
    /// The sources that want something now.
    wants: u128,
    /// The line of each source.
    ways: [u8; 77],
    /// The lines that are up, before anything holds them back.
    up: u32,
    enabled: u32,
    /// Lines that take an edge, and those edges that nobody has cleared.
    edges: u32,
    latched: u32,
    priorities: [u8; 32],
    least: u8,
    /// What only keeps its value: the controller of the other mode, and the clock beside it.
    others: [u32; 8],
}

impl Default for Lines {
    fn default() -> Lines {
        Lines {
            wants: 0,
            ways: [0; 77],
            up: 0,
            enabled: 0,
            edges: 0,
            latched: 0,
            priorities: [0; 32],
            least: 0,
            others: [0; 8],
        }
    }
}

impl Lines {
    fn settle(&mut self) {
        let (mut up, mut left) = (0u32, self.wants);
        while left != 0 {
            up |= 1 << self.ways[left.trailing_zeros() as usize];
            left &= left - 1;
        }
        // Line 0 leads nowhere.
        up &= !1;
        self.latched |= up & !self.up & self.edges;
        self.up = up;
    }

    /// Whether anything is different by that.
    pub fn raise(&mut self, source: u8, is_on: bool) -> bool {
        let bit = 1u128 << source;
        let was = self.wants;
        self.wants = if is_on { was | bit } else { was & !bit };
        if was == self.wants {
            return false;
        }
        self.settle();
        true
    }

    pub fn wants(&self, source: u8) -> bool {
        self.wants >> source & 1 != 0
    }

    pub fn set_way(&mut self, source: usize, line: u8) {
        if let Some(way) = self.ways.get_mut(source) {
            *way = line;
            self.settle();
        }
    }

    /// The lines that wait, if they are switched on.
    pub fn pending(&self) -> u32 {
        (self.up & !self.edges | self.latched) & self.enabled
    }

    pub fn first(&self) -> Option<u32> {
        let mut left = self.pending();
        let mut best = None;
        while left != 0 {
            let line = left.trailing_zeros();
            left &= left - 1;
            let priority = self.priorities[line as usize];
            if priority > 0
                && priority >= self.least
                && best.is_none_or(|(p, _): (u8, u32)| priority > p)
            {
                best = Some((priority, line));
            }
        }
        best.map(|b| b.1)
    }

    pub fn read(&self, at: u32) -> u32 {
        match at & 0x1FFF {
            0x1000 => self.enabled,
            0x1004 => self.edges,
            0x100C => self.pending(),
            k @ 0x1010..=0x108C => self.priorities[((k - 0x1010) / 4) as usize].into(),
            0x1090 => self.least.into(),
            k @ 0x1800..=0x181C => self.others[((k - 0x1800) / 4) as usize],
            _ => 0,
        }
    }

    pub fn write(&mut self, at: u32, value: u32) {
        match at & 0x1FFF {
            0x1000 => self.enabled = value,
            0x1004 => {
                self.edges = value;
                self.latched &= value;
            }
            0x1008 => self.latched &= !value,
            k if (0x1000 + PRIORITIES..0x1000 + LEAST).contains(&k) => {
                self.priorities[((k - 0x1010) / 4) as usize] = value as u8 & 15;
            }
            0x1090 => self.least = value as u8,
            k @ 0x1800..=0x181C => self.others[((k - 0x1800) / 4) as usize] = value,
            _ => {}
        }
        self.settle();
    }
}
