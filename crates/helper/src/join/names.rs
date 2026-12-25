//! What the names of pins say about interfaces: `I2C1_SCL`, `SDA/SDI`, `USB_D+`, `U0TXD`.

/// An interface that chips talk over.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum Bus {
    Usb,
    I2c,
    Spi,
    Qspi,
    Uart,
    /// From a controller to the chip that drives the two wires.
    CanLogic,
    Can,
    Rs485,
    I2s,
    Sd,
    Swd,
    Jtag,
}

impl Bus {
    pub fn word(self) -> &'static str {
        match self {
            Bus::Usb => "USB",
            Bus::I2c => "I2C",
            Bus::Spi => "SPI",
            Bus::Qspi => "QSPI",
            Bus::Uart => "UART",
            Bus::CanLogic | Bus::Can => "CAN",
            Bus::Rs485 => "RS485",
            Bus::I2s => "I2S",
            Bus::Sd => "SD",
            Bus::Swd => "SWD",
            Bus::Jtag => "JTAG",
        }
    }

    /// Whether several chips can share the same wires.
    pub fn is_shared(self) -> bool {
        matches!(self, Bus::I2c | Bus::Spi | Bus::Can | Bus::Rs485)
    }
}

/// One line of an interface, as the chip itself sees it.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum Line {
    Data,
    Clock,
    /// Data to the controlled chip and back, named the same on both.
    Mosi,
    Miso,
    /// Data into this chip and out of it.
    In,
    Out,
    Select,
    Tx,
    Rx,
    Rts,
    Cts,
    Plus,
    Minus,
    Word,
    Master,
    Command,
    Mode,
    Trace,
    Bit(u8),
}

/// A line that a pin can be.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Role {
    pub bus: Bus,
    /// Which one of several, such as `I2C1`. Empty if the name does not say.
    pub which: String,
    pub line: Line,
}

type Named = (&'static str, Line, bool);

/// Names of lines for each interface. `true` for names that say enough without the interface.
const LINES: [(Bus, &[Named]); 11] = {
    use Line::*;
    [
        (
            Bus::Usb,
            &[
                ("D+", Plus, true),
                ("DP", Plus, true),
                ("D-", Minus, true),
                ("DM", Minus, true),
                ("DN", Minus, true),
            ],
        ),
        (Bus::I2c, &[("SDA", Data, true), ("SCL", Clock, true)]),
        (
            Bus::Spi,
            &[
                ("SCK", Clock, true),
                ("SCLK", Clock, true),
                ("CLK", Clock, true),
                ("MOSI", Mosi, true),
                ("COPI", Mosi, true),
                ("PICO", Mosi, true),
                ("SIMO", Mosi, true),
                ("MISO", Miso, true),
                ("CIPO", Miso, true),
                ("POCI", Miso, true),
                ("SOMI", Miso, true),
                ("SDI", In, true),
                ("DI", In, true),
                ("DIN", In, true),
                ("SI", In, true),
                ("SDO", Out, true),
                ("DO", Out, true),
                ("DOUT", Out, true),
                ("SO", Out, true),
                ("CS", Select, true),
                ("NCS", Select, true),
                ("CSN", Select, true),
                ("CSB", Select, true),
                ("SCS", Select, true),
                ("SCSN", Select, true),
                ("NSS", Select, true),
                ("SS", Select, true),
            ],
        ),
        (
            Bus::Qspi,
            &[
                ("CLK", Clock, true),
                ("SCLK", Clock, true),
                ("SCK", Clock, true),
                ("CS", Select, true),
                ("SS", Select, true),
                ("NCS", Select, true),
                ("IO0", Bit(0), true),
                ("IO1", Bit(1), true),
                ("IO2", Bit(2), true),
                ("IO3", Bit(3), true),
                ("SD0", Bit(0), false),
                ("SD1", Bit(1), false),
                ("SD2", Bit(2), false),
                ("SD3", Bit(3), false),
            ],
        ),
        (
            Bus::Uart,
            &[
                ("TX", Tx, true),
                ("TXD", Tx, true),
                ("TXO", Tx, true),
                ("RX", Rx, true),
                ("RXD", Rx, true),
                ("RXI", Rx, true),
                ("RTS", Rts, true),
                ("CTS", Cts, true),
            ],
        ),
        (
            Bus::CanLogic,
            &[("TX", Tx, false), ("TXD", Tx, false), ("RX", Rx, false), ("RXD", Rx, false)],
        ),
        (
            Bus::I2s,
            &[
                ("BCLK", Clock, true),
                ("BCK", Clock, true),
                ("SCK", Clock, true),
                ("CK", Clock, false),
                ("LRCLK", Word, true),
                ("LRCK", Word, true),
                ("LRC", Word, true),
                ("WS", Word, true),
                ("WCLK", Word, true),
                ("FS", Word, false),
                ("DIN", In, true),
                ("SDIN", In, true),
                ("SDI", In, false),
                ("DOUT", Out, true),
                ("SDOUT", Out, true),
                ("SDO", Out, false),
                ("SD", Data, true),
                ("MCLK", Master, true),
                ("MCK", Master, false),
            ],
        ),
        (
            Bus::Sd,
            &[
                ("CLK", Clock, true),
                ("CK", Clock, false),
                ("CMD", Command, true),
                ("DAT0", Bit(0), true),
                ("DAT1", Bit(1), true),
                ("DAT2", Bit(2), true),
                ("DAT3", Bit(3), true),
                ("D0", Bit(0), false),
                ("D1", Bit(1), false),
                ("D2", Bit(2), false),
                ("D3", Bit(3), false),
            ],
        ),
        (
            Bus::Swd,
            &[
                ("SWDIO", Data, true),
                ("SWDAT", Data, true),
                ("SWCLK", Clock, true),
                ("SWDCLK", Clock, true),
                ("SWO", Trace, true),
            ],
        ),
        (
            Bus::Jtag,
            &[
                ("TCK", Clock, true),
                ("JTCK", Clock, true),
                ("TMS", Mode, true),
                ("JTMS", Mode, true),
                ("TDI", In, true),
                ("JTDI", In, true),
                ("TDO", Out, true),
                ("JTDO", Out, true),
            ],
        ),
        (Bus::Can, &[("CANH", Plus, true), ("CANL", Minus, true)]),
    ]
};

/// What the part in front of a line's name says: `USART` of `USART1_TX`.
fn family(word: &str) -> Option<Bus> {
    let name = word.trim_end_matches(|c: char| c.is_ascii_digit());
    Some(match name {
        "I2C" | "FMPI2C" | "LPI2C" | "TWI" | "SMBUS" | "FI2C" => Bus::I2c,
        "SPI" | "HSPI" | "VSPI" | "FSPI" | "LPSPI" | "SUBGHZSPI" => Bus::Spi,
        "QUADSPI" | "QSPI" | "OCTOSPI" | "OCTOSPIM" | "XSPI" => Bus::Qspi,
        "UART" | "USART" | "LPUART" | "U" => Bus::Uart,
        "USB" | "OTG" | "UD" => Bus::Usb,
        "CAN" | "FDCAN" | "TWAI" => Bus::CanLogic,
        "I2S" => Bus::I2s,
        "SDIO" | "SDMMC" | "SDHC" | "MMC" => Bus::Sd,
        "SYS" | "DEBUG" => Bus::Swd,
        _ => return None,
    })
}

/// The lines that one word, such as `I2C1_SCL`, stands for.
fn word(token: &str, out: &mut Vec<Role>) {
    let mut put = |bus, which: &str, line| {
        let role = Role { bus, which: which.to_owned(), line };
        if !out.contains(&role) {
            out.push(role);
        }
    };
    if let "TXCAN" | "RXCAN" = token {
        return put(Bus::CanLogic, "", if token == "TXCAN" { Line::Tx } else { Line::Rx });
    }
    // `USB_D+` and `UD+`, but also `USBDP`.
    for (head, bus) in [("USB_", Bus::Usb), ("USB", Bus::Usb), ("U", Bus::Usb), ("CAN_", Bus::Can)]
    {
        let rest = token.strip_prefix(head).unwrap_or("");
        match (bus, rest) {
            (_, "D+" | "DP") if bus == Bus::Usb => return put(bus, "", Line::Plus),
            (_, "D-" | "DM" | "DN") if bus == Bus::Usb => return put(bus, "", Line::Minus),
            (Bus::Can, "H" | "P") => return put(bus, "", Line::Plus),
            (Bus::Can, "L" | "N") => return put(bus, "", Line::Minus),
            _ => {}
        }
    }
    let (head, last) = token.rsplit_once('_').unwrap_or(("", token));
    if !head.is_empty() {
        let first = head.split('_').next().unwrap_or("");
        let Some(bus) = head.split('_').rev().find_map(family) else { return };
        for (b, lines) in &LINES {
            let fits = *b == bus || (bus == Bus::Swd && *b == Bus::Jtag);
            if let (true, Some(l)) = (fits, lines.iter().find(|l| l.0 == last)) {
                // Debugging is there once.
                let which = if bus == Bus::Swd { "" } else { first };
                put(*b, which, l.1);
            }
        }
        return;
    }
    // `U0TXD`, `UTXD`.
    if let Some(rest) = token.strip_prefix('U') {
        let name = rest.trim_start_matches(|c: char| c.is_ascii_digit());
        let lines = LINES.iter().filter(|l| l.0 == Bus::Uart).flat_map(|l| l.1);
        if let Some((_, line, _)) = lines.clone().find(|l| l.0 == name) {
            return put(Bus::Uart, &token[..token.len() - name.len()], *line);
        }
    }
    // `SDA`, `SDA1`, `TXD0`.
    for (bus, lines) in &LINES {
        let bare = token.trim_end_matches(|c: char| c.is_ascii_digit());
        for (name, line, _) in lines.iter().filter(|l| l.2) {
            if *name == token {
                put(*bus, "", *line);
            } else if *name == bare && !matches!(line, Line::Bit(_)) {
                put(*bus, &token[bare.len()..], *line);
            }
        }
    }
}

/// Everything that a name says: `SDA/SDI` is a line of two interfaces.
pub fn roles(name: &str) -> Vec<Role> {
    let name: String =
        name.replace("_{", "").to_uppercase().chars().filter(|c| !"~{}".contains(*c)).collect();
    let mut out = Vec::new();
    for token in name.split(['/', '(', ')', ' ', ',', '|']).filter(|t| !t.is_empty()) {
        word(token, &mut out);
        // `DEBUG_JTMS-SWDIO`
        if token.contains('-') && !token.ends_with('-') {
            token.split('-').for_each(|t| word(t, &mut out));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn has(name: &str, bus: Bus, which: &str, line: Line) -> bool {
        roles(name).contains(&Role { bus, which: which.to_owned(), line })
    }

    #[test]
    fn reads_names_of_pins() {
        assert!(has("I2C1_SCL", Bus::I2c, "I2C1", Line::Clock));
        assert!(has("SDA/SDI", Bus::I2c, "", Line::Data));
        assert!(has("SDA/SDI", Bus::Spi, "", Line::In));
        assert!(has("USB_OTG_FS_DP", Bus::Usb, "USB", Line::Plus));
        assert!(has("USB_D-", Bus::Usb, "", Line::Minus));
        assert!(has("D-", Bus::Usb, "", Line::Minus));
        assert!(has("UD+", Bus::Usb, "", Line::Plus));
        assert!(has("LPUART1_TX", Bus::Uart, "LPUART1", Line::Tx));
        assert!(has("U0TXD", Bus::Uart, "U0", Line::Tx));
        assert!(has("TXD0/IO1", Bus::Uart, "0", Line::Tx));
        assert!(has("FDCAN1_RX", Bus::CanLogic, "FDCAN1", Line::Rx));
        assert!(has("CAN_H", Bus::Can, "", Line::Plus));
        assert!(has("~{CS}", Bus::Spi, "", Line::Select));
        assert!(has("DI/IO_{0}", Bus::Qspi, "", Line::Bit(0)));
        assert!(has("DEBUG_JTMS-SWDIO", Bus::Swd, "", Line::Data));
        assert!(has("SDMMC1_D3", Bus::Sd, "SDMMC1", Line::Bit(3)));
        for name in ["TIM4_CH1", "PB6", "VDD", "GND", "ETH_RMII_TXD0", "LTDC_CLK", "OUT1", "IN+"] {
            assert_eq!(roles(name), [], "{name}");
        }
    }
}
