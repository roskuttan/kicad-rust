//! Finds memory chips and modules by what their pins are called, and what each of their nets does.
//!
//! Makers call the pins of memories the same in all their data sheets, as a standard gives the names
//! (JEDEC JESD79 and JESD209). The names of nets say much less, and those of the controller's pins
//! often nothing at all, as in an FPGA. A memory's data lines may be swapped within a byte, so only
//! its own pins tell which of them belong together.

use ecad_board::NetId;
use std::fmt;

/// What a memory is, which says what its tracks have to be like.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum MemoryKind {
    /// A name says DDR, and nothing tells which.
    Unknown,
    /// One piece of data for each clock.
    Sdram,
    /// Eight data lines and nothing else: HyperRAM, octal flash and the like.
    Octal,
    Ddr1,
    Ddr2,
    Ddr3,
    Ddr4,
    Ddr5,
    Lpddr3,
    Lpddr4,
    Lpddr5,
}

impl MemoryKind {
    pub fn name(self) -> &'static str {
        match self {
            MemoryKind::Unknown => "DDR memory",
            MemoryKind::Sdram => "SDRAM",
            MemoryKind::Octal => "octal memory",
            MemoryKind::Ddr1 => "DDR",
            MemoryKind::Ddr2 => "DDR2",
            MemoryKind::Ddr3 => "DDR3",
            MemoryKind::Ddr4 => "DDR4",
            MemoryKind::Ddr5 => "DDR5",
            MemoryKind::Lpddr3 => "LPDDR3",
            MemoryKind::Lpddr4 => "LPDDR4",
            MemoryKind::Lpddr5 => "LPDDR5",
        }
    }

    /// From a name in capitals with `DDR4`, `LPDDR4X` or the like in it.
    pub(crate) fn in_name(name: &str) -> Option<MemoryKind> {
        let at = name.find("DDR").filter(|&at| !name[..at].ends_with('A'))?;
        let is_low_power = name[..at].ends_with("LP");
        Some(match (name[at + 3..].chars().next(), is_low_power) {
            (Some('2' | '3'), true) => MemoryKind::Lpddr3,
            (Some('4'), true) => MemoryKind::Lpddr4,
            (Some('5'), true) => MemoryKind::Lpddr5,
            (Some('2'), false) => MemoryKind::Ddr2,
            (Some('3'), false) => MemoryKind::Ddr3,
            (Some('4'), false) => MemoryKind::Ddr4,
            (Some('5'), false) => MemoryKind::Ddr5,
            _ => return None,
        })
    }
}

/// What a line does at a memory.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum Duty {
    /// Data, and what is sent along with it, such as masks.
    Data,
    /// Tells when to look at the data of its lane. LPDDR5 has two such pairs in each.
    Strobe,
    Clock,
    /// Addresses and commands, chip selects, and what else is read with the clock.
    Command,
    /// Resets, alarms and settings, where time does not count.
    Slow,
}

/// The data lines that are read with the same strobe: eight or four of them.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct Lane {
    /// Chips such as LPDDR4 are two memories in one case, A and B.
    pub channel: Option<char>,
    pub byte: u8,
    /// Of memories with a strobe for each four lines: whether it is the upper half of the byte.
    pub is_upper: Option<bool>,
}

impl fmt::Display for Lane {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "byte {}", self.byte)?;
        if let Some(is_upper) = self.is_upper {
            f.write_str(if is_upper { " upper half" } else { " lower half" })?;
        }
        self.channel.map_or(Ok(()), |c| write!(f, " of channel {c}"))
    }
}

/// A pin of a memory that has a signal.
#[derive(Clone, PartialEq, Debug)]
pub struct MemoryPin {
    pub net: NetId,
    /// Its place among the pads of the part.
    pub pad: u32,
    pub duty: Duty,
    pub channel: Option<char>,
    /// Of data and strobes.
    pub lane: Option<Lane>,
    /// Of strobes and clocks. [`None`] if there is only one line.
    pub is_positive: Option<bool>,
}

/// A memory chip, or the socket of a module.
#[derive(Clone, PartialEq, Debug)]
pub struct Memory {
    /// Its place among the parts of the board.
    pub part: u32,
    pub kind: MemoryKind,
    pub pins: Vec<MemoryPin>,
}

impl Memory {
    /// The lanes that have data lines, in order.
    pub fn lanes(&self) -> Vec<Lane> {
        let mut out: Vec<Lane> = self.pins.iter().filter_map(|p| p.lane).collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Memories in one case, each with commands of its own.
    pub fn channels(&self) -> Vec<Option<char>> {
        let commands = self.pins.iter().filter(|p| p.duty == Duty::Command);
        let mut out: Vec<Option<char>> = commands.map(|p| p.channel).collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    pub fn of_lane(&self, lane: Lane) -> impl Iterator<Item = &MemoryPin> {
        self.pins.iter().filter(move |p| p.lane == Some(lane))
    }

    /// The commands of a channel and the clock that they are read with.
    pub fn commands(&self, channel: Option<char>) -> impl Iterator<Item = &MemoryPin> {
        let is_one = |p: &MemoryPin| p.duty == Duty::Command || p.duty == Duty::Clock;
        self.pins.iter().filter(move |p| is_one(p) && (p.channel == channel || p.channel.is_none()))
    }

    /// The other pin of a strobe or a clock.
    pub(crate) fn partner(&self, pin: &MemoryPin) -> Option<&MemoryPin> {
        let positive = pin.is_positive?;
        let is_other = |p: &&MemoryPin| {
            p.is_positive == Some(!positive) && p.duty == pin.duty && p.lane == pin.lane && p.channel == pin.channel
        };
        let mut others = self.pins.iter().filter(is_other).filter(|p| p.net != pin.net);
        // Modules have two clocks, LPDDR5 has two strobes for each byte. They come in the same order.
        let before = |p: &&MemoryPin| {
            p.is_positive == pin.is_positive && p.duty == pin.duty && p.lane == pin.lane && p.channel == pin.channel
        };
        let place = self.pins.iter().filter(before).position(|p| p == pin)?;
        others.nth(place)
    }
}

/// What the name of a pin says.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Name {
    what: What,
    number: Option<u8>,
    channel: Option<char>,
    /// Without its partner in the name, as in `~{CK}` next to `CK`, only the inverted one says it.
    sign: Option<bool>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum What {
    Data,
    /// The lower or the upper byte of a chip that calls them so.
    DataOf(Half),
    /// Of a module: data to correct errors with.
    Check,
    Mask,
    MaskOf(Half),
    Strobe,
    StrobeOf(Half),
    WriteClock,
    Clock,
    /// A line of the addresses that the old chips have.
    Address,
    /// One of the few lines on which newer chips get all.
    CommandAddress,
    /// Only DDR4 has it.
    Activate,
    /// The row, column and write lines, and everything else that comes with the clock.
    Command,
    /// Whether the memory looks at its clock. DDR5 has none.
    Enable,
    Termination,
    Reset,
    Slow,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Half {
    Lower,
    Upper,
}

/// Of a pin such as `A12/~{BC}`, `NF/~{LDM/~LDBI}`, `DQS0_T_A` or `CK#`.
fn read(pin: &str) -> Option<Name> {
    let names = pin.split('/').filter_map(|n| read_one(n, pin.starts_with("~{")));
    // `TDQS_t/~{DM/DBI}`: what is quick matters more.
    names.min_by_key(|n| n.what == What::Slow)
}

fn read_one(name: &str, is_all_inverted: bool) -> Option<Name> {
    let is_inverted = is_all_inverted || name.contains('~') || name.ends_with(['#', '*']);
    let name: String = name.replace(['{', '}', '~', '#', '*'], "").to_uppercase();
    let mut sign = match name.chars().next_back()? {
        '+' => Some(true),
        '-' => Some(false),
        _ => None,
    };
    let mut words = name.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty());
    let head = words.next()?;
    let digits = |s: &str| s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    let letters = head.find(|c: char| c.is_ascii_digit()).unwrap_or(head.len());
    let (word, rest) = head.split_at(letters);
    let (number, tail) = rest.split_at(digits(rest));
    let mut number: Option<u8> = number.parse().ok();
    let (mut what, mut channel) = (what(word), None);
    // `CKP`, `DQSN`, `DQA3`: one more letter that says which.
    if what.is_none() && word.len() > 2 {
        let (short, last) = word.split_at(word.len() - 1);
        what = self::what(short);
        match last {
            "P" | "T" | "N" | "C" if what.is_some_and(What::is_pair) => {
                sign = sign.or(Some(matches!(last, "P" | "T")));
            }
            "A" | "B" if what == Some(What::Data) => channel = last.chars().next(),
            _ => return None,
        }
    }
    let mut what = what?;
    for word in std::iter::once(tail).chain(words) {
        let letter = word.chars().next().filter(|_| word.len() == 1);
        match letter {
            Some('T' | 'P') if what.is_pair() && sign.is_none() => sign = Some(true),
            Some('C' | 'N') if what.is_pair() && sign.is_none() => sign = Some(false),
            Some(c @ 'A'..='D') => channel = channel.or(Some(c)),
            Some(c) if c.is_ascii_digit() => number = number.or(word.parse().ok()),
            // `DQS_L`, `DM_U`: which half of 16 lines.
            Some(c @ ('L' | 'U')) if matches!(what, What::Strobe | What::Mask) => {
                let half = if c == 'L' { Half::Lower } else { Half::Upper };
                what = if what == What::Mask { What::MaskOf(half) } else { What::StrobeOf(half) };
            }
            // `CA_ODT`, which is no line of the commands.
            _ if word == "ODT" => what = What::Termination,
            _ => {}
        }
    }
    if sign.is_none() && what.is_pair() && is_inverted {
        sign = Some(false);
    }
    Some(Name { what, number, channel, sign })
}

impl What {
    fn is_pair(self) -> bool {
        matches!(self, What::Strobe | What::StrobeOf(_) | What::Clock | What::WriteClock)
    }

    fn duty(self) -> Duty {
        match self {
            What::Data | What::DataOf(_) | What::Check | What::Mask | What::MaskOf(_) => Duty::Data,
            What::Strobe | What::StrobeOf(_) | What::WriteClock => Duty::Strobe,
            What::Clock => Duty::Clock,
            What::Address
            | What::CommandAddress
            | What::Activate
            | What::Command
            | What::Enable
            | What::Termination => Duty::Command,
            What::Reset | What::Slow => Duty::Slow,
        }
    }
}

fn what(word: &str) -> Option<What> {
    use Half::{Lower, Upper};
    Some(match word {
        "DQ" => What::Data,
        "DQL" | "LDQ" => What::DataOf(Lower),
        "DQU" | "UDQ" => What::DataOf(Upper),
        "CB" => What::Check,
        "DM" | "DMI" | "DBI" | "DQM" => What::Mask,
        "LDM" | "DML" | "LDQM" | "DQML" | "LDMI" => What::MaskOf(Lower),
        "UDM" | "DMU" | "UDQM" | "DQMH" | "UDMI" => What::MaskOf(Upper),
        "DQS" | "RDQS" | "RWDS" => What::Strobe,
        "LDQS" | "DQSL" => What::StrobeOf(Lower),
        "UDQS" | "DQSU" => What::StrobeOf(Upper),
        "WCK" => What::WriteClock,
        "CK" | "CLK" => What::Clock,
        "A" => What::Address,
        "CA" => What::CommandAddress,
        "ACT" | "BG" => What::Activate,
        "BA" | "BS" | "RAS" | "CAS" | "WE" | "PAR" | "CS" | "S" => What::Command,
        "CKE" => What::Enable,
        "ODT" => What::Termination,
        "RESET" | "RST" => What::Reset,
        "ALERT" | "TEN" | "ZQ" | "MIR" | "CAI" | "TDQS" | "LBDQ" | "LBDQS" | "DLBDQ" | "DLBDQS"
        | "EVENT" | "SCL" | "SDA" | "SA" | "HSCL" | "HSDA" | "HSA" | "VREF" | "VREFCA" | "VREFDQ"
        | "PCAMP" | "ERR" | "INT" => What::Slow,
        _ => return None,
    })
}

/// Whether it is no signal: a supply, or a pin that is not used.
fn is_nothing(pin: &str) -> bool {
    let name = pin.to_uppercase();
    let name = name.trim_start_matches(|c: char| !c.is_ascii_alphanumeric());
    let first = name.split(|c: char| !c.is_ascii_alphanumeric()).next().unwrap_or("");
    let is_supply = ["VDD", "VSS", "VCC", "GND", "VPP", "VIN", "VBULK", "VTT", "VREF"].iter().any(|s| first.starts_with(s));
    is_supply || matches!(first, "" | "NC" | "NU" | "DNU" | "NF" | "RFU" | "SH" | "MP" | "PAD" | "EP" | "KEY" | "TP")
}

/// How much of a chip's signals have to be those of a memory. Its controller has many others.
const MOST: f64 = 0.7;

/// Looks at the pins of a part, each with its place among its pads, its name and its net. `is_known` says
/// that its own name is that of a memory, so that strange pins do not matter.
pub(crate) fn find(part: u32, pins: &[(u32, &str, NetId)], is_known: bool) -> Option<Memory> {
    let mut names: Vec<(usize, Name)> = Vec::new();
    let mut others = 0;
    for (i, (_, pin, _)) in pins.iter().enumerate() {
        match read(pin) {
            Some(name) => names.push((i, name)),
            None => others += usize::from(!is_nothing(pin)),
        }
    }
    let count = |f: &dyn Fn(What) -> bool| names.iter().filter(|(_, n)| f(n.what)).count();
    let has = |what: What| names.iter().any(|(_, n)| n.what == what);
    let data = count(&|w| matches!(w, What::Data | What::DataOf(_)));
    let quick = count(&|w| w != What::Slow);
    if !has(What::Clock) || !is_known && (quick as f64) < MOST * (quick + others) as f64 {
        return None;
    }
    let has_strobe = count(&|w| matches!(w, What::Strobe | What::StrobeOf(_))) > 0;
    let last = |what| names.iter().filter(|(_, n)| n.what == what).filter_map(|(_, n)| n.number).max();
    let commands = count(&|w| w == What::Command);
    let kind = if has(What::WriteClock) && has(What::CommandAddress) {
        MemoryKind::Lpddr5
    } else if let Some(last) = last(What::CommandAddress) {
        match has(What::Enable) {
            true if last > 5 => MemoryKind::Lpddr3,
            true => MemoryKind::Lpddr4,
            false => MemoryKind::Ddr5,
        }
    } else if has(What::Address) && commands > 0 {
        if has(What::Activate) {
            MemoryKind::Ddr4
        } else if !has_strobe {
            // A memory that is not refreshed has a clock too, but no row and column lines.
            has(What::Enable).then_some(MemoryKind::Sdram)?
        } else if has(What::Reset) {
            MemoryKind::Ddr3
        } else if has(What::Termination) {
            MemoryKind::Ddr2
        } else {
            MemoryKind::Ddr1
        }
    } else if data >= 8 && !has(What::Address) {
        MemoryKind::Octal
    } else {
        return None;
    };
    if data < 4 {
        return None;
    }
    let lanes = Lanes::of(&names);
    let pins = names.iter().filter(|(i, _)| pins[*i].2 != NetId::NONE).map(|&(i, name)| {
        let (pad, _, net) = pins[i];
        // Newer ones have a pin that sets the termination of their commands. It never changes.
        let is_fixed = name.what == What::Termination && kind >= MemoryKind::Ddr5;
        let duty = if is_fixed { Duty::Slow } else { name.what.duty() };
        let lane = matches!(duty, Duty::Data | Duty::Strobe).then(|| lanes.lane(&name)).flatten();
        let is_positive = name.what.is_pair().then(|| name.sign.unwrap_or(true));
        MemoryPin { net, pad, duty, channel: name.channel, lane, is_positive }
    });
    let mut memory = Memory { part, kind, pins: pins.collect() };
    // A clock with one line has no partner.
    let alone: Vec<usize> = (0..memory.pins.len())
        .filter(|&i| memory.pins[i].is_positive.is_some() && memory.partner(&memory.pins[i]).is_none())
        .collect();
    alone.into_iter().for_each(|i| memory.pins[i].is_positive = None);
    Some(memory)
}

/// How the data lines of a memory are shared among its strobes.
struct Lanes {
    /// Data bytes in each channel, without those to correct errors.
    bytes: u8,
    /// Modules made of chips with four data lines have two strobes for each byte. The second half
    /// of the strobes is for the upper halves.
    halves_from: Option<u8>,
}

impl Lanes {
    fn of(names: &[(usize, Name)]) -> Lanes {
        let last = |what: What| names.iter().filter(|(_, n)| n.what == what).filter_map(|(_, n)| n.number).max();
        let has_check = names.iter().any(|(_, n)| n.what == What::Check);
        let bytes = last(What::Data).map_or(1, |n| n / 8 + 1);
        let all = bytes + u8::from(has_check);
        let halves_from = last(What::Strobe).filter(|&n| n >= all).map(|_| all);
        Lanes { bytes, halves_from }
    }

    fn lane(&self, name: &Name) -> Option<Lane> {
        let number = name.number.unwrap_or(0);
        let lane = |byte, half: Option<bool>| {
            let is_upper = self.halves_from.map(|_| half.unwrap_or(false));
            Some(Lane { channel: name.channel, byte, is_upper })
        };
        let half = |h: Half| u8::from(h == Half::Upper);
        match name.what {
            What::Data => lane(number / 8, Some(number % 8 >= 4)),
            What::DataOf(h) | What::MaskOf(h) | What::StrobeOf(h) => lane(half(h), None),
            What::Check => lane(self.bytes, Some(number % 8 >= 4)),
            What::Strobe | What::Mask | What::WriteClock => match self.halves_from {
                Some(all) if number >= all => lane(number - all, Some(true)),
                _ => lane(number, Some(false)),
            },
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With each pin on a net of its own.
    fn memory(pins: &str) -> Option<Memory> {
        let pins: Vec<(u32, &str, NetId)> =
            pins.split_whitespace().zip(1..).map(|(p, i)| (i, p, NetId(i))).collect();
        find(0, &pins, false)
    }

    fn names<'a>(all: &'a str, pins: impl Iterator<Item = &'a MemoryPin>) -> Vec<&'a str> {
        let all: Vec<&str> = all.split_whitespace().collect();
        pins.map(|p| all[p.pad as usize - 1]).collect()
    }

    fn numbered(name: &str, count: usize) -> String {
        (0..count).map(|i| format!("{} ", name.replace('#', &i.to_string()))).collect()
    }

    fn ddr3() -> String {
        numbered("A#", 10)
            + &numbered("DQ#", 16)
            + "A10/AP A11 A12/~{BC} A13 BA0 BA1 BA2 CK CKE LDM LDQS NC ODT UDM UDQS VDD VDDQ VREFCA VREFDQ \
               VSS VSSQ ZQ ~{CAS} ~{CK} ~{CS} ~{LDQS} ~{RAS} ~{RESET} ~{UDQS} ~{WE}"
    }

    fn ddr4() -> String {
        numbered("A#", 10)
            + &numbered("DQ#", 16)
            + "A10/AP A11 A12/~{BC} A13 A14/~{WE} A15/~{CAS} A16/~{RAS} BA0 BA1 BG0 CKE CK_c CK_t LDQS_c \
               LDQS_t NC NF/~{LDM/~LDBI} NF/~{UDM/~UDBI} ODT PAR TEN UDQS_c UDQS_t VDD VPP VREFCA VSS ZQ \
               ~{ACT} ~{ALERT} ~{CS} ~{RESET}"
    }

    fn lpddr4() -> String {
        let one = |c: &str| {
            numbered(&format!("CA#_{c}"), 6)
                + &numbered(&format!("DQ#_{c}"), 16)
                + &numbered(&format!("DMI#_{c} DQS#_C_{c} DQS#_T_{c}"), 2)
                + &format!("CKE0_{c} CK_C_{c} CK_T_{c} CS0_{c} ODT_CA_{c} ")
        };
        one("A") + &one("B") + "DNU NC RESET_N VDD1 VDD2 VDDQ VSS ZQ0"
    }

    fn ddr5() -> String {
        numbered("CA#", 14)
            + &numbered("DQ#", 8)
            + "ALERT_N CAI CA_ODT CK_C CK_T CS_N DNU DQS_C DQS_T LBDQ LBDQS MIR RESET_N TDQS_C TDQS_T TEN \
               VDD VDDQ VPP VSS ZQ"
    }

    #[test]
    fn knows_each_kind() {
        let sdram = numbered("A#", 12)
            + &numbered("DQ#", 16)
            + "BS0 BS1 CKE CLK LDQM NC UDQM VDD VSS ~{CAS} ~{CS} ~{RAS} ~{WE}";
        let ddr2 = ddr3().replace(" ~{RESET}", "");
        let ddr1 = ddr2.replace(" ODT", "");
        let hyper = numbered("DQ#", 8) + "CK+ CK- NC RWDS VCC VCCQ VSS ~{CS} ~{RESET}";
        let lpddr5 = lpddr4().replace("CKE0", "CS1") + &numbered("WCK#_T_A WCK#_C_A WCK#_T_B WCK#_C_B", 2);
        let lpddr3 = numbered("CA#", 10) + &numbered("DQ#", 32) + &numbered("DQS#_t DQS#_c DM#", 4) + "CK_t CK_c CKE0 CS0_n ODT";
        for (pins, kind) in [
            (sdram, MemoryKind::Sdram),
            (hyper, MemoryKind::Octal),
            (ddr1, MemoryKind::Ddr1),
            (ddr2, MemoryKind::Ddr2),
            (ddr3(), MemoryKind::Ddr3),
            (ddr4(), MemoryKind::Ddr4),
            (ddr5(), MemoryKind::Ddr5),
            (lpddr3, MemoryKind::Lpddr3),
            (lpddr4(), MemoryKind::Lpddr4),
            (lpddr5, MemoryKind::Lpddr5),
        ] {
            assert_eq!(memory(&pins).map(|m| m.kind), Some(kind), "{pins}");
        }
    }

    #[test]
    fn leaves_other_chips_alone() {
        let sram = numbered("A#", 19) + &numbered("DQ#", 8) + "CE# OE# VCC VSS WE#";
        let flash = "DQ0 DQ1 DQ2 DQ3 CLK S# VCC VSS";
        let fpga = ddr4() + &numbered("IO_L#P IO_L#N", 40);
        let shift = "D0 D1 D2 D3 D4 D5 D6 D7 CLK Q7 VCC GND";
        for pins in [&sram, flash, &fpga, shift, ""] {
            assert_eq!(memory(pins), None, "{pins}");
        }
    }

    #[test]
    fn a_known_name_makes_up_for_strange_pins() {
        let strange = ddr3() + &numbered("X#", 40);
        let pins: Vec<(u32, &str, NetId)> = strange.split_whitespace().zip(1..).map(|(p, i)| (i, p, NetId(i))).collect();
        assert_eq!(find(0, &pins, false), None);
        assert_eq!(find(0, &pins, true).map(|m| m.kind), Some(MemoryKind::Ddr3));
    }

    #[test]
    fn sorts_the_lines_of_a_chip() {
        let all = ddr4();
        let m = memory(&all).unwrap();
        let lanes = m.lanes();
        assert_eq!(lanes.iter().map(Lane::to_string).collect::<Vec<_>>(), ["byte 0", "byte 1"]);
        let upper = names(&all, m.of_lane(lanes[1]));
        assert_eq!(upper.len(), 11, "{upper:?}");
        for pin in ["DQ8", "DQ15", "UDQS_c", "UDQS_t", "NF/~{UDM/~UDBI}"] {
            assert!(upper.contains(&pin), "{pin} {upper:?}");
        }
        let commands = names(&all, m.commands(None));
        // 17 addresses, two bank lines, one group, ACT, PAR, CS, CKE, ODT and the clock.
        assert_eq!(commands.len(), 27, "{commands:?}");
        assert!(!commands.contains(&"TEN") && !commands.contains(&"~{RESET}"));
        let strobe = m.pins.iter().find(|p| p.duty == Duty::Strobe && p.is_positive == Some(true)).unwrap();
        let other = m.partner(strobe).unwrap();
        assert_eq!(names(&all, [strobe, other].into_iter()), ["LDQS_t", "LDQS_c"]);
        let all = ddr5();
        let m = memory(&all).unwrap();
        // 14 addresses, CS and the clock.
        assert_eq!(names(&all, m.commands(None)).len(), 17);
    }

    #[test]
    fn tells_channels_apart() {
        let all = lpddr4();
        let m = memory(&all).unwrap();
        assert_eq!(m.lanes().len(), 4);
        assert_eq!(m.lanes()[3].to_string(), "byte 1 of channel B");
        assert_eq!(names(&all, m.of_lane(m.lanes()[3])).len(), 11);
        assert_eq!(m.channels(), [Some('A'), Some('B')]);
        let commands = names(&all, m.commands(Some('B')));
        assert_eq!(commands.len(), 10, "{commands:?}");
    }

    #[test]
    fn halves_the_bytes_of_large_modules() {
        let one = |c: &str| {
            numbered(&format!("CA#_{c}"), 7)
                + &numbered(&format!("DQ#_{c}"), 32)
                + &numbered(&format!("CB#_{c}"), 8)
                + &numbered(&format!("DQS#_{c}_C DQS#_{c}_T"), 10)
                + &format!("CS0_{c}_N CS1_{c}_N PAR_{c} ")
        };
        let all = one("A") + &one("B") + "CK_C CK_T ALERT_N RESET_N HSCL HSDA HSA PCAMP VSS VIN_BULK";
        let m = memory(&all).unwrap();
        assert_eq!((m.kind, m.lanes().len()), (MemoryKind::Ddr5, 20));
        for lane in m.lanes() {
            assert_eq!(names(&all, m.of_lane(lane)).len(), 6, "{lane}");
        }
        let last = names(&all, m.of_lane(m.lanes()[19]));
        assert_eq!(last, ["CB4_B", "CB5_B", "CB6_B", "CB7_B", "DQS9_B_C", "DQS9_B_T"]);
        assert_eq!(names(&all, m.commands(Some('A'))).len(), 12);
    }

    #[test]
    fn a_half_can_stand_behind_the_name() {
        let what = |pin| read(pin).map(|n| (n.what, n.sign));
        for one in ["DQS_L", "DQSL", "LDQS"] {
            assert_eq!(what(one), Some((What::StrobeOf(Half::Lower), None)), "{one}");
        }
        assert_eq!(what("~{DQS_U}"), Some((What::StrobeOf(Half::Upper), Some(false))));
        assert_eq!(what("DM_U"), Some((What::MaskOf(Half::Upper), None)));
    }

    #[test]
    fn reads_kinds_in_names() {
        for (name, kind) in [
            ("/DDR4-PS.DQ5", Some(MemoryKind::Ddr4)),
            ("LPDDR4X_CA0", Some(MemoryKind::Lpddr4)),
            ("DDR3L", Some(MemoryKind::Ddr3)),
            ("ADDR3", None),
            ("DDR_D0", None),
        ] {
            assert_eq!(MemoryKind::in_name(name), kind, "{name}");
        }
    }
}
