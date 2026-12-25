//! What a net carries, and what that asks of its tracks.

/// An impedance and how far off it may be, in ohms.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Ohms {
    pub ohms: f64,
    pub from: f64,
    pub to: f64,
}

const fn ohms(ohms: f64, from: f64, to: f64) -> Option<Ohms> {
    Some(Ohms { ohms, from, to })
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum Bus {
    /// USB 2.0 that can run at 480 Mbit/s.
    Usb2,
    /// USB of a chip that only knows 12 Mbit/s.
    UsbFull,
    Usb3,
    Pcie,
    Hdmi,
    DisplayPort,
    Sata,
    /// Cameras and displays: CSI and DSI.
    Mipi,
    Ethernet,
    /// Other fast serial links, such as SFP or SGMII.
    Serial,
    Lvds,
    /// A clock on a pair.
    ClockPair,
    Ddr,
    Rgmii,
    SdCard,
    /// Flash memory with four or eight lines.
    Qspi,
    Clock,
    Spi,
    Crystal,
    /// From a radio to its antenna.
    Radio,
    /// The switching pin of a regulator.
    Switching,
    /// Slow by its nature: I²C, serial ports, resets, lamps, CAN.
    Slow,
    /// Nothing tells what it is.
    Unknown,
}

/// What a bus asks for. Times are in picoseconds.
#[derive(Clone, Copy, Debug)]
pub struct Needs {
    pub name: &'static str,
    /// Between the two lines of a pair.
    pub pair: Option<Ohms>,
    /// Of a line on its own.
    pub single: Option<Ohms>,
    /// How long an edge takes (10 % to 90 %), for a quick but usual driver. What is wrong on a
    /// track shorter than this is hardly seen.
    pub edge: f64,
    /// How much later one line of a pair may be than the other.
    pub skew: f64,
}

impl Bus {
    pub fn needs(self) -> Needs {
        let n = |name, pair, single, edge, skew| Needs { name, pair, single, edge, skew };
        match self {
            // USB 2.0, 7.1.1 and 7.1.2: 90 ohms +-15 %, edges of at least 500 ps, or 4 ns at full
            // speed. The usual guides ask for 3.8 mm, which is 25 ps.
            Bus::Usb2 => n("USB 2.0", ohms(90.0, 76.5, 103.5), None, 500.0, 25.0),
            Bus::UsbFull => n("USB at 12 Mbit/s", ohms(90.0, 76.5, 103.5), None, 4000.0, 400.0),
            // The standards for the next ones leave the board free as long as the eye is open.
            // Chip makers ask for 85 or 90 (USB 3, PCI Express) and 85 to 100 (DisplayPort).
            Bus::Usb3 => n("USB 3", ohms(90.0, 72.0, 105.0), None, 60.0, 5.0),
            Bus::Pcie => n("PCI Express", ohms(85.0, 72.0, 115.0), None, 50.0, 5.0),
            Bus::DisplayPort => n("DisplayPort", ohms(100.0, 76.0, 115.0), None, 75.0, 5.0),
            // HDMI 1.4, 4.2: 100 ohms +-15 %, edges of at least 75 ps.
            Bus::Hdmi => n("HDMI", ohms(100.0, 85.0, 115.0), None, 100.0, 15.0),
            Bus::Sata => n("SATA", ohms(100.0, 85.0, 115.0), None, 100.0, 5.0),
            // MIPI D-PHY, 9: receivers have 80 to 125 ohms.
            Bus::Mipi => n("MIPI", ohms(100.0, 80.0, 125.0), None, 150.0, 10.0),
            // IEEE 802.3: 100 ohms +-15 %, edges of 3 to 5 ns.
            Bus::Ethernet => n("Ethernet", ohms(100.0, 85.0, 115.0), None, 3000.0, 50.0),
            Bus::Serial => n("fast serial link", ohms(100.0, 80.0, 115.0), None, 40.0, 3.0),
            // TIA-644: 90 to 132 ohms.
            Bus::Lvds => n("LVDS", ohms(100.0, 85.0, 132.0), None, 300.0, 20.0),
            Bus::ClockPair => n("clock pair", ohms(100.0, 76.0, 120.0), None, 300.0, 20.0),
            // What a memory wants depends on its settings, so there is no one value.
            Bus::Ddr => n("DDR memory", None, None, 150.0, 5.0),
            Bus::Rgmii => n("RGMII", None, ohms(50.0, 40.0, 65.0), 750.0, 0.0),
            Bus::SdCard => n("SD card", None, ohms(50.0, 35.0, 75.0), 1500.0, 0.0),
            Bus::Qspi => n("fast flash memory", None, None, 1500.0, 0.0),
            Bus::Clock => n("clock", None, None, 1500.0, 0.0),
            Bus::Spi => n("SPI", None, None, 3000.0, 0.0),
            Bus::Crystal => n("crystal", None, None, 5000.0, 0.0),
            Bus::Radio => n("antenna line", None, ohms(50.0, 42.0, 59.0), 100.0, 0.0),
            Bus::Switching => n("switching node", None, None, 3000.0, 0.0),
            Bus::Slow => n("slow signal", None, None, 20_000.0, 0.0),
            Bus::Unknown => n("signal", None, None, 5000.0, 0.0),
        }
    }

    /// Whether it only says how a signal behaves, not what it is.
    pub(crate) fn is_general(self) -> bool {
        matches!(
            self,
            Bus::Serial | Bus::Lvds | Bus::ClockPair | Bus::Clock | Bus::Slow | Bus::Unknown
        )
    }

    /// Whether its tracks need care because of how fast it is.
    pub fn is_fast(self) -> bool {
        self.needs().edge <= 1500.0
    }
}
