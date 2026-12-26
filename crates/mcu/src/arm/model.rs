//! The chips of the family STM32F1, by their name.

/// One of them, up to 128 KB of flash.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Stm32 {
    pub name: &'static str,
    /// Bytes for the program, and of memory.
    pub flash: usize,
    pub ram: usize,
}

const NAMES: [&str; 8] = [
    "STM32F103x4",
    "STM32F103x6",
    "STM32F103x8",
    "STM32F103xB",
    "STM32F101x8",
    "STM32F101xB",
    "STM32F102x8",
    "STM32F102xB",
];

impl Stm32 {
    /// By a name like `STM32F103C8T6`.
    pub fn of(name: &str) -> Option<Stm32> {
        let name = name.trim().to_ascii_uppercase();
        let rest = &name[name.find("STM32F10")? + 8..];
        let kind = rest.chars().next()?;
        // One letter for the pins, then one for the size.
        let size = rest.chars().nth(2)?;
        let like = format!("STM32F10{kind}x{size}");
        let name = NAMES.into_iter().find(|n| *n == like)?;
        let (flash, ram) = match (size, kind) {
            ('4', _) => (16, 6),
            ('6', _) => (32, 10),
            ('8', '3') => (64, 20),
            ('B', '3') => (128, 20),
            ('8', _) => (64, 10),
            _ => (128, 16),
        };
        Some(Stm32 { name, flash: flash * 1024, ram: ram * 1024 })
    }
}

/// `PA0` is 0, `PB0` 16, and so on. By the name of a pin, in capitals, such as `PA13/SWDIO`.
pub(crate) fn pin_of(name: &str) -> Option<usize> {
    let words = name.split(|c: char| !c.is_ascii_alphanumeric());
    words.into_iter().find_map(|word| {
        let rest = word.strip_prefix('P')?;
        let port = rest.bytes().next().filter(|b| (b'A'..=b'E').contains(b))? - b'A';
        let bit: usize = rest[1..].parse().ok().filter(|b| *b < 16)?;
        Some(usize::from(port) * 16 + bit)
    })
}

/// The names of the pins of a package, from 1 on, for boards that don't have them.
const FEW: [&str; 48] = [
    "VBAT", "PC13", "PC14", "PC15", "PD0", "PD1", "NRST", "VSSA", "VDDA", "PA0", "PA1", "PA2",
    "PA3", "PA4", "PA5", "PA6", "PA7", "PB0", "PB1", "PB2", "PB10", "PB11", "VSS", "VDD", "PB12",
    "PB13", "PB14", "PB15", "PA8", "PA9", "PA10", "PA11", "PA12", "PA13", "VSS", "VDD", "PA14",
    "PA15", "PB3", "PB4", "PB5", "PB6", "PB7", "BOOT0", "PB8", "PB9", "VSS", "VDD",
];
const MORE: [&str; 64] = [
    "VBAT", "PC13", "PC14", "PC15", "PD0", "PD1", "NRST", "PC0", "PC1", "PC2", "PC3", "VSSA",
    "VDDA", "PA0", "PA1", "PA2", "PA3", "VSS", "VDD", "PA4", "PA5", "PA6", "PA7", "PC4", "PC5",
    "PB0", "PB1", "PB2", "PB10", "PB11", "VSS", "VDD", "PB12", "PB13", "PB14", "PB15", "PC6",
    "PC7", "PC8", "PC9", "PA8", "PA9", "PA10", "PA11", "PA12", "PA13", "VSS", "VDD", "PA14",
    "PA15", "PC10", "PC11", "PC12", "PD2", "PB3", "PB4", "PB5", "PB6", "PB7", "BOOT0", "PB8",
    "PB9", "VSS", "VDD",
];

pub(crate) fn name_of(number: usize, count: usize) -> Option<&'static str> {
    let k = number.checked_sub(1)?;
    match count {
        48 | 49 => FEW.get(k).copied(),
        64 => MORE.get(k).copied(),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_by_name() {
        let small = Stm32::of("STM32F103C8T6").unwrap();
        assert_eq!((small.flash, small.ram), (0x1_0000, 0x5000));
        assert_eq!(Stm32::of("stm32f103cbt6 ").map(|c| c.flash), Some(0x2_0000));
        assert_eq!(Stm32::of("STM32F103ZET6"), None);
        assert_eq!(Stm32::of("STM32F407VG"), None);
        assert_eq!(pin_of("PA13/SWDIO"), Some(13));
        assert_eq!(pin_of("PB2-BOOT1"), Some(18));
        assert_eq!(pin_of("PWR"), None);
    }

    #[test]
    fn each_pin_is_there_once() {
        for count in [48, 64] {
            let all = (1..=count).filter_map(|n| pin_of(name_of(n, count)?));
            let mut all: Vec<usize> = all.collect();
            let many = all.len();
            all.sort_unstable();
            all.dedup();
            assert_eq!((all.len(), many), if count == 48 { (37, 37) } else { (51, 51) });
        }
    }
}
