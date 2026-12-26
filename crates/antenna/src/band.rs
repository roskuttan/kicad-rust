//! The frequencies that radios are allowed to use.

/// From the lowest to the highest frequency, in hertz.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Band {
    pub name: &'static str,
    pub from: f64,
    pub to: f64,
}

const fn band(name: &'static str, from: f64, to: f64) -> Band {
    Band { name, from: from * 1e6, to: to * 1e6 }
}

/// Wi-Fi, Bluetooth, Zigbee and Thread all over the world.
pub const ISM_2400: Band = band("2.4 GHz", 2400.0, 2483.5);

/// What cards, tags and phones use close to each other.
pub const NFC: Band = band("NFC", 13.553, 13.567);

const BY_COIL: [&str; 10] = ["NFC", "RFID", "13.56", "PN532", "PN71", "RC522", "NT3H", "NTAG", "ST25", "M24LR"];

/// By words in the names of nets, chips and antennas. The first that fits counts.
const BY_WORD: [(&[&str], Band); 7] = [
    (&["433"], band("433 MHz", 433.05, 434.79)),
    (&["868", "915", "LORA", "SX126", "SX127", "RFM9", "SX130", "CC1101", "CC1310", "CC1312"],
        band("868 and 915 MHz", 863.0, 928.0)),
    (&["GPS", "GNSS", "GLONASS", "GALILEO", "BEIDOU"], band("GPS and GLONASS", 1559.0, 1610.0)),
    (&["UWB", "DW1000", "DW3000", "DWM"], band("UWB channel 5", 6240.0, 6739.0)),
    (&["5GHZ", "5.8", "5G8"], band("5 GHz", 5150.0, 5850.0)),
    (&BY_COIL, NFC),
    (&["2.4", "2G4", "WIFI", "WI-FI", "BLE", "BLUETOOTH", "ESP32", "ESP8", "NRF5", "NRF2"], ISM_2400),
];

impl Band {
    pub fn middle(&self) -> f64 {
        (self.from * self.to).sqrt()
    }

    /// All that are known, from the lowest to the highest frequency.
    pub fn all() -> Vec<Band> {
        let mut all: Vec<Band> = BY_WORD.iter().map(|b| b.1).collect();
        all.sort_by(|a, b| a.from.total_cmp(&b.from));
        all
    }

    pub fn of(names: &[&str]) -> Option<Band> {
        let names: Vec<String> = names.iter().map(|n| n.to_uppercase()).collect();
        let fits = |words: &[&str]| words.iter().any(|w| names.iter().any(|n| n.contains(w)));
        BY_WORD.iter().find(|(words, _)| fits(words)).map(|b| b.1)
    }

    /// The same for a coil. Its chip may have another radio too, whose name says nothing about the coil.
    pub(crate) fn of_coil(names: &[&str]) -> Option<Band> {
        let is_there = |n: &&str| BY_COIL.iter().any(|w| n.to_uppercase().contains(w));
        names.iter().any(is_there).then_some(NFC)
    }
}
