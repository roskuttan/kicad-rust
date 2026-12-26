//! The libraries that are part of the program.

use ecad_library::pack::{PackedLibrary, built_in, of_kicad};
use ecad_library::search::{Query, Searchable};
use ecad_library::{Libraries, LibraryError, Places, Scope};
use std::collections::{BTreeSet, HashMap};
use std::sync::OnceLock;

fn libraries() -> Libraries {
    Libraries::with(&Places { built_in: true, ..Places::default() })
}

#[test]
fn everything_is_there_without_kicad() {
    let l = libraries();
    assert!(l.warnings.is_empty());
    assert!(l.symbols.len() > 200 && l.footprints.len() > 150);
    assert!(l.symbols.iter().chain(&l.footprints).all(|l| l.scope == Scope::BuiltIn));
    let count = |l: &[PackedLibrary]| l.iter().map(|l| l.parts.len()).sum::<usize>();
    assert!(count(&built_in().symbols) > 22_000);
    assert!(count(&built_in().footprints) > 15_000);
}

#[test]
fn parts_come_out_whole() {
    let l = libraries();
    let s = l.symbol("Amplifier_Operational:LM358").unwrap();
    let symbol = s.doc.find(s.doc.root(), "symbol").unwrap();
    assert!(s.doc.find(symbol, "extends").is_none());
    assert_eq!(s.doc.find_all(symbol, "symbol").count(), 3);
    assert!(s.doc.find(s.doc.root(), "version").is_some());
    let library = l.symbols.iter().find(|l| l.name == "Amplifier_Operational").unwrap();
    // The quick way gives the same as reading the whole library.
    let all = library.read_symbols().unwrap();
    for (name, info) in library.symbol_infos().unwrap() {
        assert!(all.symbol(&name).unwrap().doc.same_tokens(&library.symbol(&name).unwrap().doc));
        assert_eq!(all.info(&name).unwrap(), info);
    }
    let f = l.footprint("Package_SO:SOIC-8_3.9x4.9mm_P1.27mm").unwrap();
    assert_eq!(f.doc.find_all(f.doc.root(), "pad").count(), 8);
    assert!(matches!(l.symbol("Device:Nope"), Err(LibraryError::NotFound { .. })));
    assert!(matches!(l.footprint("Package_SO:Nope"), Err(LibraryError::NotFound { .. })));
}

/// Most footprints that symbols ask for exist. The rest are mistakes in the libraries.
#[test]
fn symbols_have_their_footprints() {
    let pack = built_in();
    let wanted = pack.symbols.iter().flat_map(|l| &l.parts).map(|p| p.info.footprint.as_str());
    let has = |id: &str| {
        let (library, name) = id.split_once(':')?;
        pack.footprints.iter().find(|l| l.name == library)?.find(name)
    };
    let wanted: Vec<&str> = wanted.filter(|f| !f.is_empty()).collect();
    let missing: Vec<_> = wanted.iter().filter(|f| has(f).is_none()).collect();
    assert!(wanted.len() > 15_000);
    assert!(
        missing.len() * 200 < wanted.len(),
        "{} of {}: {missing:?}",
        missing.len(),
        wanted.len()
    );
}

fn searchable(list: &[PackedLibrary]) -> Vec<(String, Searchable)> {
    let parts = list.iter().flat_map(|l| l.parts.iter().map(move |p| (l, p)));
    let one = |(l, p): (&PackedLibrary, &ecad_library::pack::Packed)| {
        let id = format!("{}:{}", l.name, p.name);
        let text = Searchable::new(&id, &p.info);
        (id, text)
    };
    parts.map(one).collect()
}

fn find(all: &[(String, Searchable)], query: &str) -> Vec<String> {
    let run = |q: &Query| {
        let mut hits: Vec<(i32, &str)> =
            all.iter().filter_map(|(id, s)| Some((q.score(s)?, id.as_str()))).collect();
        hits.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(b.1)));
        hits.into_iter().take(5).map(|(_, id)| id.to_owned()).collect::<Vec<_>>()
    };
    let q = Query::new(query);
    let hits = run(&q);
    if hits.is_empty() { run(&q.loose()) } else { hits }
}

/// What was typed, and how the id of a part begins that has to be among the first five.
fn check(all: &[(String, Searchable)], wanted: &[(&str, &str)]) {
    let mut failed = Vec::new();
    for (query, id) in wanted {
        let hits = find(all, query);
        if !hits.iter().any(|h| h.starts_with(id)) {
            failed.push(format!("{query}: wanted {id}, got {hits:?}"));
        }
    }
    assert!(failed.is_empty(), "{} of {}\n{}", failed.len(), wanted.len(), failed.join("\n"));
}

#[test]
fn symbols_are_found_the_way_people_type() {
    static ALL: OnceLock<Vec<(String, Searchable)>> = OnceLock::new();
    let all = ALL.get_or_init(|| searchable(&built_in().symbols));
    check(
        all,
        &[
            ("resistor", "Device:R"),
            ("capacitor", "Device:C"),
            ("electrolytic capacitor", "Device:C_Polarized"),
            ("inductor", "Device:L"),
            ("led", "Device:LED"),
            ("crystal", "Device:Crystal"),
            ("xtal", "Device:Crystal"),
            ("fuse", "Device:Fuse"),
            ("potentiometer", "Device:R_Potentiometer"),
            ("button", "Switch:SW_Push"),
            ("lm358", "Amplifier_Operational:LM358"),
            ("LM358DR", "Amplifier_Operational:LM358"),
            ("lm-358", "Amplifier_Operational:LM358"),
            ("ne555", "Timer:NE555"),
            ("NE555DR", "Timer:NE555"),
            ("timer 555", "Timer:"),
            ("stm32f103c8", "MCU_ST_STM32F1:STM32F103C8Tx"),
            ("STM32F103C8T6", "MCU_ST_STM32F1:STM32F103C8Tx"),
            ("STM32H743ZIT6", "MCU_ST_STM32H7:STM32H743ZITx"),
            ("esp32-s3", "RF_Module:ESP32-S3-WROOM-1"),
            ("esp32s3 wroom", "RF_Module:ESP32-S3-WROOM-1"),
            ("rp2040", "MCU_RaspberryPi:RP2040"),
            ("rp2350", "MCU_RaspberryPi:RP2350"),
            ("atmega328p", "MCU_Microchip_ATmega:ATmega328P"),
            ("ATMEGA328P-AU", "MCU_Microchip_ATmega:ATmega328P-A"),
            ("atmega328p-pu", "MCU_Microchip_ATmega:ATmega328P-P"),
            ("ams1117", "Regulator_Linear:AMS1117"),
            ("ams1117 3.3", "Regulator_Linear:AMS1117-3.3"),
            ("lm7805", "Regulator_Linear:LM7805"),
            ("74hc595", "74xx:74HC595"),
            ("SN74HC595N", "74xx:74HC595"),
            ("bme280", "Sensor:BME280"),
            ("mpu6050", "Sensor_Motion:MPU-6050"),
            ("ch340g", "Interface_USB:CH340G"),
            ("ft232rl", "Interface_USB:FT232RL"),
            ("max485", "Interface_UART:MAX485"),
            ("mcp2515", "Interface_CAN_LIN:MCP2515"),
            ("usb c", "Connector:USB_C_"),
            ("usbc", "Connector:USB_C_"),
            ("usb-c receptacle", "Connector:USB_C_Receptacle"),
            ("2n3904", "Transistor_BJT:2N3904"),
            ("2n7002", "Transistor_FET:2N7002"),
            ("bss138", "Transistor_FET:BSS138"),
            ("irf540", "Transistor_FET:IRF540N"),
            ("1n4148", "Diode:1N4148"),
            ("1n4007", "Diode:1N4007"),
            ("bat54", "Diode:BAT54"),
            ("nmos", "Device:Q_NMOS"),
            ("w25q128", "Memory_Flash:W25Q128JV"),
            ("W25Q128JVSIQ", "Memory_Flash:W25Q128JV"),
            ("24lc256", "Memory_EEPROM:24LC256"),
            ("ds18b20", "Sensor_Temperature:DS18B20"),
            ("tp4056", "Battery_Management:TP4056"),
            ("drv8833", "Driver_Motor:DRV8833"),
            ("a4988", "Driver_Motor:Pololu_Breakout_A4988"),
            ("tps54302", "Regulator_Switching:TPS54302"),
            ("stm32f130c8", "MCU_ST_STM32F1:STM32F103C8Tx"),
            ("ina219", "Sensor_Energy:INA219"),
            ("uln2003", "Transistor_Array:ULN2003"),
            ("pc817", "Isolator:PC817"),
            ("arduino nano", "MCU_Module:Arduino_Nano"),
            ("raspberry pi pico", "MCU_Module:RaspberryPi_Pico"),
            ("gnd", "power:GND"),
            ("tl431", "Reference_Voltage:TL431"),
            ("resitor", "Device:R"),
            ("potentiomter", "Device:R_Potentiometer"),
            ("capactior", "Device:C"),
        ],
    );
}

#[test]
fn real_parts_come_before_models() {
    let all = searchable(&built_in().symbols);
    assert!(find(&all, "opamp")[0].starts_with("Amplifier_Operational:"));
    assert!(find(&all, "74hc00")[0].starts_with("74xx:"));
}

/// A part that no library has must not turn into another one.
#[test]
fn other_numbers_are_other_parts() {
    let all = searchable(&built_in().symbols);
    assert_eq!(find(&all, "tps54331"), [""; 0]);
}

#[test]
fn footprints_are_found_the_way_people_type() {
    let all = searchable(&built_in().footprints);
    check(
        &all,
        &[
            ("0603 resistor", "Resistor_SMD:R_0603_1608Metric"),
            ("r 0805", "Resistor_SMD:R_0805_2012Metric"),
            ("0402 capacitor", "Capacitor_SMD:C_0402_1005Metric"),
            ("led 0603", "LED_SMD:LED_0603_1608Metric"),
            ("soic8", "Package_SO:SOIC-8"),
            ("soic-8", "Package_SO:SOIC-8"),
            ("sot23", "Package_TO_SOT_SMD:SOT-23"),
            ("sot-23-5", "Package_TO_SOT_SMD:SOT-23-5"),
            ("sot223", "Package_TO_SOT_SMD:SOT-223"),
            ("to220", "Package_TO_SOT_THT:TO-220"),
            ("to92", "Package_TO_SOT_THT:TO-92"),
            ("lqfp48", "Package_QFP:LQFP-48"),
            ("lqfp-100 14x14", "Package_QFP:LQFP-100_14x14mm"),
            ("qfn32 5x5", "Package_DFN_QFN:QFN-32-1EP_5x5mm"),
            ("dip8", "Package_DIP:DIP-8_W7.62mm"),
            ("tssop20", "Package_SO:TSSOP-20"),
            ("usb c receptacle", "Connector_USB:USB_C_Receptacle"),
            ("pin header 1x04 2.54", "Connector_PinHeader_2.54mm:PinHeader_1x04_P2.54mm"),
            ("jst ph 2", "Connector_JST:JST_PH"),
            ("jst xh", "Connector_JST:JST_XH"),
            ("mounting hole m3", "MountingHole:MountingHole_3.2mm_M3"),
            ("18650", "Battery:BatteryHolder"),
            ("esp32 wroom", "RF_Module:ESP32"),
            ("sma edge", "Connector_Coaxial:SMA"),
            ("micro sd", "Connector_Card:microSD"),
        ],
    );
}

/// Our own parts have to be whole: a footprint that exists, a pad for each pin and a pin for each
/// pad, and a courtyard.
#[test]
fn parts_from_data_sheets_fit_together() {
    let all = built_in();
    let theirs = of_kicad();
    let own = &all.symbols[theirs.symbols.len()..];
    let packages = &all.footprints[theirs.footprints.len()..];
    assert!(own.iter().map(|l| l.parts.len()).sum::<usize>() > 1_000);
    // Numbers of the pins or pads, each once.
    let numbers = |text: &str, head: &str, key: &str| -> BTreeSet<String> {
        let one = |p: &str| {
            let at = p.find(key)? + key.len();
            Some(p[at..].split('"').next()?.to_owned())
        };
        text.split(head).skip(1).filter_map(one).filter(|n| !n.is_empty()).collect()
    };
    let mut pads = HashMap::new();
    for library in packages {
        for (part, text) in library.parts.iter().zip(all.texts(library).unwrap()) {
            assert!(text.contains("F.CrtYd"), "{} has no courtyard", part.name);
            pads.insert(format!("{}:{}", library.name, part.name), numbers(&text, "(pad ", "\""));
        }
    }
    for library in own {
        for (part, text) in library.parts.iter().zip(all.texts(library).unwrap()) {
            let pins = numbers(&text, "(pin ", "(number \"");
            let pads = pads.get(&part.info.footprint).unwrap_or_else(|| panic!("{}", part.name));
            assert_eq!(pins, *pads, "{} in {}", part.name, part.info.footprint);
        }
    }
}

/// Whoever types what stands on the bag gets the part in the package that is in the bag.
#[test]
fn order_numbers_find_their_part() {
    let pack = built_in();
    let mut all = Vec::new();
    for l in &pack.symbols {
        for p in &l.parts {
            let id = format!("{}:{}", l.name, p.name);
            all.push((Searchable::new(&id, &p.info), &p.name, &p.info.keywords, &l.name));
        }
    }
    let ours = all.iter().filter(|a| a.3.starts_with("Renesas_"));
    // Words of the group come first, order numbers after them.
    let is_order = |w: &&str| w.len() > 5 && w.bytes().filter(u8::is_ascii_digit).count() > 2;
    let orders = ours.filter_map(|a| Some((a, a.2.split_whitespace().rfind(is_order)?)));
    let (mut count, mut wrong) = (0, Vec::new());
    for (mine, order) in orders.step_by(5) {
        let query = Query::new(order);
        let best = all.iter().filter_map(|a| Some((query.score(&a.0)?, a)));
        let best = best.max_by_key(|b| b.0).unwrap().1;
        count += 1;
        // Several parts can have one order number: the maker's list doesn't tell all packages apart.
        if best.1 != mine.1 && !best.2.split_whitespace().any(|k| k == order) {
            wrong.push((order, mine.1, best.1));
        }
    }
    assert!(count > 100, "{count}");
    assert!(wrong.is_empty(), "{} of {count}: {wrong:?}", wrong.len());
}
