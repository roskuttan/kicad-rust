//! From an order number to its data sheet. Most makers don't let programs fetch their data sheets,
//! but everyone may read them. So a person opens the page and saves the PDF as always, and the
//! program sees that it has come.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// How the order numbers of makers begin, where nobody else has the same, and where they are.
const MAKERS: [(&str, &str); 22] = [
    ("STM32 STM8 STM6 STSPIN VL53 LSM6 LIS2 LIS3 L78 L99 VN5 VN7", "st.com"),
    (
        "TPS TLV SN74 SN65 SN75 MSP430 MSPM0 DRV8 BQ2 BQ7 CC13 CC25 CC26 UCC INA2 OPA ADS1 TCA9 TMS320 LMR LMZ TXB TXS",
        "ti.com",
    ),
    (
        "PIC1 PIC2 PIC3 DSPIC ATMEGA ATTINY ATSAM ATXMEGA AT24C AT25 MCP2 MCP3 MCP4 MCP6 MCP7 MCP9 KSZ LAN8 LAN9 USB2 USB5",
        "microchip.com",
    ),
    ("ADXL ADUM ADUC ADAU ADF4 ADG AD5 AD7 AD8 AD9 LTC LTM MAX", "analog.com"),
    ("ESP32 ESP8266", "espressif.com"),
    ("NRF5 NRF7 NRF9 NPM1", "nordicsemi.com"),
    ("RP2040 RP2350", "raspberrypi.com"),
    ("GD32 GD25", "gigadevice.com"),
    ("CH32 CH34 CH9", "wch-ic.com"),
    ("NCP NCV FDMS FUSB NTMFS CAT24", "onsemi.com"),
    ("ISL RAA2 RAJ R5F R7F DA14 DA9 HIP EL5 EL7", "renesas.com"),
    ("LPC MIMXRT S32K TJA PCA9 PCF8 MK2 MK6 FXOS", "nxp.com"),
    ("TLE BTS IPD IPB BSC0 IR21 IRS2 CY7C CY8C CYW XMC", "infineon.com"),
    ("EFM32 EFR32 EFM8 CP210 SI53 SI70 SI44", "silabs.com"),
    ("FT23 FT22 FT42 FT60", "ftdichip.com"),
    ("W25Q W25N W97", "winbond.com"),
    ("MP1 MP2 MP4 MP5 MP8 MPQ MPM", "monolithicpower.com"),
    ("BME BMP3 BMP5 BMI BMM BNO", "bosch-sensortec.com"),
    ("SHT3 SHT4 SCD4 SGP4 SPS3", "sensirion.com"),
    ("ACS7 A498 A495 A131", "allegromicro.com"),
    ("ICE40 LCMXO LFE5 LIFCL", "latticesemi.com"),
    ("XC6S XC7 XCZU XCKU", "amd.com"),
];

/// Whether one asks for a certain part, such as `TPS54331DR`, and not for `opamp` or `100nF`.
pub fn is_order(text: &str) -> bool {
    let text = text.trim();
    let count = |is: fn(&char) -> bool| text.chars().filter(is).count();
    (5..40).contains(&text.len())
        && text.is_ascii()
        && text.chars().all(|c| c.is_ascii_alphanumeric() || "-/+.#".contains(c))
        && count(char::is_ascii_digit) > 1
        && count(char::is_ascii_alphabetic) > 0
        // `0.1uF` and `100nF` are values.
        && !(text.starts_with(|c: char| c.is_ascii_digit())
            && ["F", "H", "Hz", "V", "A", "ohm", "k", "M"].iter().any(|u| text.ends_with(u)))
}

/// Where the maker of a part is, if its name tells that for sure.
pub fn maker(order: &str) -> Option<&'static str> {
    let order = order.trim().to_ascii_uppercase();
    let begins = |all: &str| all.split(' ').filter(|p| order.starts_with(p)).map(str::len).max();
    let found = MAKERS.iter().filter_map(|(all, site)| Some((begins(all)?, *site)));
    found.max_by_key(|f| f.0).map(|f| f.1)
}

/// The page to open for the data sheet of a part: a search among PDFs, at the maker if one knows it.
pub fn page(order: &str) -> String {
    let mut query = String::new();
    for b in order.trim().bytes() {
        match b {
            b if b.is_ascii_alphanumeric() || b == b'-' || b == b'.' => query.push(b as char),
            b => query += &format!("%{b:02X}"),
        }
    }
    let at = maker(order).map_or(String::new(), |m| format!("+site%3A{m}"));
    format!("https://duckduckgo.com/?q={query}+datasheet+filetype%3Apdf{at}")
}

/// Whether a part of a data sheet is meant by an order number: `TPS54331` by `TPS54331DR`.
pub fn is_for(part: &str, order: &str) -> bool {
    let plain = |t: &str| -> String {
        t.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_uppercase()).collect()
    };
    let (part, order) = (plain(part), plain(order));
    if part.len() < 4 || order.len() < 4 {
        return false;
    }
    if order.starts_with(&part) || part.starts_with(&order) {
        return true;
    }
    // Names such as `STM32F103xB` leave places open.
    let digits = part.bytes().filter(u8::is_ascii_digit).count();
    let mut same = part.bytes().zip(order.bytes());
    digits > 2
        && part.contains('X')
        && order.len() >= part.len()
        && same.all(|(p, o)| p == o || p == b'X')
}

/// Where the browser of this user saves files.
pub fn downloads() -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))?);
    let config = std::env::var_os("XDG_CONFIG_HOME").map_or(home.join(".config"), PathBuf::from);
    let named = std::fs::read_to_string(config.join("user-dirs.dirs")).ok();
    let named = named.and_then(|text| folder_in(&text, &home));
    named.or(Some(home.join("Downloads"))).filter(|f| f.is_dir())
}

/// The folder that a file `user-dirs.dirs` names, in the language of the user.
fn folder_in(text: &str, home: &Path) -> Option<PathBuf> {
    let line = text.lines().find_map(|l| l.trim().strip_prefix("XDG_DOWNLOAD_DIR="))?;
    let path = line.trim().trim_matches('"');
    Some(match path.strip_prefix("$HOME") {
        Some(rest) => home.join(rest.trim_start_matches('/')),
        None => PathBuf::from(path),
    })
}

/// A data sheet that a person is about to save.
#[derive(Clone, Debug)]
pub struct Awaited {
    pub order: String,
    pub folder: PathBuf,
    since: SystemTime,
    /// The sizes of new files at the last look: one that still grows isn't complete.
    sizes: HashMap<PathBuf, u64>,
}

impl Awaited {
    pub fn new(order: &str, folder: PathBuf) -> Awaited {
        let order = order.trim().to_owned();
        Awaited { order, folder, since: SystemTime::now(), sizes: HashMap::new() }
    }

    /// The PDFs that have come since the last look. Each is given once.
    pub fn look(&mut self) -> Vec<PathBuf> {
        let Ok(all) = std::fs::read_dir(&self.folder) else { return Vec::new() };
        let mut out = Vec::new();
        for file in all.flatten().map(|f| f.path()) {
            if !file.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")) {
                continue;
            }
            let Ok(about) = std::fs::metadata(&file) else { continue };
            // Browsers can keep the time of the server, so the time it was made counts too.
            let is_new =
                [about.modified(), about.created()].into_iter().flatten().any(|t| t >= self.since);
            if !is_new || about.len() == 0 {
                continue;
            }
            let last = self.sizes.insert(file.clone(), about.len());
            match last {
                Some(u64::MAX) => drop(self.sizes.insert(file, u64::MAX)),
                Some(size) if size == about.len() => {
                    self.sizes.insert(file.clone(), u64::MAX);
                    out.push(file);
                }
                _ => {}
            }
        }
        out.sort();
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn makers_are_known_by_the_longest_beginning() {
        assert_eq!(maker("tps54331dr"), Some("ti.com"));
        assert_eq!(maker("STM32F103C8T6"), Some("st.com"));
        assert_eq!(maker("MCP2515-I/SO"), Some("microchip.com"));
        assert_eq!(maker("LM358"), None);
        let page = page("MCP2515-I/SO");
        assert!(page.ends_with("?q=MCP2515-I%2FSO+datasheet+filetype%3Apdf+site%3Amicrochip.com"));
    }

    #[test]
    fn values_and_words_are_no_order_numbers() {
        for yes in ["TPS54331DR", "74HC595", "MCP2515-I/SO", "2N3904", "AO3400A"] {
            assert!(is_order(yes), "{yes}");
        }
        for no in ["opamp", "100nF", "4k7", "usb c", "10.5V", "R"] {
            assert!(!is_order(no), "{no}");
        }
    }

    #[test]
    fn parts_go_with_their_order_numbers() {
        assert!(is_for("TPS54331", "tps54331dr"));
        assert!(is_for("STM32F103xB", "STM32F103CBT6"));
        assert!(!is_for("STM32F103xB", "STM32F103C6T6"));
        assert!(is_for("ISL6560", "ISL6560CBZ-T"));
        assert!(!is_for("TPS54332", "TPS54331DR"));
        assert!(!is_for("VDD", "VDD33A"));
    }

    #[test]
    fn folders_have_names_in_the_language_of_the_user() {
        let text = "# x\nXDG_DOWNLOAD_DIR=\"$HOME/Téléchargements\"\n";
        assert_eq!(folder_in(text, Path::new("/h")), Some(PathBuf::from("/h/Téléchargements")));
        assert_eq!(folder_in("", Path::new("/h")), None);
    }

    #[test]
    fn a_file_is_taken_once_and_when_it_is_whole() {
        let folder = std::env::temp_dir().join(format!("ecad-sheet-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("old.pdf"), "%PDF").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(30));
        let mut wait = Awaited::new("TPS54331DR", folder.clone());
        std::thread::sleep(std::time::Duration::from_millis(30));
        std::fs::write(folder.join("tps54331.pdf"), "%PDF").unwrap();
        std::fs::write(folder.join("more.zip"), "PK").unwrap();
        assert!(wait.look().is_empty());
        std::fs::write(folder.join("tps54331.pdf"), "%PDF and more").unwrap();
        assert!(wait.look().is_empty());
        assert_eq!(wait.look(), [folder.join("tps54331.pdf")]);
        assert!(wait.look().is_empty());
        std::fs::remove_dir_all(folder).unwrap();
    }
}
