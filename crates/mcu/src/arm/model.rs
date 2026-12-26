//! The chips of the family STM32F1, by their name.

/// One of them, up to 128 KB of flash.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Chip {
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

impl Chip {
    /// By a name like `STM32F103C8T6`.
    pub fn of(name: &str) -> Option<Chip> {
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
        Some(Chip { name, flash: flash * 1024, ram: ram * 1024 })
    }
}
