//! Displays in colour on SPI: ILI9341, ST7789, ST7735, GC9A01 and larger ones of their kind.

use crate::{Act, Bus, Change, Drive, Edge, Model, PLAIN, Screen, Swaps};
use crate::glow::Glow;
use std::sync::Arc;

const PINS: &[&str] = &[
    "MOSI|SDI|SDA|DIN|SDI/MOSI|SDI(MOSI)|SI|DI",
    "SCK|SCL|CLK|SCLK|DCLK",
    "DC|D/C|D/C#|D/CX|DCX|A0|RS|WRX|D/CX_SCL|TFT_DC|RS/DC|DC/RS",
    "CS|CSX|CS#|~{CS}|~{CSX}|TFT_CS|TCS|LCD_CS",
    "RES|RST|RESET|RESX|~{RES}|~{RST}|~{RESET}|~{RESX}",
    "MISO|SDO|SDO/MISO|SDO(MISO)|SO|DO",
    "BL|BLK|LED|LITE|BKL|LEDA|LED+|LED-A|BACKLIGHT",
    "LEDK|LED-|LED-K",
];

const fn plain(names: &'static [&'static str], make: fn(&str) -> Box<dyn Act>) -> Model {
    Model { names, pins: PINS, listens: &[0, 1, 2, 3, 4, 6, 7], least: 2.4, ohms: 50.0, needs: 3, make, ..PLAIN }
}

pub const MODELS: &[Model] = &[
    plain(&["ILI9341", "CR2013-MI2120", "MSP2402", "MSP2807", "TFT-2.8", "ILI9340"], |_| {
        Panel::boxed(Kind { name: 0x93_41, ..TALL })
    }),
    plain(&["ST7789", "ST7789V", "ST7789VW"], |name| Panel::boxed(small(name))),
    plain(&["ST7735", "ST7735S", "ST7735R", "TFT-1.8"], |name| Panel::boxed(tiny(name))),
    plain(&["GC9A01", "GC9A01A"], |_| {
        Panel::boxed(Kind {
            ram: (240, 240),
            seen: (240, 240),
            wants_inverse: true,
            is_round: true,
            name: 0x9A_01,
            ..TALL
        })
    }),
    plain(&["ST7796", "ST7796S"], |_| {
        Panel::boxed(Kind { ram: (320, 480), seen: (320, 480), name: 0x77_96, ..TALL })
    }),
    plain(&["ILI9488"], |_| {
        Panel::boxed(Kind { ram: (320, 480), seen: (320, 480), name: 0x94_88, is_deep: true, ..TALL })
    }),
];

const DATA: usize = 0;
const CLOCK: usize = 1;
const CHOICE: usize = 2;
const SELECT: usize = 3;
const RESET: usize = 4;
const GIVES: usize = 5;
const LAMP: usize = 6;
const LAMP_LOW: usize = 7;

/// How a glass is joined to its chip.
#[derive(Clone, Copy, Debug)]
struct Kind {
    /// Columns and rows of the memory.
    ram: (usize, usize),
    /// Those of the glass, and where in the memory it begins.
    seen: (usize, usize),
    from: (usize, usize),
    /// The last row of the memory is at the top.
    is_turned: bool,
    /// The glass has blue where the chip thinks of red.
    is_blue_first: bool,
    /// Colours are right only once the program has asked for the opposite ones.
    wants_inverse: bool,
    is_round: bool,
    /// It takes no colours of two bytes over SPI.
    is_deep: bool,
    /// What it says that it is.
    name: u16,
}

const TALL: Kind = Kind {
    ram: (240, 320),
    seen: (240, 320),
    from: (0, 0),
    is_turned: false,
    is_blue_first: true,
    wants_inverse: false,
    is_round: false,
    is_deep: false,
    name: 0,
};

/// Whether one of these sizes is in a name, either way round.
fn has_size(name: &str, a: usize, b: usize) -> bool {
    let name = name.to_uppercase();
    let forms = [format!("{a}X{b}"), format!("{b}X{a}"), format!("{a}*{b}"), format!("{b}*{a}")];
    forms.iter().any(|f| name.contains(f.as_str()))
}

/// The glass of an ST7789, by the size in its name. Those of 240 by 240 are the most common.
fn small(name: &str) -> Kind {
    let has_inches = |inches: &str| name.contains(inches);
    let (seen, from) = if has_size(name, 135, 240) || has_inches("1.14") {
        ((135, 240), (52, 40))
    } else if has_size(name, 170, 320) || has_inches("1.9") {
        ((170, 320), (35, 0))
    } else if has_size(name, 172, 320) || has_inches("1.47") {
        ((172, 320), (34, 0))
    } else if has_size(name, 240, 280) || has_inches("1.69") {
        ((240, 280), (0, 20))
    } else if has_size(name, 240, 320) || ["2.0", "2.4", "2.8"].iter().any(|i| has_inches(i)) {
        ((240, 320), (0, 0))
    } else {
        ((240, 240), (0, 0))
    };
    Kind { seen, from, is_turned: true, is_blue_first: false, wants_inverse: true, name: 0x85_52, ..TALL }
}

/// The glass of an ST7735. They come in several kinds, known by the colour of a tab on their foil.
fn tiny(name: &str) -> Kind {
    let upper = name.to_uppercase();
    let is_green = upper.contains("GREEN");
    let own = Kind { is_turned: true, is_blue_first: is_green || upper.contains("RED"), name: 0x7C_89, ..TALL };
    if has_size(name, 80, 160) || name.contains("0.96") {
        if upper.contains("IPS") {
            let from = (26, 1);
            return Kind { ram: (132, 162), seen: (80, 160), from, is_blue_first: true, wants_inverse: true, ..own };
        }
        return Kind { ram: (128, 160), seen: (80, 160), from: (24, 0), ..own };
    }
    if has_size(name, 128, 128) || name.contains("1.44") {
        return Kind { ram: (132, 132), seen: (128, 128), from: (2, 1), is_blue_first: true, ..own };
    }
    if is_green {
        return Kind { ram: (132, 162), seen: (128, 160), from: (2, 1), ..own };
    }
    Kind { ram: (128, 160), seen: (128, 160), ..own }
}

#[derive(Clone, Debug)]
struct Panel {
    own: Glass,
    bus: Bus,
}

#[derive(Clone, Debug)]
struct Glass {
    kind: Kind,
    has_power: bool,
    is_reset: bool,
    /// The level at D/C.
    is_data: bool,
    /// The backlight. None if its pin leads nowhere, as it is lit then on most boards.
    lamp: Option<Glow>,
    dots: Arc<Vec<[u8; 3]>>,
    command: u8,
    /// What came after the command.
    heard: Vec<u8>,
    /// What it still has to say.
    says: std::vec::IntoIter<u8>,
    is_awake: bool,
    is_on: bool,
    is_inverse: bool,
    way: u8,
    form: u8,
    columns: (u16, u16),
    rows: (u16, u16),
    at: (u16, u16),
    /// The rows above those that move, how many move, and which one comes first.
    moves: (usize, usize, usize),
    /// Which byte of an answer an ILI9341 is asked for.
    index: Option<u8>,
}

impl Glass {
    fn new(kind: Kind) -> Glass {
        let (width, height) = kind.ram;
        Glass {
            kind,
            has_power: false,
            is_reset: false,
            is_data: false,
            lamp: None,
            dots: Arc::new(chance(width * height)),
            command: 0,
            heard: Vec::new(),
            says: Vec::new().into_iter(),
            is_awake: false,
            is_on: false,
            is_inverse: false,
            way: 0,
            form: 0x66,
            columns: (0, width as u16 - 1),
            rows: (0, height as u16 - 1),
            at: (0, 0),
            moves: (0, height, 0),
            index: None,
        }
    }

    /// All but what its memory holds.
    fn reset(&mut self) {
        let old = self.clone();
        *self = Glass {
            has_power: old.has_power,
            is_reset: old.is_reset,
            is_data: old.is_data,
            lamp: old.lamp,
            dots: old.dots,
            ..Glass::new(old.kind)
        };
    }

    fn works(&self) -> bool {
        self.has_power && !self.is_reset
    }

    fn hears_command(&mut self, command: u8) {
        self.command = command;
        self.heard.clear();
        self.says = Vec::new().into_iter();
        match command {
            0x01 => self.reset(),
            0x10 | 0x11 => self.is_awake = command & 1 != 0,
            0x20 | 0x21 => self.is_inverse = command & 1 != 0,
            0x28 | 0x29 => self.is_on = command & 1 != 0,
            0x13 => self.moves = (0, self.kind.ram.1, 0),
            0x2C | 0x2E => self.at = (self.columns.0, self.rows.0),
            _ => {}
        }
        self.says = self.answer(command).into_iter();
    }

    /// What it says after a command, with the byte that it needs to think first where it does.
    fn answer(&mut self, command: u8) -> Vec<u8> {
        let [high, low] = self.kind.name.to_be_bytes();
        let form = if self.kind.is_deep { 0x66 } else { self.form };
        let whole = match command {
            0x04 if low == 0x41 => vec![0, 0, 0, 0],
            0x04 => vec![0, 0x85, high, low],
            0x0A => vec![8 | u8::from(self.is_awake) << 4 | u8::from(self.is_on) << 2 | u8::from(self.is_awake) << 7],
            0x0B => vec![self.way],
            0x0C => vec![form],
            0x0D => vec![u8::from(self.is_inverse) << 5],
            0x0E => vec![0],
            0x0F => vec![u8::from(self.is_awake) << 7 | u8::from(self.is_awake) << 6],
            0xD3 if low == 0x41 || low == 0x88 || low == 0x96 => vec![0, 0, high, low],
            0xDA => vec![0x85],
            0xDB => vec![high],
            0xDC => vec![low],
            _ => return Vec::new(),
        };
        // Reading only one of several bytes is a way of the ILI9341 that isn't in its data sheet.
        match self.index.take() {
            Some(k) if whole.len() > 1 => vec![whole.get(usize::from(k)).copied().unwrap_or(0)],
            _ => whole,
        }
    }

    fn hears_data(&mut self, byte: u8) {
        if matches!(self.command, 0x2C | 0x3C) {
            return self.hears_colour(byte);
        }
        self.heard.push(byte);
        let word = |k: usize| u16::from_be_bytes([self.heard[k], self.heard[k + 1]]);
        match (self.command, self.heard.len()) {
            (0x2A, 4) => self.columns = (word(0), word(2)),
            (0x2B, 4) => self.rows = (word(0), word(2)),
            (0x33, 6) => self.moves = (word(0).into(), word(2).into(), self.moves.2),
            (0x37, 2) => self.moves.2 = word(0).into(),
            (0x36, 1) => self.way = byte,
            (0x3A, 1) => self.form = byte,
            (0xD9, 1) if self.kind.name == 0x93_41 => self.index = (byte & 0x10 != 0).then_some(byte & 15),
            _ => {}
        }
        // Long talks of an unknown kind needn't fill the memory.
        self.heard.truncate(16);
    }

    fn hears_colour(&mut self, byte: u8) {
        self.heard.push(byte);
        let six = |v: u8| v & 0xFC | v >> 6;
        let four = |v: u8| (v & 15) * 17;
        let form = if self.kind.is_deep { 6 } else { self.form & 7 };
        match (form, &self.heard[..]) {
            (5, [a, b]) => {
                let green = (a & 7) << 5 | (b & 0xE0) >> 3;
                let dot = [a & 0xF8 | a >> 5, green | green >> 6, b << 3 | (b >> 2 & 7)];
                self.put(dot);
            }
            (3, [a, b, c]) => {
                let two = [[four(a >> 4), four(*a), four(b >> 4)], [four(*b), four(c >> 4), four(*c)]];
                two.into_iter().for_each(|dot| self.put(dot));
            }
            (6 | 7, [a, b, c]) => self.put([six(*a), six(*b), six(*c)]),
            (3 | 5 | 6 | 7, _) => return,
            _ => {}
        }
        self.heard.clear();
    }

    fn put(&mut self, dot: [u8; 3]) {
        let (width, height) = self.kind.ram;
        let (x, y) = (usize::from(self.at.0), usize::from(self.at.1));
        let (x, y) = if self.way & 0x20 != 0 { (y, x) } else { (x, y) };
        if x < width && y < height {
            let x = if self.way & 0x40 != 0 { width - 1 - x } else { x };
            let y = if self.way & 0x80 != 0 { height - 1 - y } else { y };
            let is_swapped = (self.way & 8 != 0) != self.kind.is_blue_first;
            let dot = if is_swapped { [dot[2], dot[1], dot[0]] } else { dot };
            Arc::make_mut(&mut self.dots)[y * width + x] = dot;
        }
        if self.at.0 != self.columns.1 {
            self.at.0 = self.at.0.wrapping_add(1);
            return;
        }
        self.at.0 = self.columns.0;
        self.at.1 = if self.at.1 == self.rows.1 { self.rows.0 } else { self.at.1.wrapping_add(1) };
    }

    /// The edge from which the program counts its rows.
    fn top(&self) -> Edge {
        let is = |bit: u8| self.way & bit != 0;
        match (is(0x20), is(0x40), is(0x80) == self.kind.is_turned) {
            (false, _, true) => Edge::Top,
            (false, _, false) => Edge::Bottom,
            (true, false, _) => Edge::Right,
            (true, true, _) => Edge::Left,
        }
    }

    fn screen(&self, now: f64) -> Screen {
        let ((width, height), (left, first)) = (self.kind.seen, self.kind.from);
        let mut dots = vec![[0; 3]; width * height];
        let glow = self.lamp.map_or(1.0, |l| l.light(now));
        if !self.has_power || glow == 0.0 {
            return Screen { width, height, top: Edge::Top, dots };
        }
        // Behind glass that isn't driven the lamp shines through a bit, or much of it.
        let is_shown = self.works() && self.is_on && self.is_awake;
        let bare = if self.kind.wants_inverse { [10, 10, 14] } else { [205, 212, 220] };
        let (above, count, start) = self.moves;
        for y in 0..height {
            let row = first + if self.kind.is_turned { height - 1 - y } else { y };
            let row = if (above..above + count).contains(&row) {
                above + (row + start.max(above) - 2 * above) % count
            } else {
                row
            };
            for x in 0..width {
                let far = |at: usize, all: usize| (2 * at + 1) as f64 / all as f64 - 1.0;
                if self.kind.is_round && far(x, width).hypot(far(y, height)) > 1.0 {
                    continue;
                }
                let column = left + width - 1 - x;
                let own = self.dots.get(row * self.kind.ram.0 + column).copied().unwrap_or([0; 3]);
                let is_other = self.is_inverse != self.kind.wants_inverse;
                let dot = match is_shown {
                    true if is_other => own.map(|c| 255 - c),
                    true => own,
                    false => bare,
                };
                dots[y * width + x] = dot.map(|c| (f64::from(c) * glow).round() as u8);
            }
        }
        Screen { width, height, top: self.top(), dots }
    }
}

/// What a memory holds as power comes.
fn chance(count: usize) -> Vec<[u8; 3]> {
    let mut seed = 0x9E37_79B9_u32;
    let one = |_| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        let [a, b, c, _] = seed.to_be_bytes();
        [a & 0xF8, b & 0xFC, c & 0xF8]
    };
    (0..count).map(one).collect()
}

impl Swaps for Glass {
    fn swaps(&mut self, _now: f64, byte: u8) -> Option<u8> {
        if !self.works() {
            return None;
        }
        match self.is_data {
            true if self.says.len() == 0 => self.hears_data(byte),
            true => {}
            false => self.hears_command(byte),
        }
        self.says.next()
    }

    fn ends(&mut self, _now: f64, _bits: u8) {
        self.says = Vec::new().into_iter();
    }
}

impl Panel {
    fn boxed(kind: Kind) -> Box<dyn Act> {
        Box::new(Panel { own: Glass::new(kind), bus: Bus::default() })
    }
}

impl Act for Panel {
    fn copy(&self) -> Box<dyn Act> {
        Box::new(self.clone())
    }

    fn wires(&mut self, used: &[bool]) {
        // Small boards without this pin are always spoken to.
        if !used[SELECT] {
            self.bus.select(0.0, true, None, &mut self.own, &mut Vec::new());
        }
    }

    fn power(&mut self, _now: f64, is_on: bool, out: &mut Vec<Change>) {
        out.push(Change { pin: GIVES, to: Drive::Off, after: 0.0 });
        self.own.dots = Glass::new(self.own.kind).dots;
        self.own.has_power = is_on;
        self.own.reset();
        self.bus.restart();
    }

    fn edge(&mut self, now: f64, pin: usize, is_high: bool, out: &mut Vec<Change>) {
        match pin {
            DATA => self.bus.data(is_high),
            CLOCK => self.bus.clock(now, is_high, Some(GIVES), &mut self.own, out),
            CHOICE => self.own.is_data = is_high,
            SELECT => self.bus.select(now, !is_high, Some(GIVES), &mut self.own, out),
            RESET => {
                self.own.is_reset = !is_high;
                self.own.reset();
                self.bus.restart();
            }
            LAMP | LAMP_LOW => {
                self.own.lamp.get_or_insert_default().edge(now, pin - LAMP, is_high);
            }
            _ => {}
        }
    }

    fn screen(&self, now: f64) -> Option<Screen> {
        Some(self.own.screen(now))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::slave::tests::Line;

    fn byte(line: &mut Line, byte: u8) -> u8 {
        (0..8).rev().fold(0, |seen, k| {
            line.edge(DATA, byte >> k & 1 != 0);
            line.rests(2e-8);
            let seen = seen << 1 | u8::from(line.drive(GIVES) == Drive::High);
            line.edge(CLOCK, true);
            line.rests(2e-8);
            line.edge(CLOCK, false);
            seen
        })
    }

    fn say(line: &mut Line, command: u8, data: &[u8]) {
        line.edge(CHOICE, false);
        byte(line, command);
        line.edge(CHOICE, true);
        data.iter().for_each(|b| _ = byte(line, *b));
    }

    /// Wakes it and paints one dot red, with the way it is held.
    fn red(name: &str, way: u8, is_inverse: bool, at: (u8, u8)) -> (Line, Screen) {
        let mut line = Line::new(name);
        line.edge(CLOCK, false);
        line.edge(SELECT, true);
        line.edge(SELECT, false);
        for command in [0x01, 0x11, 0x20 + u8::from(is_inverse), 0x29] {
            say(&mut line, command, &[]);
        }
        say(&mut line, 0x3A, &[0x55]);
        say(&mut line, 0x36, &[way]);
        say(&mut line, 0x2A, &[0, at.0, 0, at.0]);
        say(&mut line, 0x2B, &[0, at.1, 0, at.1]);
        say(&mut line, 0x2C, &[0xF8, 0]);
        let screen = line.chip.screen(line.now).unwrap();
        (line, screen)
    }

    /// The ways and first dots are those of the libraries by Adafruit.
    #[test]
    fn a_dot_is_where_libraries_put_it() {
        let dot = |s: &Screen, x: usize, y: usize| s.dots[y * s.width + x];
        let red_dot = [255, 0, 0];
        // Upright, 3 to the right and 5 down.
        let (_, s) = red("ILI9341", 0x48, false, (3, 5));
        assert_eq!((s.width, s.height, dot(&s, 3, 5)), (240, 320, red_dot));
        assert_eq!(s.top, Edge::Top);
        // On its side: its left edge is at the top.
        let (_, s) = red("ILI9341", 0x28, false, (3, 5));
        assert_eq!((s.top, dot(&s, 239 - 5, 3)), (Edge::Right, red_dot));
        let upright = s.upright();
        assert_eq!((upright.width, upright.height, dot(&upright, 3, 5)), (320, 240, red_dot));
        let (_, s) = red("ILI9341", 0xE8, false, (3, 5));
        assert_eq!(dot(&s.upright(), 3, 5), red_dot);
        let (_, s) = red("ILI9341", 0x88, false, (3, 5));
        assert_eq!(dot(&s.upright(), 3, 5), red_dot);
        let (_, s) = red("ST7789 240x240", 0xC0, true, (3, 80 + 5));
        assert_eq!((s.width, s.height, dot(&s, 3, 5)), (240, 240, red_dot));
        let (_, s) = red("ST7789 135x240", 0xC0, true, (53 + 3, 40 + 5));
        assert_eq!((s.width, s.height, dot(&s, 3, 5)), (135, 240, red_dot));
        let (_, s) = red("ST7735", 0xC0, false, (3, 5));
        assert_eq!((s.width, s.height, dot(&s, 3, 5)), (128, 160, red_dot));
        let (_, s) = red("ST7735 GREENTAB", 0xC8, false, (3 + 2, 5 + 1));
        assert_eq!(dot(&s, 3, 5), red_dot);
        let (_, s) = red("GC9A01", 0x48, true, (100, 50));
        assert_eq!((dot(&s, 100, 50), dot(&s, 0, 0)), (red_dot, [0; 3]));
        // Without the command for it, colours are the opposite ones on such a glass.
        let (_, s) = red("GC9A01", 0x48, false, (100, 50));
        assert_eq!(dot(&s, 100, 50), [0, 255, 255]);
    }

    #[test]
    fn moves_its_rows_and_says_who_it_is() {
        let (mut line, _) = red("ILI9341", 0x48, false, (3, 5));
        say(&mut line, 0x37, &[0, 4]);
        let s = line.chip.screen(line.now).unwrap();
        assert_eq!(s.dots[240 + 3], [255, 0, 0]);
        say(&mut line, 0x0C, &[]);
        assert_eq!(byte(&mut line, 0), 0x55);
        say(&mut line, 0xD3, &[]);
        assert_eq!([0; 4].map(|b| byte(&mut line, b)), [0, 0, 0x93, 0x41]);
        // It hears again after that.
        say(&mut line, 0x28, &[]);
        assert_eq!(line.chip.screen(line.now).unwrap().dots[0], [205, 212, 220]);
        line.edge(LAMP, false);
        assert_eq!(line.chip.screen(line.now).unwrap().dots[0], [0; 3]);
    }
}
