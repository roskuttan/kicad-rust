//! What a simulation needs to know of a chip, picked out of the figures in its data sheet. Each
//! value has a key, and a key is only given where the sheet leaves no doubt.

use crate::electrical::{Figure, Kind, Unit, Value, unit, value};
use crate::page::{Page, Word};
use std::collections::BTreeMap;

/// A value, at one point if the sheet gives it for several.
#[derive(Clone, PartialEq, Debug)]
pub struct Fact {
    pub min: Option<f64>,
    pub typical: Option<f64>,
    pub max: Option<f64>,
    /// What it is given for: `a` the current of the load, `v` the supply, `t` the temperature, `f` a
    /// frequency, `r` the resistor that sets it.
    pub at: Vec<(&'static str, f64)>,
    pub page: usize,
    /// The heading, the name and the symbol of its row.
    who: String,
}

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Facts {
    /// What kind of chip it is.
    pub way: Option<&'static str>,
    pub all: BTreeMap<&'static str, Vec<Fact>>,
    /// Keys that the sheet has, but with values that don't agree, and why.
    pub open: Vec<String>,
}

/// How a key is found.
struct Rule {
    key: &'static str,
    unit: Unit,
    /// One of these must be in the name or the symbol, all words of it.
    any: &'static [&'static str],
    /// None of these may be in the name, the symbol or the conditions.
    none: &'static [&'static str],
    /// Between these every real chip is.
    from: f64,
    to: f64,
    /// The condition that is told even if there is only one row.
    at: &'static str,
}

const OFF: &[&str] = &["SHUTDOWN", "SHDN", "OFF MODE", "STANDBY", "DISABLED", "SLEEP", "LEAKAGE"];

const RULES: &[Rule] = &[
    rule(
        "vin",
        Unit::Volt,
        &[
            "INPUT VOLTAGE RANGE",
            "SUPPLY VOLTAGE",
            "VIN VOLTAGE RANGE",
            "OPERATING INPUT VOLTAGE",
            "OPERATING VOLTAGE",
            "POWER SUPPLY VOLTAGE",
            "VIN SUPPLY",
            "SUPPLY RANGE",
            "SUPPLY VOLTAGE RANGE",
            "INPUT VOLTAGE VIN",
        ],
        &[
            "UVLO",
            "LOW",
            "HIGH",
            "THRESHOLD",
            "EN",
            "ENABLE",
            "LOGIC",
            "VIL",
            "VIH",
            "OFFSET",
            "HYSTERESIS",
            "BIAS",
            "COMMON",
            "DIFFERENTIAL",
            "LOCKOUT",
            "PULLUP",
            "GATE",
            "BOOT",
        ],
        0.8,
        700.0,
    ),
    rule(
        "vfb",
        Unit::Volt,
        &[
            "FB VOLTAGE",
            "FEEDBACK VOLTAGE",
            "FEEDBACK PIN",
            "REFERENCE VOLTAGE",
            "VFB",
            "VADJ",
            "FB REGULATION",
            "FEEDBACK REGULATION",
        ],
        &[
            "ACCURACY",
            "LEAKAGE",
            "UNDERVOLTAGE",
            "OVERVOLTAGE",
            "THRESHOLD",
            "LINE",
            "LOAD REGULATION",
            "HYSTERESIS",
            "FAULT",
            "RANGE",
            "REFIN",
            "EXTERNAL",
        ],
        0.2,
        3.0,
    ),
    load(
        "iout",
        Unit::Ampere,
        &[
            "OUTPUT CURRENT",
            "LOAD CURRENT",
            "CONTINUOUS OUTPUT CURRENT",
            "CURRENT FROM VIN TO VOUT",
            "CURRENT FROM IN TO OUT",
            "CURRENT FROM D TO S",
        ],
        &[
            "LIMIT",
            "LEAKAGE",
            "MONITOR",
            "SINK",
            "SOURCE",
            "SHORT",
            "PG",
            "PEAK",
            "VREF",
            "GATE",
            "REFERENCE",
            "HIGH",
            "LOW",
            "BIAS",
            "LDO",
            "VCC",
            "PVCC",
            "IPVCC",
            "VCC5V",
            "VDDP",
            "VDD",
        ],
        1e-3,
        200.0,
    ),
    load(
        "drop",
        Unit::Volt,
        &["DROPOUT VOLTAGE", "VDO", "DROPOUT"],
        &["VCC", "BIAS", "INTERNAL", "RECOVERY"],
        0.005,
        4.0,
    ),
    load(
        "iq",
        Unit::Ampere,
        &[
            "QUIESCENT CURRENT",
            "QUIESCENT SUPPLY CURRENT",
            "GROUND PIN CURRENT",
            "GROUND CURRENT",
            "SUPPLY CURRENT",
            "OPERATING CURRENT",
            "POWER SUPPLY CURRENT",
            "INPUT SUPPLY CURRENT",
        ],
        &[
            "SHUTDOWN",
            "SHDN",
            "OFF MODE",
            "STANDBY",
            "DISABLED",
            "SLEEP",
            "LEAKAGE",
            "VBIAS",
            "BIAS",
            "ISD",
            "ISHDN",
            "MAXIMUM",
            "MAX",
            "CAPABILITY",
            "LIMIT",
        ],
        1e-8,
        1.0,
    ),
    load(
        "iq_each",
        Unit::Ampere,
        &[
            "QUIESCENT CURRENT",
            "QUIESCENT SUPPLY CURRENT",
            "GROUND PIN CURRENT",
            "GROUND CURRENT",
            "SUPPLY CURRENT",
            "OPERATING CURRENT",
            "POWER SUPPLY CURRENT",
            "INPUT SUPPLY CURRENT",
        ],
        &[
            "SHUTDOWN",
            "SHDN",
            "OFF MODE",
            "STANDBY",
            "DISABLED",
            "SLEEP",
            "LEAKAGE",
            "VBIAS",
            "BIAS",
            "ISD",
            "ISHDN",
            "MAXIMUM",
            "MAX",
            "CAPABILITY",
            "LIMIT",
        ],
        1e-8,
        1.0,
    ),
    rule(
        "ioff",
        Unit::Ampere,
        &[
            "SHUTDOWN CURRENT",
            "SHUTDOWN SUPPLY CURRENT",
            "CURRENT IN SHUTDOWN",
            "OFF MODE SUPPLY CURRENT",
            "SHUTDOWN QUIESCENT CURRENT",
            "ISHDN",
            "STANDBY CURRENT",
            "DISABLED SUPPLY CURRENT",
        ],
        &["VBIAS", "BIAS"],
        1e-10,
        0.05,
    ),
    rule(
        "uvlo_up",
        Unit::Volt,
        &[
            "UVLO RISING",
            "UNDERVOLTAGE LOCKOUT RISING",
            "RISING UVLO",
            "POR RISING",
            "RISING POR",
            "LOCKOUT THRESHOLD RISING",
            "UVLO THRESHOLD RISING",
            "POR THRESHOLD RISING",
            "RISING VIN POR",
            "START THRESHOLD",
        ],
        &["HYSTERESIS", "BIAS", "EN", "ENABLE", "FALLING", "BOOT"],
        0.8,
        400.0,
    ),
    rule(
        "uvlo_down",
        Unit::Volt,
        &[
            "UVLO FALLING",
            "UNDERVOLTAGE LOCKOUT FALLING",
            "FALLING UVLO",
            "POR FALLING",
            "FALLING POR",
            "LOCKOUT THRESHOLD FALLING",
            "UVLO THRESHOLD FALLING",
            "POR THRESHOLD FALLING",
            "FALLING VIN POR",
            "STOP THRESHOLD",
        ],
        &["HYSTERESIS", "BIAS", "EN", "ENABLE", "RISING", "BOOT"],
        0.6,
        400.0,
    ),
    rule(
        "en_up",
        Unit::Volt,
        &[
            "EN RISING",
            "ENABLE RISING",
            "EN THRESHOLD RISING",
            "ENABLE THRESHOLD RISING",
            "EN VIH",
            "EN INPUT HIGH",
            "ENABLE INPUT HIGH",
            "EN LOGIC HIGH",
            "ENABLE LOGIC HIGH",
            "ENABLE HIGH",
            "EN HIGH",
            "ON VIH",
            "TURN ON THRESHOLD",
            "EN LOGIC INPUT HIGH",
        ],
        &["HYSTERESIS", "FALLING", "CURRENT", "SYNC"],
        0.2,
        6.0,
    ),
    rule(
        "en_down",
        Unit::Volt,
        &[
            "EN FALLING",
            "ENABLE FALLING",
            "EN THRESHOLD FALLING",
            "ENABLE THRESHOLD FALLING",
            "EN VIL",
            "EN INPUT LOW",
            "ENABLE INPUT LOW",
            "EN LOGIC LOW",
            "ENABLE LOGIC LOW",
            "ENABLE LOW",
            "EN LOW",
            "ON VIL",
            "TURN OFF THRESHOLD",
            "EN LOGIC INPUT LOW",
        ],
        &["HYSTERESIS", "RISING", "CURRENT", "SYNC"],
        0.1,
        6.0,
    ),
    rule(
        "vih",
        Unit::Volt,
        &[
            "INPUT HIGH VOLTAGE",
            "LOGIC INPUT HIGH",
            "VIH",
            "INPUT LOGIC HIGH",
            "HIGH LEVEL INPUT VOLTAGE",
            "LOGIC 1 INPUT",
            "INPUT HIGH LEVEL",
        ],
        &["EN", "ENABLE", "ON", "HYSTERESIS", "CURRENT"],
        0.2,
        20.0,
    ),
    rule(
        "vil",
        Unit::Volt,
        &[
            "INPUT LOW VOLTAGE",
            "LOGIC INPUT LOW",
            "VIL",
            "INPUT LOGIC LOW",
            "LOW LEVEL INPUT VOLTAGE",
            "LOGIC 0 INPUT",
            "INPUT LOW LEVEL",
        ],
        &["EN", "ENABLE", "ON", "HYSTERESIS", "CURRENT"],
        0.05,
        15.0,
    ),
    rule(
        "fsw",
        Unit::Hertz,
        &["SWITCHING FREQUENCY", "OSCILLATOR FREQUENCY", "FSW", "FOSC", "PWM FREQUENCY"],
        &["SYNC", "SYNCHRONIZATION", "RANGE", "FOLDBACK", "DITHER", "SPREAD", "ACCURACY"],
        2e4,
        1e7,
    ),
    rule(
        "duty_max",
        Unit::Part,
        &["MAXIMUM DUTY CYCLE", "MAX DUTY CYCLE", "MAXIMUM DUTY", "DUTY CYCLE MAXIMUM", "DMAX"],
        &["MINIMUM", "GATE"],
        0.3,
        1.0,
    ),
    rule(
        "ilim",
        Unit::Ampere,
        &[
            "PEAK CURRENT LIMIT",
            "OUTPUT CURRENT LIMIT",
            "INTERNAL CURRENT LIMIT",
            "CURRENT LIMIT",
            "OUTPUT SHORT CIRCUIT CURRENT",
            "SHORT CIRCUIT CURRENT",
            "OVERCURRENT THRESHOLD",
            "OVERCURRENT LIMIT",
        ],
        &[
            "NEGATIVE", "PFM", "SKIP", "SKIPPING", "REVERSE", "SOURCE", "SINK", "LOW", "FOLDBACK",
            "VCC", "LDO", "SOFT", "WARNING", "BIAS", "SECOND", "ZERO",
        ],
        1e-3,
        300.0,
    ),
    load(
        "ron_high",
        Unit::Ohm,
        &[
            "HIGH SIDE",
            "UPPER MOSFET",
            "UPPER FET",
            "UPPER SWITCH",
            "P CHANNEL MOSFET",
            "P CHANNEL ON",
            "PMOS",
            "HIGH SIDE SWITCH",
        ],
        &["DRIVER", "GATE", "UGATE", "LGATE", "SOURCING", "SINKING", "LOW", "LOWER"],
        1e-3,
        5.0,
    ),
    load(
        "ron_low",
        Unit::Ohm,
        &[
            "LOW SIDE",
            "LOWER MOSFET",
            "LOWER FET",
            "LOWER SWITCH",
            "N CHANNEL MOSFET",
            "N CHANNEL ON",
            "NMOS",
            "LOW SIDE SWITCH",
        ],
        &["DRIVER", "GATE", "UGATE", "LGATE", "SOURCING", "SINKING", "HIGH", "UPPER"],
        1e-3,
        5.0,
    ),
    load(
        "ron",
        Unit::Ohm,
        &["ON RESISTANCE", "RDSON", "RDS ON", "SWITCH RESISTANCE", "RON"],
        &[
            "HIGH SIDE",
            "LOW SIDE",
            "UPPER",
            "LOWER",
            "CHANNEL MOSFET",
            "MATCH",
            "MATCHING",
            "FLATNESS",
            "DRIVER",
            "GATE",
            "PULLDOWN",
            "PG",
            "UGATE",
            "LGATE",
            "DISCHARGE",
            "BETWEEN",
        ],
        5e-4,
        5e3,
    ),
    rule(
        "start",
        Unit::Second,
        &[
            "SOFT START TIME",
            "START UP TIME",
            "SOFT START RAMP TIME",
            "SOFTSTART TIME",
            "INTERNAL SOFT START",
            "TOTAL TURN ON TIME",
            "STARTUP TIME",
            "SOFT START INTERVAL",
            "SOFT START PERIOD",
            "ENABLE TIME",
        ],
        &["CYCLE", "RECOVERY", "HICCUP", "FAULT"],
        1e-6,
        1.0,
    ),
    Rule {
        at: "f",
        ..rule(
            "psrr",
            Unit::Decibel,
            &["PSRR", "RIPPLE REJECTION", "SUPPLY REJECTION RATIO", "REJECTION RATIO POWER SUPPLY"],
            &["BIAS", "COMMON", "CMRR"],
            10.0,
            160.0,
        )
    },
    rule(
        "tsd",
        Unit::Celsius,
        &[
            "THERMAL SHUTDOWN",
            "OVER TEMPERATURE SHUTDOWN",
            "OVERTEMPERATURE SHUTDOWN",
            "THERMAL PROTECTION SHUTDOWN",
            "THERMAL SHUTOFF TURN ON",
        ],
        &[
            "HYSTERESIS",
            "RESTART",
            "FALLING",
            "RECOVERY",
            "RELEASE",
            "TURN OFF",
            "DEASSERT",
            "RESET",
            "WARNING",
        ],
        90.0,
        200.0,
    ),
    rule(
        "trip",
        Unit::Volt,
        &[
            "RESET THRESHOLD",
            "VOLTAGE TRIP POINT",
            "TRIP POINT",
            "THRESHOLD VOLTAGE VTH",
            "RESET TRIP",
        ],
        &["HYSTERESIS", "WATCHDOG", "MANUAL", "MR", "PFI", "BATTERY"],
        0.3,
        20.0,
    ),
    rule(
        "delay",
        Unit::Second,
        &[
            "RESET TIMEOUT",
            "RESET DELAY",
            "POR TIMEOUT",
            "RESET PULSE WIDTH",
            "POWER ON RESET TIMEOUT",
            "RESET TIME OUT",
            "TPOR",
        ],
        &["WATCHDOG", "MANUAL", "MR"],
        1e-6,
        10.0,
    ),
    rule(
        "gbw",
        Unit::Hertz,
        &["GAIN BANDWIDTH", "GBWP", "GBW", "UNITY GAIN BANDWIDTH"],
        &[],
        1e3,
        1e11,
    ),
    rule("slew", Unit::Slew, &["SLEW RATE"], &["FALLING", "NEGATIVE"], 1e2, 1e11),
    rule(
        "vos",
        Unit::Volt,
        &["OFFSET VOLTAGE", "VOS"],
        &["DRIFT", "MATCH", "TEMPERATURE COEFFICIENT", "CHANNEL"],
        0.0,
        0.1,
    ),
    rule(
        "ib",
        Unit::Ampere,
        &["INPUT BIAS CURRENT", "BIAS CURRENT INPUT"],
        &["OFFSET", "DRIFT", "MATCH"],
        0.0,
        1e-3,
    ),
    rule(
        "tplh",
        Unit::Second,
        &["PROPAGATION DELAY LOW TO HIGH", "TPLH", "DELAY LOW TO HIGH"],
        &["SKEW", "MATCH"],
        1e-11,
        1e-2,
    ),
    rule(
        "tphl",
        Unit::Second,
        &["PROPAGATION DELAY HIGH TO LOW", "TPHL", "DELAY HIGH TO LOW"],
        &["SKEW", "MATCH"],
        1e-11,
        1e-2,
    ),
];

const fn rule(
    key: &'static str,
    unit: Unit,
    any: &'static [&'static str],
    none: &'static [&'static str],
    from: f64,
    to: f64,
) -> Rule {
    Rule { key, unit, any, none, from, to, at: "" }
}

const fn load(
    key: &'static str,
    unit: Unit,
    any: &'static [&'static str],
    none: &'static [&'static str],
    from: f64,
    to: f64,
) -> Rule {
    Rule { at: "a", ..rule(key, unit, any, none, from, to) }
}

/// Words in capitals with one space around each: `VIN_UVLO (rising)` is ` VIN UVLO RISING `.
fn words(text: &str) -> String {
    // `VIN ↑` and `VUV+` say which way the voltage goes.
    let text = text.replace('↑', " RISING ").replace('↓', " FALLING ");
    let sign = |w: &str| match w.char_indices().last() {
        Some((i, '+')) if i > 1 => format!("{} RISING", &w[..i]),
        Some((i, '-' | '−' | '–')) if i > 1 => format!("{} FALLING", &w[..i]),
        _ => w.to_owned(),
    };
    let text = text.split_whitespace().map(sign).collect::<Vec<_>>().join(" ");
    let t: String = text
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '%' { c.to_ascii_uppercase() } else { ' ' })
        .collect();
    let mut out = String::from(" ");
    for w in t.split_whitespace() {
        out += w;
        out.push(' ');
    }
    out.replace(" R DS ON ", " RDSON ")
        .replace(" SOFTSTART ", " SOFT START ")
        .replace(" UNDER VOLTAGE ", " UNDERVOLTAGE ")
}

fn has(text: &str, what: &str) -> bool {
    text.contains(&format!(" {what} "))
}

/// What is said with names in conditions, by its letter.
const POINTS: [(&str, Unit, &[&str]); 5] = [
    (
        "a",
        Unit::Ampere,
        &["IOUT", "ILOAD", "IO", "ILDO", "LOAD", "IL", "IDS", "IPHASE", "ISW", "ILX", "IVOUT"],
    ),
    ("v", Unit::Volt, &["VIN", "VDD", "VCC", "VS", "VDDVIN", "VDDVD"]),
    ("t", Unit::Celsius, &["TA", "TJ", "TAMB"]),
    ("f", Unit::Hertz, &["F", "FREQUENCY", "FREQ", "FRIPPLE"]),
    ("r", Unit::Ohm, &["RSET", "RLIM", "RT", "RFS", "RILIM"]),
];

/// The points that a row is given for: `VDD = VIN = 5 V; TA = 25 °C; IDS = 0.1 A`, `@ 5.5 V, 100 mA`.
fn points(conditions: &str) -> Vec<(&'static str, f64)> {
    // A number with its unit at the start of a text.
    let read = |text: &str, want: Option<Unit>| {
        let b = text.trim().trim_start_matches('+').replace('−', "-");
        let end = b
            .char_indices()
            .find(|(i, c)| !(c.is_ascii_digit() || *c == '.' || *i == 0 && *c == '-'))
            .map_or(b.len(), |p| p.0);
        let of: String = b[end..].trim_start().replace("° C", "°C");
        // More than a unit is a range or a sum.
        let mut rest = of.split_whitespace();
        let (u, times) = unit(rest.next()?)?;
        let is_more = rest.next().is_some_and(|w| ["to", "-", "+", "~"].contains(&w));
        match value(&b[..end], None) {
            Value::Number(n) if !is_more && want.is_none_or(|w| w == u) => Some((u, n * times)),
            _ => None,
        }
    };
    let mut out: Vec<(&'static str, f64)> = Vec::new();
    let mut add = |letter, v| {
        if !out.iter().any(|o: &(&str, f64)| o.0 == letter) {
            out.push((letter, v));
        }
    };
    let text = conditions
        .replace("TA 25", "TA = 25")
        .replace("TA 85", "TA = 85")
        .replace("TA 70", "TA = 70");
    for (i, p) in text.split([',', ';', '@']).enumerate() {
        let Some((a, b)) = p.rsplit_once('=') else {
            // Without names, as they stand behind `@`.
            if text.trim_start().starts_with('@') && i > 0 {
                match read(p, None) {
                    Some((Unit::Volt, v)) if v > 0.0 => add("v", v),
                    Some((Unit::Ampere, v)) => add("a", v.abs()),
                    Some((Unit::Hertz, v)) => add("f", v),
                    Some((Unit::Celsius, v)) => add("t", v),
                    _ => {}
                }
            }
            continue;
        };
        let a: String =
            a.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_uppercase();
        for (letter, unit, names) in POINTS {
            if names.iter().any(|n| a.ends_with(n))
                && let Some((_, v)) = read(b, Some(unit)).filter(|r| letter != "v" || r.1 > 0.0)
            {
                add(letter, if letter == "a" { v.abs() } else { v });
            }
        }
        // `Resistor from the FS pin to GND = 340kΩ`
        if a.contains("RESISTOR")
            && let Some((_, v)) = read(b, Some(Unit::Ohm))
        {
            add("r", v);
        }
    }
    out.sort_by_key(|p| p.0);
    out
}

/// Leaves only the conditions that tell the rows apart, and the one that is always told. Nothing if
/// that doesn't tell them apart.
fn apart(mut found: Vec<Fact>, always: &str) -> Option<Vec<Fact>> {
    let letters: Vec<&'static str> = POINTS.iter().map(|p| p.0).collect();
    let of = |f: &Fact, l: &str| f.at.iter().find(|a| a.0 == l).map(|a| a.1);
    let varies: Vec<&str> = letters
        .into_iter()
        .filter(|l| *l == always || found.iter().any(|f| of(f, l) != of(&found[0], l)))
        .collect();
    for f in &mut found {
        f.at.retain(|a| varies.contains(&a.0));
    }
    let mut found = join(found);
    let is_mixed = |f: &Fact| {
        let given: Vec<f64> = [f.min, f.typical, f.max].into_iter().flatten().collect();
        !given.windows(2).all(|w| w[0] <= w[1])
    };
    // Rows with other names are about something else, however alike they are.
    if found.iter().any(is_mixed) || found.iter().any(|f| f.who != found[0].who) {
        return None;
    }
    for (i, a) in found.iter().enumerate() {
        if found[..i].iter().any(|b| a.at == b.at) {
            return None;
        }
    }
    // The usual point is the main one: 25 °C, and then 5 V.
    let far = |f: &Fact, l: &str, v: f64| of(f, l).map_or(0.0, |x| (x - v).abs());
    found.sort_by(|a, b| {
        // One without a condition is how it is if nobody sets it.
        b.at.is_empty()
            .cmp(&a.at.is_empty())
            .then(far(a, "t", 25.0).total_cmp(&far(b, "t", 25.0)))
            .then(far(a, "v", 5.0).total_cmp(&far(b, "v", 5.0)))
    });
    Some(found)
}

/// Every way a chip can work that a simulation tells apart, and the words in the title for it.
/// The first that fits is taken.
const WAYS: &[(&str, &[&str])] = &[
    ("buckboost", &["BUCK BOOST"]),
    ("charger", &["BATTERY CHARGER", "CHARGER"]),
    ("switch", &["LOAD SWITCH", "POWER SWITCH", "HOT SWAP"]),
    ("reset", &["SUPERVISOR", "SUPERVISORS", "RESET IC", "VOLTAGE MONITOR", "VOLTAGE DETECTOR"]),
    (
        "gate",
        &[
            "MOSFET DRIVER",
            "MOSFET DRIVERS",
            "FET DRIVER",
            "FET DRIVERS",
            "GATE DRIVER",
            "GATE DRIVERS",
        ],
    ),
    ("led", &["LED DRIVER", "LED DRIVERS"]),
    ("boost", &["BOOST REGULATOR", "BOOST CONVERTER", "STEP UP", "BOOST"]),
    ("buck", &["BUCK REGULATOR", "BUCK REGULATORS", "BUCK CONVERTER", "STEP DOWN", "BUCK"]),
    ("linear", &["LDO", "LDOS", "LINEAR REGULATOR", "LINEAR REGULATORS", "LOW DROPOUT"]),
    ("chargepump", &["CHARGE PUMP", "VOLTAGE CONVERTER"]),
    ("reference", &["VOLTAGE REFERENCE", "VOLTAGE REFERENCES", "REFERENCE"]),
    ("instrument", &["INSTRUMENTATION AMPLIFIER"]),
    ("currentsense", &["CURRENT SENSE AMPLIFIER"]),
    ("comparator", &["COMPARATOR", "COMPARATORS"]),
    ("opamp", &["OPERATIONAL AMPLIFIER", "OPERATIONAL AMPLIFIERS", "OP AMP", "OP AMPS"]),
    ("rs485", &["RS 485", "RS 422", "RS485"]),
    ("rs232", &["RS 232", "RS232"]),
    ("can", &["CAN TRANSCEIVER", "CAN TRANSCEIVERS"]),
    ("mux", &["ANALOG SWITCH", "ANALOG SWITCHES", "MULTIPLEXER", "MULTIPLEXERS", "SPDT", "SPST"]),
    ("optocoupler", &["PHOTOCOUPLER", "OPTOCOUPLER", "PHOTOCOUPLERS"]),
];

/// The keys that make sense for a kind of chip. In a charger, `offset voltage` is that of some
/// amplifier inside.
fn is_for(way: &str, key: &str) -> bool {
    const ALL: &[&str] = &["vin", "iq", "iq_each", "ioff", "tsd", "vih", "vil", "en_up", "en_down"];
    const AMP: &[&str] = &["psrr", "vos", "ib", "gbw", "slew", "iout", "ilim"];
    const LINE: &[&str] = &["ilim", "tplh", "tphl"];
    const POWER: &[&str] = &["iout", "vfb", "uvlo_up", "uvlo_down", "ilim", "start", "ron", "drop"];
    const POWER_CONTROL: &[&str] = &["vfb", "uvlo_up", "uvlo_down", "start"];
    const COIL: &[&str] = &["fsw", "ron_high", "ron_low", "duty_max"];
    let more: &[&[&str]] = match way {
        "opamp" | "instrument" | "currentsense" => &[AMP],
        "comparator" => &[AMP, LINE],
        "optocoupler" | "gate" => &[LINE, &["uvlo_up", "uvlo_down", "iout"]],
        "rs485" | "rs232" | "can" => &[LINE],
        "mux" => &[&["ron", "tplh", "tphl"]],
        "charger" => &[&["uvlo_up", "uvlo_down", "fsw", "ilim"]],
        "reset" => &[&["trip", "delay"]],
        "linear" => &[POWER, &["psrr"]],
        "switch" => &[POWER, &["slew"]],
        "reference" => &[&["iout", "drop", "psrr"]],
        "buckcontrol" | "boostcontrol" | "buckboostcontrol" => &[POWER_CONTROL, COIL],
        _ => &[POWER, COIL],
    };
    ALL.contains(&key) || more.iter().any(|m| m.contains(&key))
}

/// What kind of chip a title or a heading of a maker's list names.
pub fn way(text: &str) -> Option<&'static str> {
    let t = words(text);
    let way = WAYS.iter().find(|(_, all)| all.iter().any(|w| has(&t, w))).map(|w| w.0)?;
    // Without the transistors, which stand beside it.
    let is_control = has(&t, "CONTROLLER") || has(&t, "CONTROLLERS");
    Some(match way {
        "buck" if is_control => "buckcontrol",
        "boost" if is_control => "boostcontrol",
        "buckboost" if is_control => "buckboostcontrol",
        _ => way,
    })
}

/// Which sheet it is: the maker, its number and its date, as far as they are found.
pub fn sheet(pages: &[Page]) -> String {
    let mut out: Vec<String> = Vec::new();
    let all = || pages.iter().take(3).chain(pages.last()).flat_map(|p| &p.words);
    if pages.iter().flat_map(|p| &p.words).any(|w| w.text.to_uppercase().contains("RENESAS")) {
        out.push("Renesas".to_owned());
    }
    let is_number = |w: &str| {
        let digits = w.chars().filter(char::is_ascii_digit).count();
        let is_clean = w.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit());
        is_clean
            && (w.starts_with("FN") && w.len() == digits + 2 && (3..=5).contains(&digits)
                || w.starts_with('R') && w.len() == 15 && w[3..5] == *"DS" && digits > 6
                || w.starts_with("REJ") && digits > 6)
    };
    out.extend(all().map(|w| w.text.as_str()).find(|w| is_number(w)).map(str::to_owned));
    // `AA20241223A5` at the foot of each page of 3PEAK, with the day it was written.
    let is_peak = |w: &&str| {
        w.len() == 12
            && w[..2].bytes().all(|b| b.is_ascii_uppercase())
            && w.get(2..10).is_some_and(|d| d.bytes().all(|b| b.is_ascii_digit()))
    };
    if pages.iter().any(crate::sgmicro::is_mine) {
        out.push(crate::sgmicro::sheet(pages));
        return out.join(" ");
    }
    let is_foot = |w: &Word| w.text.to_lowercase().contains("3peak");
    if pages.iter().flat_map(|p| &p.words).any(is_foot) {
        out.push("3PEAK".to_owned());
        out.extend(all().map(|w| w.text.as_str()).find(is_peak).map(str::to_owned));
        return out.join(" ");
    }
    const MONTHS: [&str; 12] =
        ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let words: Vec<&str> = all().map(|w| w.text.as_str()).collect();
    // `Aug 21, 2020`, `Aug 21,` and `2020`, or `Aug.21.20`.
    let year = words.windows(3).find_map(|w| {
        let text = w.join(" ").replace(['.', ','], " ");
        let parts: Vec<&str> = text.split_whitespace().take(3).collect();
        let is_month = MONTHS.iter().any(|m| parts.first().is_some_and(|p| p.starts_with(m)));
        let year = parts.get(2)?;
        let is_year = year.len() == 4 && year.starts_with("20") && year.parse::<u32>().is_ok();
        (is_month && is_year).then(|| (*year).to_owned())
    });
    out.extend(year);
    out.join(" ")
}

/// The title: what stands below the name of the chip at the top of the first page.
pub fn title(pages: &[Page], names: &[String]) -> String {
    let Some(page) = pages.first() else { return String::new() };
    let is_name = |w: &&Word| {
        w.turns == 0
            && w.size > 10.5
            && w.base < 0.3 * page.size.1
            && names.iter().any(|n| w.text.contains(n))
    };
    let Some(name) = page.words.iter().find(is_name) else { return String::new() };
    // SG Micro has long titles in letters as large as the name.
    let is_mine = crate::sgmicro::is_mine(page);
    let (least, far) = if is_mine { (name.size - 0.5, 90.0) } else { (9.4, 36.0) };
    let mut near: Vec<&Word> = page
        .words
        .iter()
        .filter(|w| {
            w.turns == 0 && w.size > least && (name.base - 2.0..name.base + far).contains(&w.base)
        })
        .collect();
    near.sort_by(|a, b| a.base.round().total_cmp(&b.base.round()).then(a.from.total_cmp(&b.from)));
    near.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ")
}

/// Whether the row is for another chip of the sheet than this one.
fn is_of_other(f: &Figure, part: &str, others: &[String]) -> bool {
    let t = format!("{} {} {} {}", f.group, f.name, f.symbol, f.conditions).to_uppercase();
    let named: Vec<&String> =
        others.iter().filter(|o| o.len() > 4 && t.contains(o.as_str())).collect();
    !named.is_empty() && !named.iter().any(|n| part.to_uppercase().starts_with(n.as_str()))
}

/// The facts for one part of a kind. `others` are the names of all chips in the sheet.
pub fn facts(figures: &[Figure], way: &'static str, part: &str, others: &[String]) -> Facts {
    let mut out = Facts { way: Some(way), ..Facts::default() };
    for r in RULES.iter().filter(|r| is_for(way, r.key)) {
        let mut found: Vec<Fact> = Vec::new();
        let mut is_short: Vec<bool> = Vec::new();
        for f in figures {
            if f.unit != r.unit || f.kind == Kind::Absolute || is_of_other(f, part, others) {
                continue;
            }
            let main = words(&format!("{} {}", f.name, f.symbol));
            // `Threshold` below the heading `Enable pin`, with `Rising edge` as its condition.
            let all = words(&format!("{} {} {} {}", f.group, f.name, f.symbol, f.conditions));
            let joined = words(&format!("{} {} {}", f.name, f.symbol, f.conditions));
            let grouped = words(&format!("{} {}", f.group, f.name));
            let place = words(&format!("{} {} {}", f.group, f.name, f.symbol));
            let is_it = r.any.iter().any(|w| {
                let parts: Vec<&str> = w.split(' ').collect();
                has(&main, w) || !w.starts_with("EN") && has(&joined, w) || has(&grouped, w)
                    // Two words that say it, wherever they stand.
                    || parts.len() > 1
                        && matches!(r.key, "uvlo_up" | "uvlo_down" | "en_up" | "en_down")
                        && parts.iter().all(|p| has(&all, p))
                        // The chip being on is only a condition of other rows.
                        && ["EN", "ENABLE", "UVLO", "UNDERVOLTAGE", "POR", "ON"]
                            .iter()
                            .any(|p| parts.contains(p) && has(&place, p))
            });
            let is_not = r.none.iter().any(|w| has(&main, w))
                || r.none.iter().any(|w| OFF.contains(w) && has(&joined, w))
                || ["LDO", "VCC", "VDD LDO", "BIAS"]
                    .iter()
                    .any(|w| r.none.contains(w) && has(&place, w));
            // A chip with two amplifiers takes twice as much as one of them.
            let is_each = [
                "PER AMPLIFIER",
                "PER CHANNEL",
                "PER AMP",
                "PER COMPARATOR",
                "EACH AMPLIFIER",
                "EACH CHANNEL",
                "PER DRIVER",
                "CURRENT AMPLIFIER",
                "CURRENT AMP",
                "CURRENT CHANNEL",
                "CURRENT COMPARATOR",
            ]
            .iter()
            .any(|w| has(&all, w));
            if !is_it || is_not || r.key == "iq" && is_each || r.key == "iq_each" && !is_each {
                continue;
            }
            let values = [f.min, f.typical, f.max];
            let is_real = values.iter().flatten().all(|v| (r.from..=r.to).contains(&v.abs()));
            let given: Vec<f64> = values.iter().flatten().copied().collect();
            // Most are never below nothing: `-7.5` is the current out of the lower supply.
            let is_signed = ["vos", "ib", "iout", "ilim", "vil", "psrr"].contains(&r.key);
            let is_real = is_real && (is_signed || given.iter().all(|v| *v >= 0.0));
            if !is_real || !given.windows(2).all(|w| w[0] <= w[1]) {
                continue;
            }
            let at =
                points(&format!("{} {}", f.conditions, f.name.split_once('@').map_or("", |n| n.1)));
            is_short.push(has(&main, "SHORT"));
            found.push(Fact {
                min: f.min,
                typical: f.typical,
                max: f.max,
                at,
                page: f.page,
                // `RDSON ON Resistance @ TA 25°C`, `VDO1` and `VDO2` are one.
                who: words(&format!(
                    "{} {}",
                    f.group,
                    f.name.split('@').next().unwrap_or_default()
                )),
            });
        }
        // The limit in work comes before the one with the output on ground.
        if r.key == "ilim" && is_short.contains(&false) {
            let mut is_short = is_short.iter();
            found.retain(|_| is_short.next() == Some(&false));
        }
        if r.key == "vin" {
            // `±20 V` is for two supplies, or where it was measured.
            found.retain(|f| f.min.is_some_and(|v| v > 0.0) && f.max.is_some());
        }
        if found.is_empty() {
            continue;
        }
        let count = found.len();
        match apart(found, r.at) {
            Some(found) => drop(out.all.insert(r.key, found)),
            None => out.open.push(format!("{}: {count} values that differ", r.key)),
        }
    }
    let first = |k: &str| {
        let f = out.all.get(k)?.first()?;
        f.typical.or(f.max).or(f.min)
    };
    // The heading stands beside its columns: usual values look like the least ones, and the most of
    // a low input too.
    let is_least = |k: &str| {
        let all = out.all.get(k).map_or(&[][..], Vec::as_slice);
        !all.is_empty()
            && all.iter().all(|f| f.min.is_some() && f.typical.is_none() && f.max.is_none())
    };
    if is_least("vil") || ["gbw", "slew", "ib"].iter().filter(|k| is_least(k)).count() > 1 {
        out.all.clear();
        out.open.push("the values are beside their columns".to_owned());
        return out;
    }
    // What can't be together shows that a row was taken for another.
    let mut wrong: Vec<&'static str> = Vec::new();
    for (low, high) in
        [("en_down", "en_up"), ("uvlo_down", "uvlo_up"), ("vil", "vih"), ("ioff", "iq")]
    {
        if let (Some(a), Some(b)) = (first(low), first(high))
            && a > b
        {
            wrong.extend([low, high]);
        }
    }
    for k in wrong {
        out.all.remove(k);
        out.open.push(format!("{k}: doesn't fit the other values"));
    }
    out
}

/// Rows with the same typical value are one: the second gives the limits over all temperatures.
fn join(found: Vec<Fact>) -> Vec<Fact> {
    let mut out: Vec<Fact> = Vec::new();
    for f in found {
        let same = out.iter_mut().find(|o| {
            o.at == f.at
                && (o.who == f.who
                    && (o.typical == f.typical || o.typical.is_none() || f.typical.is_none())
                    || (o.min, o.typical, o.max) == (f.min, f.typical, f.max))
        });
        let Some(o) = same else {
            out.push(f);
            continue;
        };
        let pick = |a: Option<f64>, b: Option<f64>, how: fn(f64, f64) -> f64| match (a, b) {
            (Some(a), Some(b)) => Some(how(a, b)),
            (a, b) => a.or(b),
        };
        o.min = pick(o.min, f.min, f64::min);
        o.max = pick(o.max, f.max, f64::max);
        o.typical = o.typical.or(f.typical);
    }
    out
}

impl Facts {
    /// One line: `NAME way=linear drop=-~0.13~0.212@1#5`, with the page at the end.
    pub fn line(&self, name: &str) -> String {
        let show = |v: Option<f64>| v.map_or("-".to_owned(), short);
        let mut out = name.to_owned();
        if let Some(w) = self.way {
            out += &format!(" way={w}");
        }
        for (key, all) in &self.all {
            let one = |f: &Fact| {
                let at: String =
                    f.at.iter()
                        .map(|(name, v)| match *name {
                            "a" => format!("@{}", short(*v)),
                            name => format!("@{name}={}", short(*v)),
                        })
                        .collect();
                format!("{}~{}~{}{at}", show(f.min), show(f.typical), show(f.max))
            };
            let page = all[0].page;
            out += &format!(" {key}={}#{page}", all.iter().map(one).collect::<Vec<_>>().join(";"));
        }
        out
    }
}

/// With five digits, and none too many.
fn short(v: f64) -> String {
    if v == 0.0 {
        return "0".to_owned();
    }
    let places = 4 - v.abs().log10().floor() as i32;
    let v = if (-300..300).contains(&places) { format!("{v:.4e}").parse().unwrap_or(v) } else { v };
    if (1e-3..1e5).contains(&v.abs()) { format!("{v}") } else { format!("{v:e}") }
}

/// The line of each part whose kind the title tells, without its name in front.
pub fn lines(pages: &[Page], names: &[String]) -> BTreeMap<String, String> {
    let Some(way) = way(&title(pages, names)) else { return BTreeMap::new() };
    let figures = crate::electrical::figures(pages);
    let sheet = Some(sheet(pages).replace(' ', "_")).filter(|s| !s.is_empty());
    let sheet = sheet.map_or(String::new(), |s| format!("sheet={s}"));
    let line = |name: &String| {
        let all = facts(&figures, way, name, names);
        let text = format!("{sheet}{}", all.line(""));
        (!all.all.is_empty()).then(|| (name.clone(), text.trim().to_owned()))
    };
    names.iter().filter_map(line).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(name: &str, conditions: &str, values: [Option<f64>; 3], unit: Unit) -> Figure {
        let [min, typical, max] = values;
        Figure {
            kind: Kind::Measured,
            group: String::new(),
            name: name.to_owned(),
            symbol: String::new(),
            conditions: conditions.to_owned(),
            min,
            typical,
            max,
            unit,
            page: 4,
        }
    }

    #[test]
    fn rows_become_points() {
        let rows = [
            row(
                "Dropout Voltage",
                "ILOAD = 1A, VOUT = 2.5V",
                [None, Some(0.13), Some(0.212)],
                Unit::Volt,
            ),
            row("Dropout Voltage", "ILOAD = 300mA", [None, Some(0.05), None], Unit::Volt),
            row("UVLO Threshold", "VIN ↑", [None, Some(2.4), None], Unit::Volt),
            row("UVLO Threshold", "VIN ↓", [None, Some(2.2), None], Unit::Volt),
            row("Supply Voltage", "", [Some(-20.0), None, Some(20.0)], Unit::Volt),
        ];
        let all = facts(&rows, "linear", "ACME80", &[]);
        assert_eq!(
            all.line("ACME80"),
            "ACME80 way=linear drop=-~0.13~0.212@1;-~0.05~-@0.3#4 uvlo_down=-~2.2~-#4 uvlo_up=-~2.4~-#4"
        );
    }

    #[test]
    fn what_differs_without_a_reason_stays_out() {
        let current =
            |text: &str, v| row("Supply Current", text, [None, Some(v), None], Unit::Ampere);
        let two = [current("one output on", 0.001), current("both outputs on", 0.002)];
        let all = facts(&two, "linear", "ACME80", &[]);
        assert!(all.all.is_empty() && all.open.len() == 1);
        // A row for another chip of the sheet doesn't count.
        let two = [current("ACME80", 0.001), current("ACME81", 0.002)];
        let all = facts(&two, "linear", "ACME80", &["ACME80".to_owned(), "ACME81".to_owned()]);
        assert_eq!(all.line("X"), "X way=linear iq=-~0.001~-#4");
    }

    #[test]
    fn a_title_tells_the_kind() {
        assert_eq!(way("High Performance 1A LDO"), Some("linear"));
        assert_eq!(way("Synchronous Buck-Boost Controller"), Some("buckboostcontrol"));
        assert_eq!(way("Dual 4-Input NAND Gate"), None);
    }
}
