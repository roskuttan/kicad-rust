//! The kinds of this processor, and which pin is which.

/// One of the family.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Model {
    pub name: &'static str,
    /// Bytes for the program.
    pub flash: usize,
    /// The last place of its memory.
    pub(super) end: u16,
    /// Words from one interrupt to the next in their table.
    pub(super) apart: u16,
}

const MODELS: [(&[&str], Model); 4] = [
    (&["MEGA328", "M328P"], Model { name: "ATmega328P", flash: 0x8000, end: 0x8FF, apart: 2 }),
    (&["MEGA168"], Model { name: "ATmega168", flash: 0x4000, end: 0x4FF, apart: 2 }),
    (&["MEGA88"], Model { name: "ATmega88", flash: 0x2000, end: 0x4FF, apart: 1 }),
    (&["MEGA48"], Model { name: "ATmega48", flash: 0x1000, end: 0x2FF, apart: 1 }),
];

impl Model {
    /// Finds one by what a part is called, in capitals. The 328PB is another one.
    pub fn of(names: &str) -> Option<Model> {
        let is_it = |words: &[&str]| words.iter().any(|w| names.contains(w));
        let found = MODELS.iter().find(|(words, _)| is_it(words));
        found.map(|f| f.1).filter(|_| !names.contains("328PB"))
    }
}

/// What a pad of the chip is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Place {
    /// From 0 on: `PB0` to `PB7`, `PC0` to `PC7`, `PD0` to `PD7`.
    Pin(u8),
    /// Only for the converter: 6 and 7.
    Analog(u8),
    Reference,
}

impl Place {
    /// By the name of a pin, in capitals, such as `PC6/~{RESET}` or `(PCINT5/SCK)PB5`.
    pub fn of(name: &str) -> Option<Place> {
        let words = name.split(|c: char| !c.is_ascii_alphanumeric());
        words.into_iter().find_map(|word| match word.as_bytes() {
            [b'P', port @ b'B'..=b'D', bit @ b'0'..=b'7'] => {
                Some(Place::Pin((port - b'B') * 8 + bit - b'0'))
            }
            [b'A', b'D', b'C', k @ b'6'..=b'7'] => Some(Place::Analog(k - b'0')),
            b"AREF" => Some(Place::Reference),
            _ => None,
        })
    }

    /// By the number of a pad and how many there are, if the pins have no names.
    pub fn numbered(number: u32, count: usize) -> Option<Place> {
        let pin = |port: char, bit: u32| {
            Some(Place::Pin(((port as u8 - b'B') as u32 * 8 + bit) as u8))
        };
        match (count, number) {
            (28, 1) | (32 | 33, 29) => pin('C', 6),
            (28, 2..=6) => pin('D', number - 2),
            (28, 9 | 10) => pin('B', number - 3),
            (28, 11..=13) => pin('D', number - 6),
            (28, 14..=19) => pin('B', number - 14),
            (28, 21) | (32 | 33, 20) => Some(Place::Reference),
            (28, 23..=28) => pin('C', number - 23),
            (32 | 33, 1 | 2) => pin('D', number + 2),
            (32 | 33, 7 | 8) => pin('B', number - 1),
            (32 | 33, 9..=11) => pin('D', number - 4),
            (32 | 33, 12..=17) => pin('B', number - 12),
            (32 | 33, 19) => Some(Place::Analog(6)),
            (32 | 33, 22) => Some(Place::Analog(7)),
            (32 | 33, 23..=28) => pin('C', number - 23),
            (32 | 33, 30..=32) => pin('D', number - 30),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pins_are_found_by_name_and_number() {
        assert_eq!(Place::of("PC6/~{RESET}"), Some(Place::Pin(14)));
        assert_eq!(Place::of("(PCINT5/SCK)PB5"), Some(Place::Pin(5)));
        assert_eq!(Place::of("ADC7"), Some(Place::Analog(7)));
        assert_eq!(Place::of("AVCC"), None);
        // `SCK` in both packages, and the last of each.
        assert_eq!(Place::numbered(19, 28), Some(Place::Pin(5)));
        assert_eq!(Place::numbered(17, 32), Some(Place::Pin(5)));
        assert_eq!(Place::numbered(32, 33), Some(Place::Pin(18)));
        for count in [28, 32] {
            let mut all: Vec<u8> = (1..=count as u32)
                .filter_map(|n| match Place::numbered(n, count) {
                    Some(Place::Pin(k)) => Some(k),
                    _ => None,
                })
                .collect();
            all.sort_unstable();
            assert_eq!(all, (0..24).filter(|k| *k != 15).collect::<Vec<u8>>());
        }
    }

    #[test]
    fn only_those_that_are_known() {
        assert_eq!(Model::of("ATMEGA328P-AU").map(|m| m.flash), Some(0x8000));
        assert_eq!(Model::of("ATMEGA328PB-AU"), None);
        assert_eq!(Model::of("ATMEGA2560"), None);
    }
}
