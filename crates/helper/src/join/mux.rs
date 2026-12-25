//! Which lines the pins of controllers can be, where the symbol does not list it. From the tables
//! in their datasheets.

use super::names::{Bus, Line, Role};

/// What a pin can be besides its name.
#[derive(Default, Debug)]
pub struct Can {
    pub roles: Vec<Role>,
    /// Every slow line, as the chip can lead any of them to any pin.
    pub any: bool,
    /// A plain pin that a program can switch.
    pub free: bool,
}

fn number(name: &str, heads: &[&str]) -> Option<u32> {
    name.split(['/', ' ']).find_map(|t| {
        let rest = heads.iter().find_map(|h| t.strip_prefix(h))?;
        rest.parse().ok()
    })
}

fn role(bus: Bus, which: String, line: Line) -> Role {
    Role { bus, which, line }
}

/// `chip` and `pin` in capitals.
pub fn can(chip: &str, pin: &str) -> Can {
    use Line::*;
    let mut out = Can { free: is_port(pin), ..Can::default() };
    if chip.starts_with("RP20") || chip.starts_with("RP23") {
        let Some(n) = number(pin, &["GPIO"]) else { return out };
        let data = if n % 2 == 0 { Data } else { Clock };
        out.roles.push(role(Bus::I2c, format!("I2C{}", n / 2 % 2), data));
        let spi = [Miso, Select, Clock, Mosi][n as usize % 4];
        out.roles.push(role(Bus::Spi, format!("SPI{}", n / 8 % 2), spi));
        let uart = [Tx, Rx, Cts, Rts][n as usize % 4];
        out.roles.push(role(Bus::Uart, format!("UART{}", (n + 4) / 8 % 2), uart));
    } else if chip.starts_with("ESP32") {
        let Some(n) = number(pin, &["GPIO", "IO"]) else { return out };
        // Left out: pins that choose how the chip starts, those of its memory and of USB, and
        // those that can only read.
        let kept: &[u32] = if chip.starts_with("ESP32-S3") {
            &[0, 3, 19, 20, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 43, 44, 45, 46]
        } else if chip.starts_with("ESP32-S2") {
            &[0, 19, 20, 26, 27, 28, 29, 30, 31, 32, 43, 44, 45, 46]
        } else if chip.starts_with("ESP32-C3") {
            &[2, 8, 9, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21]
        } else if ["ESP32-C", "ESP32-H", "ESP32-P"].iter().any(|c| chip.starts_with(c)) {
            // Not looked up yet.
            out.free = false;
            return out;
        } else {
            &[0, 1, 2, 3, 5, 6, 7, 8, 9, 10, 11, 12, 15, 34, 35, 36, 37, 38, 39]
        };
        out.any = !kept.contains(&n);
        out.free = out.any;
    } else if chip.starts_with("NRF52") || chip.starts_with("NRF53") || chip.starts_with("NRF91") {
        let own = ["XL", "NFC", "RESET", "SWO", "TRACE"];
        let is_port = pin.split('/').any(|t| {
            t.strip_prefix('P')
                .and_then(|t| t.split_once('.'))
                .is_some_and(|(a, b)| a.parse::<u32>().is_ok() && b.parse::<u32>().is_ok())
        });
        out.any = is_port && !own.iter().any(|w| pin.contains(w));
        out.free = out.any;
    } else if ["ATMEGA48", "ATMEGA88", "ATMEGA168", "ATMEGA328"].iter().any(|c| chip.starts_with(c))
    {
        let found = match pin.split('/').next().unwrap_or("") {
            "PB2" => role(Bus::Spi, "SPI".into(), Select),
            "PB3" => role(Bus::Spi, "SPI".into(), Mosi),
            "PB4" => role(Bus::Spi, "SPI".into(), Miso),
            "PB5" => role(Bus::Spi, "SPI".into(), Clock),
            "PC4" => role(Bus::I2c, "I2C".into(), Data),
            "PC5" => role(Bus::I2c, "I2C".into(), Clock),
            "PD0" => role(Bus::Uart, "UART".into(), Rx),
            "PD1" => role(Bus::Uart, "UART".into(), Tx),
            _ => return out,
        };
        out.roles.push(found);
    }
    out
}

/// `PA3`, `GPIO12`, `IO4`, `P0.13`, `RB2`.
fn is_port(pin: &str) -> bool {
    pin.split(['/', ' ', '-']).any(|t| {
        let digits = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
        if let Some(rest) = t.strip_prefix("GPIO").or_else(|| t.strip_prefix("IO")) {
            return digits(rest);
        }
        let mut c = t.chars();
        matches!((c.next(), c.next()), (Some('P' | 'R'), Some('A'..='K'))) && digits(&t[2..])
    })
}
