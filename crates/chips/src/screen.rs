//! Small displays that glow by themselves (OLED): SSD1306 and SH1106, on I²C or SPI.

use crate::{Act, Bus, Change, Drive, Edge, Model, PLAIN, Screen, Swaps, Talks, Wire};
use crate::slave::all_addresses;
use std::sync::Arc;

const PINS: &[&str] = &[
    "SDA|D1|MOSI|SDI|DIN|D1/SDA|SDA/MOSI",
    "SCL|SCK|D0|CLK|SCLK|D0/SCL|SCK/SCL",
    "DC|D/C|D/C#|~{D/C}|SA0|A0",
    "CS|CS#|~{CS}",
    "RES|RST|RESET|RES#|~{RES}|~{RST}|~{RESET}",
    "BS0",
    "BS1",
    "BS2",
];

/// Small boards: ground, supply, clock and data, and those with SPI after that reset, D/C and select.
const ROWS: &[(usize, &[u32])] =
    &[(4, &[4, 3, 0, 0, 0, 0, 0, 0]), (7, &[4, 3, 6, 7, 5, 0, 0, 0])];

pub const MODELS: &[Model] = &[
    Model {
        names: &["SSD1306", "SSD1309", "SSD1315", "OLED-128", "OLED128", "OLED", "UG-2864", "HS96L", "GME12864",
            "GME12832", "UG-2832", "ER-OLED", "X096-2864", "X091-2832"],
        pins: PINS,
        numbers: ROWS,
        listens: &[1, 2, 3, 4, 5, 6, 7],
        least: 1.65,
        loads: true,
        make: |name| Box::new(Panel::new(Kind::Plain, name)),
        ..PLAIN
    },
    Model {
        names: &["SH1106", "SH1107", "GME12864-7"],
        pins: PINS,
        numbers: ROWS,
        listens: &[1, 2, 3, 4, 5, 6, 7],
        least: 1.65,
        loads: true,
        make: |name| Box::new(Panel::new(Kind::Wide, name)),
        ..PLAIN
    },
];

const DATA: usize = 0;
const CLOCK: usize = 1;
const CHOICE: usize = 2;
const SELECT: usize = 3;
const RESET: usize = 4;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    /// SSD1306, with 128 columns.
    Plain,
    /// SH1106, with 132 columns of which the middle ones are shown, and fewer commands.
    Wide,
}

/// What it takes with all dots at their brightest, with some and asleep, in amperes. The first is what
/// a panel of 0.96 inches takes with its own pump at 3.3 V.
const ALL: f64 = 0.034;
const AWAKE: f64 = 0.0012;
const ASLEEP: f64 = 1e-5;

/// The whole panel, with either of its two ways to be spoken to.
#[derive(Clone, Debug)]
struct Panel {
    own: Glow,
    wire: Wire,
    bus: Bus,
    is_bus: bool,
    straps: [Option<bool>; 3],
}

/// Pictures that move by themselves.
#[derive(Clone, Copy, Debug)]
struct Roll {
    since: f64,
    /// Seconds for each step.
    every: f64,
    is_left: bool,
    pages: (u8, u8),
    /// Rows for each step.
    rises: u8,
}

#[derive(Clone, Debug)]
struct Glow {
    kind: Kind,
    height: usize,
    has_power: bool,
    is_reset: bool,
    /// The level at D/C. With I²C, the lowest bit of its address.
    choice: bool,
    /// Eight pages of columns, eight dots each.
    cells: Arc<[[u8; 132]; 8]>,
    /// How many of their dots are set.
    set: u32,
    page: u8,
    column: u8,
    /// 0 along the rows, 1 down the columns, 2 within a page.
    way: u8,
    columns: (u8, u8),
    pages: (u8, u8),
    /// The bytes of a command that isn't complete.
    heard: Vec<u8>,
    is_on: bool,
    has_pump: bool,
    is_full: bool,
    is_inverse: bool,
    contrast: u8,
    start: u8,
    shift: u8,
    most: u8,
    mirrors: bool,
    turns: bool,
    wiring: u8,
    roll: Option<Roll>,
    /// The roll that was told but hasn't started.
    told: Option<Roll>,
    /// What the bytes of a talk are: the next one, and whether that holds for all others.
    control: Option<(bool, bool)>,
}

/// How many bytes follow a command.
fn more(kind: Kind, command: u8) -> usize {
    match command {
        0x81 | 0xA8 | 0xD3 | 0xD5 | 0xD9 | 0xDA | 0xDB => 1,
        0xAD if kind == Kind::Wide => 1,
        _ if kind == Kind::Wide => 0,
        0x20 | 0x8D | 0xD6 | 0x23 => 1,
        0x21 | 0x22 | 0xA3 => 2,
        0x26 | 0x27 => 6,
        0x29 | 0x2A => 5,
        _ => 0,
    }
}

fn count(cells: &[[u8; 132]; 8]) -> u32 {
    cells.iter().flatten().map(|c| c.count_ones()).sum()
}

impl Glow {
    fn new(kind: Kind, height: usize) -> Glow {
        // What the cells hold as power comes is chance. A pattern that looks like it.
        let mut cells = [[0; 132]; 8];
        let mut seed = 0x9E37_79B9_u32;
        for cell in cells.iter_mut().flatten() {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            *cell = (seed >> 8) as u8 & (seed >> 16) as u8;
        }
        Glow {
            kind,
            height,
            has_power: false,
            is_reset: false,
            choice: false,
            set: count(&cells),
            cells: Arc::new(cells),
            page: 0,
            column: 0,
            way: 2,
            columns: (0, 127),
            pages: (0, 7),
            heard: Vec::new(),
            is_on: false,
            // The SH1106 has it on from the start.
            has_pump: kind == Kind::Wide,
            is_full: false,
            is_inverse: false,
            contrast: 0x7F,
            start: 0,
            shift: 0,
            most: 63,
            mirrors: false,
            turns: false,
            wiring: 0x12,
            roll: None,
            told: None,
            control: None,
        }
    }

    /// All but what its cells hold, which stays.
    fn reset(&mut self) {
        let (cells, has_power) = (self.cells.clone(), self.has_power);
        let (is_reset, choice) = (self.is_reset, self.choice);
        let (fresh, set) = (Glow::new(self.kind, self.height), self.set);
        *self = Glow { set, cells, has_power, is_reset, choice, ..fresh };
    }

    fn works(&self) -> bool {
        self.has_power && !self.is_reset
    }

    fn draw(&mut self, byte: u8) {
        let (page, column) = (usize::from(self.page & 7), usize::from(self.column));
        if column < 132 {
            let cell = &mut Arc::make_mut(&mut self.cells)[page][column];
            self.set = self.set + byte.count_ones() - cell.count_ones();
            *cell = byte;
        }
        let next = |at: u8, (first, last): (u8, u8)| if at == last { (first, true) } else { (at + 1, false) };
        match (self.kind, self.way) {
            (Kind::Wide, _) => self.column = (self.column + 1).min(132),
            (_, 0) => {
                let (column, is_over) = next(self.column & 127, self.columns);
                self.column = column & 127;
                if is_over {
                    self.page = next(self.page, self.pages).0 & 7;
                }
            }
            (_, 1) => {
                let (page, is_over) = next(self.page, self.pages);
                self.page = page & 7;
                if is_over {
                    self.column = next(self.column & 127, self.columns).0 & 127;
                }
            }
            _ => self.column = (self.column + 1) & 127,
        }
    }

    fn hear(&mut self, now: f64, byte: u8) {
        self.heard.push(byte);
        if self.heard.len() <= more(self.kind, self.heard[0]) {
            return;
        }
        let all = std::mem::take(&mut self.heard);
        let told = |k: usize| all.get(k).copied().unwrap_or(0);
        let (command, is_wide) = (all[0], self.kind == Kind::Wide);
        match command {
            0x00..=0x0F => self.column = self.column & 0xF0 | command,
            0x10..=0x1F => self.column = self.column & 0x0F | (command & 15) << 4,
            0x40..=0x7F => self.start = command & 63,
            0x81 => self.contrast = told(1),
            0xA0 | 0xA1 => self.mirrors = command & 1 != 0,
            0xA4 | 0xA5 => self.is_full = command & 1 != 0,
            0xA6 | 0xA7 => self.is_inverse = command & 1 != 0,
            0xA8 => self.most = (told(1) & 63).max(15),
            0xAD if is_wide => self.has_pump = told(1) & 1 != 0,
            0xAE | 0xAF => self.is_on = command & 1 != 0,
            0xB0..=0xB7 => self.page = command & 7,
            0xC0..=0xCF => self.turns = command & 8 != 0,
            0xD3 => self.shift = told(1) & 63,
            0xDA => self.wiring = told(1),
            _ if is_wide => {}
            0x20 => self.way = told(1) & 3,
            0x21 => {
                self.columns = (told(1) & 127, told(2) & 127);
                self.column = self.columns.0;
            }
            0x22 => {
                self.pages = (told(1) & 7, told(2) & 7);
                self.page = self.pages.0;
            }
            0x8D => self.has_pump = told(1) & 4 != 0,
            0x26 | 0x27 | 0x29 | 0x2A => {
                // Pictures between two steps, at about 105 pictures a second.
                let count = [5, 64, 128, 256, 3, 4, 25, 2][usize::from(told(3) & 7)];
                self.told = Some(Roll {
                    since: now,
                    every: f64::from(count) * f64::from(self.most + 1) / 6700.0,
                    is_left: matches!(command, 0x27 | 0x2A),
                    pages: (told(2) & 7, told(4) & 7),
                    rises: if command >= 0x29 { told(5) & 63 } else { 0 },
                });
            }
            0x2E => {
                // The cells keep what has moved.
                self.cells = Arc::new(self.moved(now).0);
                self.roll = None;
            }
            0x2F => self.roll = self.told.map(|r| Roll { since: now, ..r }),
            _ => {}
        }
    }

    /// The cells with what a roll has done to them by now, and by how many rows it rose.
    fn moved(&self, now: f64) -> ([[u8; 132]; 8], usize) {
        let mut cells = *self.cells;
        let Some(roll) = self.roll else { return (cells, 0) };
        let steps = ((now - roll.since) / roll.every).max(0.0) as usize;
        let by = steps % 128;
        for page in cells.iter_mut().take(usize::from(roll.pages.1) + 1).skip(roll.pages.0.into()) {
            match roll.is_left {
                true => page[..128].rotate_left(by),
                false => page[..128].rotate_right(by),
            }
        }
        (cells, steps * usize::from(roll.rises) % 64)
    }

    /// The row of a picture that a line of the panel shows, by the order of its lines.
    fn row(&self, line: usize) -> Option<usize> {
        // The tall panels are wired with even lines on one side and odd ones on the other.
        let is_tall = self.height > 32;
        let pin = if is_tall { line / 2 + 32 * (line & 1) } else { line };
        let pin = if self.wiring & 0x20 != 0 { pin ^ 32 } else { pin };
        let row = if self.wiring & 0x10 != 0 { pin % 32 * 2 + pin / 32 } else { pin };
        let most = usize::from(self.most);
        (row <= most).then(|| if self.turns { most - row } else { row })
    }

    fn amps(&self) -> f64 {
        if !self.works() {
            return 0.0;
        }
        if !self.is_on || !self.has_pump {
            return ASLEEP;
        }
        let part = f64::from(self.set) / (132.0 * 64.0);
        let part = match (self.is_full, self.is_inverse) {
            (true, _) => 1.0,
            (_, true) => 1.0 - part,
            _ => part,
        };
        let size = self.height as f64 / 64.0;
        AWAKE + ALL * size * part * (f64::from(self.contrast) + 1.0) / 256.0
    }

    fn screen(&self, now: f64) -> Screen {
        let (width, height) = (128, self.height);
        let mut dots = vec![[0; 3]; width * height];
        if self.works() && self.is_on && self.has_pump {
            let (cells, rises) = self.moved(now);
            // The current follows the contrast, and the eye sees less of the difference.
            let light = (f64::from(self.contrast) + 1.0) / 256.0;
            let light = 0.35 + 0.65 * light.sqrt();
            let lit = [205.0, 235.0, 255.0].map(|c| (c * light) as u8);
            let first = if self.kind == Kind::Wide { 2 } else { 0 };
            for y in 0..height {
                let Some(row) = self.row(height - 1 - y) else { continue };
                let row = (row + usize::from(self.start) + usize::from(self.shift) + rises) % 64;
                for x in 0..width {
                    let column = if self.mirrors { x } else { width - 1 - x } + first;
                    let bit = cells[row / 8][column] >> (row % 8) & 1 != 0;
                    if self.is_full || bit != self.is_inverse {
                        dots[y * width + x] = lit;
                    }
                }
            }
        }
        let top = if !self.mirrors && !self.turns { Edge::Bottom } else { Edge::Top };
        Screen { width, height, top, dots }
    }
}

impl Talks for Glow {
    fn answers(&self, _now: f64, address: u8) -> bool {
        self.works() && address == 0x3C | u8::from(self.choice)
    }

    fn begins(&mut self, _now: f64, _address: u8, _reads: bool) {
        self.control = None;
    }

    fn takes(&mut self, now: f64, byte: u8) -> bool {
        match self.control {
            None => self.control = Some((byte & 0x40 != 0, byte & 0x80 == 0)),
            Some((is_data, lasts)) => {
                if is_data { self.draw(byte) } else { self.hear(now, byte) }
                if !lasts {
                    self.control = None;
                }
            }
        }
        true
    }

    fn gives(&mut self, _now: f64) -> u8 {
        u8::from(!self.is_on) << 6
    }
}

impl Swaps for Glow {
    fn swaps(&mut self, now: f64, byte: u8) -> Option<u8> {
        if self.works() {
            if self.choice { self.draw(byte) } else { self.hear(now, byte) }
        }
        None
    }
}

impl Panel {
    fn new(kind: Kind, name: &str) -> Panel {
        let name = name.to_uppercase();
        let is_low = ["128X32", "12832", "2832", "0.91", "091"].iter().any(|n| name.contains(n));
        Panel {
            own: Glow::new(kind, if is_low { 32 } else { 64 }),
            wire: Wire::default(),
            bus: Bus::default(),
            is_bus: name.contains("SPI"),
            straps: [None; 3],
        }
    }
}

impl Act for Panel {
    fn copy(&self) -> Box<dyn Act> {
        Box::new(self.clone())
    }

    fn wires(&mut self, used: &[bool]) {
        // Small boards for I²C have neither of these two.
        self.is_bus |= used[CHOICE] && used[SELECT];
    }

    fn power(&mut self, _now: f64, is_on: bool, out: &mut Vec<Change>) {
        out.push(Change { pin: DATA, to: Drive::Off, after: 0.0 });
        let old = &self.own;
        let (choice, is_reset) = (old.choice, old.is_reset);
        let fresh = Glow::new(old.kind, old.height);
        self.own = Glow { has_power: is_on, choice, is_reset, ..fresh };
        self.wire.reset();
    }

    fn edge(&mut self, now: f64, pin: usize, is_high: bool, out: &mut Vec<Change>) {
        match pin {
            DATA if self.is_bus => self.bus.data(is_high),
            CLOCK if self.is_bus => self.bus.clock(now, is_high, None, &mut self.own, out),
            DATA => self.wire.data(now, is_high, DATA, &mut self.own, out),
            CLOCK => self.wire.clock(now, is_high, DATA, &mut self.own, out),
            CHOICE => self.own.choice = is_high,
            SELECT => self.bus.select(now, !is_high, None, &mut self.own, out),
            RESET => {
                self.own.is_reset = !is_high;
                self.own.reset();
            }
            _ => {
                // The bare chip is told by straps: 0 1 0 is I²C, 0 0 0 is SPI.
                self.straps[pin - 5] = Some(is_high);
                if let [_, Some(one), _] = self.straps {
                    self.is_bus = !one;
                }
            }
        }
    }

    fn addresses(&self) -> Vec<u8> {
        if self.is_bus { Vec::new() } else { all_addresses(&self.own) }
    }

    fn amps(&self, _now: f64) -> f64 {
        self.own.amps()
    }

    fn screen(&self, now: f64) -> Option<Screen> {
        Some(self.own.screen(now))
    }
}

#[cfg(test)]
mod tests {
    use crate::slave::tests::Line;

    /// What every program sends to such a display at first.
    const START: &[u8] = &[
        0, 0xAE, 0xD5, 0x80, 0xA8, 63, 0xD3, 0, 0x40, 0x8D, 0x14, 0x20, 0, 0xA1, 0xC8, 0xDA, 0x12, 0x81, 0xCF,
        0xD9, 0xF1, 0xDB, 0x40, 0xA4, 0xA6, 0x2E, 0xAF,
    ];

    fn lit(line: &Line) -> Vec<(usize, usize)> {
        let screen = line.chip.screen(line.now).unwrap();
        let all = screen.dots.iter().enumerate().filter(|(_, d)| d[2] > 0);
        all.map(|(k, _)| (k % screen.width, k / screen.width)).collect()
    }

    #[test]
    fn shows_what_was_drawn() {
        let mut line = Line::new("SSD1306");
        assert!(lit(&line).is_empty(), "dark until it is told to glow");
        assert_eq!(line.write(0x3C, START), START.len() + 1);
        assert!(lit(&line).len() > 500, "chance at first");
        line.write(0x3C, &[0, 0x21, 0, 127, 0x22, 0, 7]);
        line.write(0x3C, &[&[0x40][..], &[0; 1024]].concat());
        assert!(lit(&line).is_empty());
        // The top left dot, and one in the second page.
        line.write(0x3C, &[0x40, 0x01]);
        line.write(0x3C, &[0, 0x21, 5, 127, 0x22, 1, 7]);
        line.write(0x3C, &[0x40, 0x10]);
        assert_eq!(lit(&line), [(0, 0), (5, 12)]);
        // Turned by half.
        line.write(0x3C, &[0, 0xA0, 0xC0]);
        assert_eq!(lit(&line), [(122, 51), (127, 63)]);
        line.write(0x3C, &[0, 0xA1, 0xC8, 0x8D, 0x10]);
        assert!(lit(&line).is_empty(), "no light without its pump");
    }

    #[test]
    fn wrong_wiring_mixes_the_rows_as_on_a_real_one() {
        let mut line = Line::new("OLED 128x32 SSD1306");
        line.write(0x3C, START);
        line.write(0x3C, &[&[0x40][..], &[0; 1024]].concat());
        line.write(0x3C, &[0, 0xA8, 31, 0xDA, 0x02]);
        line.write(0x3C, &[0x40, 0x03]);
        assert_eq!(lit(&line), [(0, 0), (0, 1)]);
        // The setting of the tall ones on a low one.
        line.write(0x3C, &[0, 0xA8, 63, 0xDA, 0x12]);
        assert_ne!(lit(&line), [(0, 0), (0, 1)]);
    }

    #[test]
    fn the_wide_one_goes_by_pages() {
        let mut line = Line::new("SH1106");
        line.write(0x3C, &[0, 0xA1, 0xC8, 0xAF]);
        for page in 0..8 {
            line.write(0x3C, &[0, 0xB0 | page, 0x02, 0x10]);
            line.write(0x3C, &[&[0x40][..], &[if page == 3 { 1 } else { 0 }; 128]].concat());
        }
        let lit = lit(&line);
        assert_eq!((lit.len(), lit[0], lit[127]), (128, (0, 24), (127, 24)));
    }

    #[test]
    fn rolls_by_itself() {
        let mut line = Line::new("SSD1306");
        line.write(0x3C, START);
        line.write(0x3C, &[&[0x40][..], &[0; 1024]].concat());
        line.write(0x3C, &[0x40, 0x01]);
        line.write(0x3C, &[0, 0x26, 0, 0, 7, 0, 0, 0xFF, 0x2F]);
        line.rests(0.2);
        let x = lit(&line)[0].0;
        assert!((9..=11).contains(&x), "{x}");
        line.write(0x3C, &[0, 0x2E]);
        line.rests(1.0);
        assert!(lit(&line)[0].0.abs_diff(x) <= 1);
    }
}
