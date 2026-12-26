//! A program on an STM32F103 without a board. `stm32.hex` turns on the quartz and the PLL (72 MHz),
//! makes a wave of 1 kHz, a quarter of it high, at PA0, and changes PC13 each millisecond. PB0 is high
//! while PB5 is low, and PB1 changes when PB5 falls. To bytes at its serial port it answers: `?` the
//! voltage at PA4, `i` what register 0x0F of a chip with the address 0x5C says, `s` what comes back
//! over SPI for 0xA5, `d` a text that is sent without the processor, `c` why it began. With `w` the
//! watchdog runs and is never fed, and `x` writes to where nothing is. To others it says one more.

use ecad_mcu::{Arm, Fault, Pin, Reference, Source, Stm32, Stop, read};

const PROGRAM: &str = include_str!("stm32.hex");
const PC13: usize = 45;
const SCL: usize = 22;
const SDA: usize = 23;

/// A chip at two lines that everybody only pulls low. It has 256 registers, each with twice its number.
#[derive(Default)]
struct Sensor {
    lines: [bool; 2],
    bits: u32,
    count: u8,
    register: Option<u8>,
    is_asked: bool,
    talks: bool,
    pulls: bool,
}

impl Sensor {
    /// The levels change. Gives whether it pulls the data line low.
    fn see(&mut self, clock: bool, line: bool) -> bool {
        let [was_clock, was_line] = std::mem::replace(&mut self.lines, [clock, line]);
        if was_clock && clock && was_line != line {
            // The line falls at a start, and rises at the end.
            (self.count, self.bits, self.pulls, self.talks) = (0, 0, false, false);
            self.is_asked = !line;
        } else if !was_clock && clock && self.is_asked {
            self.bits = self.bits << 1 | u32::from(line);
            self.count += 1;
        } else if was_clock && !clock && self.is_asked {
            let value = self.register.unwrap_or(0).wrapping_mul(2);
            match self.count {
                8 if !self.talks => {
                    let byte = self.bits as u8;
                    self.pulls = true;
                    if self.register.is_none() || byte >> 1 == 0x5C {
                        self.is_asked = byte >> 1 == 0x5C || byte == 0x0F;
                        self.pulls = self.is_asked;
                    }
                    if byte == 0x0F {
                        self.register = Some(byte);
                    }
                    if byte == 0x5C << 1 | 1 {
                        self.talks = true;
                    }
                }
                8 => self.pulls = false,
                9.. => {
                    let refused = self.bits & 1 != 0;
                    (self.count, self.bits) = (0, 0);
                    self.pulls = self.talks && !refused && value >> 7 == 0;
                    self.is_asked &= !refused;
                }
                k if self.talks => self.pulls = value >> (7 - k) & 1 == 0,
                _ => {}
            }
        }
        self.pulls
    }
}

struct Table {
    arm: Arm,
    sensor: Option<Sensor>,
    /// Each change of a pin that is looked at.
    seen: Vec<(f64, usize, Pin)>,
    volts: f64,
}

impl Table {
    fn new(quartz: Option<f64>) -> Table {
        let chip = Stm32::of("STM32F103C8T6").unwrap();
        let flash = read(PROGRAM.as_bytes()).unwrap().image(0x0800_0000, chip.flash);
        let mut arm = Arm::new(&flash, chip, quartz);
        for pin in [SCL, SDA, 21] {
            arm.set_level(pin, true);
        }
        arm.watch(1 | 1 << 5 | 1 << 7 | 0b11_1111 << 16 | 1 << SCL | 1 << SDA | 1 << PC13);
        Table { arm, sensor: None, seen: Vec::new(), volts: 0.0 }
    }

    /// Runs for so many seconds, and does what the world around it does.
    fn run(&mut self, seconds: f64) {
        let end = self.arm.now() + seconds;
        let mut pins: Vec<Pin> = (0..80).map(|k| self.arm.pin(k)).collect();
        loop {
            match self.arm.run(end) {
                Stop::Time => return,
                Stop::Sample(source, reference) => {
                    assert_eq!((source, reference), (Source::Pin(4), Reference::Supply));
                    self.arm.give(self.volts / 3.3);
                }
                Stop::Pins => {
                    for (k, old) in pins.iter_mut().enumerate() {
                        let new = self.arm.pin(k);
                        if new != std::mem::replace(old, new) {
                            self.seen.push((self.arm.changed(), k, new));
                        }
                    }
                    self.see_wire();
                }
            }
        }
    }

    fn see_wire(&mut self) {
        let mut pulls = self.sensor.as_ref().is_some_and(|s| s.pulls);
        for _ in 0..2 {
            let [clock, line] = [SCL, SDA].map(|p| self.arm.pin(p) != Pin::Low);
            let line = line && !pulls;
            if let Some(sensor) = &mut self.sensor {
                pulls = sensor.see(clock, line);
            }
            self.arm.set_level(SCL, clock);
            self.arm.set_level(SDA, line && !pulls);
        }
    }

    fn times(&self, pin: usize, does: Pin) -> Vec<f64> {
        self.seen.iter().filter(|s| (s.1, s.2) == (pin, does)).map(|s| s.0).collect()
    }

    fn ask(&mut self, bytes: &[u8]) -> Vec<u8> {
        self.arm.hear(bytes);
        self.run(0.003);
        self.arm.said()
    }
}

fn close(a: f64, b: f64, by: f64) {
    assert!((a / b - 1.0).abs() < by, "{a} is not {b}");
}

/// The mean time from one to the next.
fn period(times: &[f64]) -> f64 {
    (times[times.len() - 1] - times[1]) / (times.len() - 2) as f64
}

#[test]
fn waves_are_exact() {
    // Without a quartz it stays at its own 8 MHz, and the program does it all with other dividers.
    for (quartz, hz) in [(Some(8e6), 72e6), (None, 8e6)] {
        let mut t = Table::new(quartz);
        t.run(0.05);
        assert_eq!(t.arm.hz(), hz);
        let (up, down) = (t.times(0, Pin::High), t.times(0, Pin::Low));
        close(period(&up), 1e-3, 1e-9);
        let first = down.iter().find(|d| **d > up[2]).unwrap();
        close(first - up[2], 250e-6, 1e-9);
        close(period(&t.times(PC13, Pin::High)), 2e-3, 1e-6);
        assert!(t.arm.trouble.is_none());
    }
}

/// A loop of `subs` and `bhi` takes 3 cycles, and 6 at 72 MHz, where the flash has two wait states.
/// libmaple counts on that in its `delay_us`.
#[test]
fn the_flash_slows_jumps_down() {
    let half: Vec<u16> = vec![
        0x4803, // ldr r0, [pc, #12]: the register for the wait states
        0x2102, // movs r1, #2
        0x6001, // str r1, [r0]
        0x2064, // movs r0, #100
        0x3801, // subs r0, #1
        0xD8FD, // bhi
        0xE7FE, // b, for ever
        0xBF00,
        0x2000,
        0x4002,
    ];
    let time = |waits: u16| {
        let mut half = half.clone();
        half[1] = 0x2100 | waits;
        let mut flash = [0x2000_5000u32.to_le_bytes(), 0x0800_0009u32.to_le_bytes()].concat();
        flash.extend(half.iter().flat_map(|h| h.to_le_bytes()));
        let mut arm = Arm::new(&flash, Stm32::of("STM32F103C8").unwrap(), None);
        let mut reach = |place: u32| {
            while arm.place() < place {
                arm.run(arm.now() + 1.1 / 8e6);
            }
            arm.now() * 8e6
        };
        let begun = reach(0x0800_0010);
        ((reach(0x0800_0014) - begun) / 100.0).round()
    };
    assert_eq!([time(0), time(2)], [3.0, 6.0]);
}

/// A quartz of another frequency than the program was made for makes all of it too fast.
#[test]
fn a_wrong_quartz_shows() {
    let mut t = Table::new(Some(12e6));
    t.run(0.05);
    close(period(&t.times(0, Pin::High)), 1e-3 * 8.0 / 12.0, 1e-9);
}

#[test]
fn pins_are_read_and_interrupt() {
    let mut t = Table::new(Some(8e6));
    t.run(0.01);
    assert_eq!((t.arm.pin(16), t.arm.pin(21)), (Pin::Low, Pin::Up));
    let was = t.arm.pin(17);
    t.arm.set_level(21, false);
    let at = t.arm.now();
    t.run(0.002);
    assert_eq!(t.arm.pin(16), Pin::High);
    assert_ne!(t.arm.pin(17), was);
    // An interrupt takes 12 cycles, and its first few instructions some more.
    let answered = t.seen.iter().rev().find(|s| s.1 == 17).unwrap().0 - at;
    assert!((0.16e-6..0.6e-6).contains(&answered), "{answered}");
    t.arm.set_level(21, true);
    t.run(0.002);
    assert_eq!(t.arm.pin(16), Pin::Low);
    assert_ne!(t.arm.pin(17), was, "only when it falls");
}

#[test]
fn it_talks_and_measures() {
    let mut t = Table::new(Some(8e6));
    t.run(0.01);
    assert_eq!(t.ask(b"AB"), b"BC");
    for volts in [0.0, 0.7, 1.65, 3.29] {
        t.volts = volts;
        assert_eq!(t.ask(b"?"), [(volts / 3.3 * 256.0) as u8]);
    }
    assert_eq!(t.ask(b"d"), b"moved by DMA\n");
}

#[test]
fn it_reads_a_sensor() {
    let mut t = Table::new(Some(8e6));
    t.run(0.01);
    // Nobody is there.
    assert_eq!(t.ask(b"i"), [0xEE]);
    t.sensor = Some(Sensor { lines: [true; 2], ..Sensor::default() });
    t.seen.clear();
    assert_eq!(t.ask(b"i"), [0x1E]);
    // The clock has 100 kHz. The shortest time between two of its edges is half of that.
    let ups = t.times(SCL, Pin::Free);
    let shortest = ups.windows(2).map(|w| w[1] - w[0]).fold(1.0, f64::min);
    close(shortest, 10e-6, 1e-3);
    assert_eq!(t.ask(b"i"), [0x1E]);
}

#[test]
fn a_byte_goes_round() {
    let mut t = Table::new(Some(8e6));
    t.run(0.01);
    t.seen.clear();
    // The line that comes in is always low here.
    assert_eq!(t.ask(b"s"), [0]);
    let ups = t.times(5, Pin::High);
    assert_eq!(ups.len(), 8);
    // 72 MHz through 16.
    close(period(&ups), 16.0 / 72e6, 1e-6);
    let line = |at: f64| {
        let last = t.seen.iter().rev().find(|s| s.1 == 7 && s.0 <= at);
        u8::from(last.is_some_and(|s| s.2 == Pin::High))
    };
    assert_eq!(ups.iter().fold(0, |all, at| all << 1 | line(*at)), 0xA5);
}

#[test]
fn the_watchdog_bites() {
    let mut t = Table::new(Some(8e6));
    t.run(0.01);
    assert_eq!(t.ask(b"c"), [0x0C], "it had no power before");
    assert_eq!(t.ask(b"c"), [0]);
    t.ask(b"w");
    // 100 times 4 cycles of a clock with 40 kHz are 10 ms.
    t.run(0.004);
    assert_eq!(t.ask(b"A"), b"B");
    t.run(0.01);
    assert_eq!(t.ask(b"c"), [0x20]);
}

#[test]
fn a_mistake_is_told() {
    let mut t = Table::new(Some(8e6));
    t.run(0.01);
    t.ask(b"x");
    assert_eq!(t.arm.trouble.map(|t| t.1), Some(Fault::Address(0x6000_0000)));
    assert_eq!(t.ask(b"A"), b"", "it never comes back from there");
}
