//! Turns the simulation fields of older versions of KiCad into those of today. Port of
//! `SIM_MODEL::MigrateSimModel`.

use crate::fields::{DEVICE, LIBRARY, NAME, PARAMS, PINS, SUBTYPE, quote};
use crate::kind::{Family, kinds};
use crate::model::Model;
use crate::value::{Notation, convert};
use ecad_schematic::Symbol;

const PRIMITIVE: &str = "Spice_Primitive";
const SEQUENCE: &str = "Spice_Node_Sequence";
const MODEL: &str = "Spice_Model";
const ENABLED: &str = "Spice_Netlist_Enabled";
const LIBRARY_FILE: &str = "Spice_Lib_File";

/// Whether a symbol has fields that are not as they are written today.
pub(crate) fn is_old(symbol: &Symbol) -> bool {
    symbol.fields.iter().any(|f| f.name.starts_with("Spice_") || f.name.starts_with("Sim_"))
        || symbol.field(PINS).is_some_and(is_list)
        || symbol.field(SUBTYPE).is_some_and(|text| {
            let text = text.to_uppercase();
            text == "POT" || text == "MUTUAL" || text.starts_with("RAND")
        })
}

/// Whether pins are listed only by the numbers in the model, as before KiCad 7.
fn is_list(pins: &str) -> bool {
    !pins.trim().is_empty() && !pins.contains('=')
}

pub(crate) fn set(symbol: &mut Symbol, name: &str, value: &str) {
    if let Some(field) = symbol.fields.iter_mut().find(|f| f.name == name) {
        value.clone_into(&mut field.value);
    } else if let Some(mut field) = symbol.fields.first().cloned() {
        // Nobody asks where it is on the page.
        name.clone_into(&mut field.name);
        value.clone_into(&mut field.value);
        symbol.fields.push(field);
    }
}

fn take(symbol: &mut Symbol, name: &str) -> Option<String> {
    let at = symbol.fields.iter().position(|f| f.name == name)?;
    Some(symbol.fields.remove(at).value)
}

/// `prefix` is the reference without its number, `numbers` are those of all pins in order.
/// `load` finds the model of a library if there is nothing wrong with it.
pub(crate) fn renew(
    symbol: &mut Symbol,
    prefix: &str,
    numbers: &[String],
    load: impl FnOnce(&str, &str) -> Option<Model>,
) {
    if [DEVICE, SUBTYPE, PINS, PARAMS].iter().any(|name| symbol.field(name).is_some()) {
        renew_new(symbol, prefix, numbers);
    } else if [PRIMITIVE, SEQUENCE, MODEL, ENABLED, LIBRARY_FILE]
        .iter()
        .any(|name| symbol.field(name).is_some())
    {
        renew_old(symbol, prefix, numbers, load);
    } else {
        rename(symbol, prefix, numbers);
    }
}

/// Changes what early versions of today's fields had in another way.
fn renew_new(symbol: &mut Symbol, prefix: &str, numbers: &[String]) {
    if let Some(list) = symbol.field(PINS).filter(|pins| is_list(pins)) {
        let pins = pins_of_list(list, prefix, numbers);
        set(symbol, PINS, &pins);
    }
    let subtype = symbol.field(SUBTYPE).unwrap_or("").to_uppercase();
    let change = |symbol: &mut Symbol, name: &str, by: &dyn Fn(&str) -> String| {
        if let Some(text) = symbol.field(name).map(by) {
            set(symbol, name, &text);
        }
    };
    if subtype == "POT" {
        change(symbol, PINS, &|pins| pins.replace("=+", "=r1").replace("=-", "=r0"));
    } else if subtype.starts_with("RAND") {
        set(symbol, SUBTYPE, &subtype.replace("NORMAL", "GAUSSIAN"));
        change(symbol, PARAMS, &|params| {
            let lower = params.to_lowercase();
            let new = lower.replace("min=0 ", "").replace("max=0 ", "").replace("dt=", "ts=");
            if new == lower { params.to_owned() } else { new }
        });
    } else if subtype == "MUTUAL" {
        take(symbol, SUBTYPE);
        set(symbol, DEVICE, "K");
    }
}

/// These fields had other names for some months before KiCad 7.
fn rename(symbol: &mut Symbol, prefix: &str, numbers: &[String]) {
    for (old, new) in [("Sim_Type", SUBTYPE), ("Sim_Device", DEVICE), ("Sim_Params", PARAMS)] {
        if let Some(value) = take(symbol, old) {
            set(symbol, new, &value);
        }
    }
    if let Some(list) = take(symbol, "Sim_Pins") {
        set(symbol, PINS, &pins_of_list(&list, prefix, numbers));
    }
}

fn pins_of_list(list: &str, prefix: &str, numbers: &[String]) -> String {
    let names: Vec<&str> = list.split_whitespace().collect();
    match (&names[..], numbers) {
        (["2", _], [a, b]) if prefix.starts_with(['R', 'L', 'C']) => format!("{a}=- {b}=+"),
        ([_, _], [a, b]) if prefix.starts_with(['R', 'L', 'C']) => format!("{a}=+ {b}=-"),
        _ => pairs(numbers.iter().zip(names)),
    }
}

fn pairs<A: std::fmt::Display, B: std::fmt::Display>(all: impl Iterator<Item = (A, B)>) -> String {
    all.map(|(number, name)| format!("{number}={name}")).collect::<Vec<_>>().join(" ")
}

/// Reads the fields that KiCad had up to version 6.
fn renew_old(
    symbol: &mut Symbol,
    prefix: &str,
    numbers: &[String],
    load: impl FnOnce(&str, &str) -> Option<Model>,
) {
    let trimmed = |text: Option<String>| text.unwrap_or_default().trim().to_owned();
    let device = trimmed(take(symbol, PRIMITIVE));
    let library = trimmed(take(symbol, LIBRARY_FILE));
    let own = take(symbol, MODEL);
    let from_value = own.is_none();
    let model = own.or_else(|| symbol.field("Value").map(str::to_owned)).unwrap_or_default();
    let model = without_meg(model.trim());
    let mut pins = take(symbol, SEQUENCE).map_or(String::new(), |sequence| {
        let words = sequence.split(['{', ':', ',', ';', ' ', '}']).filter(|w| !w.is_empty());
        pairs(words.map(|w| w.parse::<i64>().unwrap_or(1)).zip(1..))
    });
    let in_order = || pairs(numbers.iter().zip(1..));

    if !library.is_empty() {
        let (name, params) = model.split_once(' ').unwrap_or((&model, ""));
        let found = load(&library, name);
        if pins.is_empty() {
            pins = found.as_ref().map_or(String::new(), pin_text);
        }
        if pins.is_empty() {
            pins = in_order();
        }
        if found.is_some() {
            set(symbol, LIBRARY, &library);
            set(symbol, NAME, name);
            if !params.is_empty() {
                set(symbol, PARAMS, params);
            }
            if from_value {
                set(symbol, "Value", "${SIM.NAME}");
            }
            set(symbol, PINS, &pins);
            return;
        }
    } else if matches!(device.as_str(), "R" | "L" | "C" | "V" | "I")
        && prefix.starts_with(&device)
        && from_value
    {
        // The value says it all.
        if !pins.is_empty() {
            set(symbol, PINS, &pins);
        }
        return;
    } else if let Some((mut source, value)) = source(&device, &model) {
        set(symbol, DEVICE, &device);
        set(symbol, SUBTYPE, source.kind.subtype);
        if let Some(value) = value {
            set(symbol, "Value", &value);
        } else {
            let all = 0..source.parameters.len();
            let set_ones = all.filter(|&i| !source.own_value(i).is_empty());
            let params = set_ones.map(|i| (&source.parameters[i].name, quote(source.own_value(i))));
            set(symbol, PARAMS, &pairs(params));
            if from_value {
                set(symbol, "Value", "${SIM.PARAMS}");
            }
        }
        if pins.is_empty() {
            source.pair_pins(numbers);
            pins = pin_text(&source);
        }
        set(symbol, PINS, &pins);
        return;
    }

    // SPICE has to make sense of it.
    let params = match device.is_empty() && library.is_empty() {
        true => model,
        false => format!("type=\"{device}\" model=\"{model}\" lib=\"{library}\""),
    };
    set(symbol, DEVICE, "SPICE");
    set(symbol, PARAMS, &params);
    if from_value {
        set(symbol, "Value", "${SIM.PARAMS}");
    }
    set(symbol, PINS, &if pins.is_empty() { in_order() } else { pins });
}

fn pin_text(model: &Model) -> String {
    let connected = model.pins.iter().filter(|p| !p.number.is_empty());
    pairs(connected.map(|p| (&p.number, &p.name)))
}

/// Reads a source such as `sin(0 1 60)`. That of `DC 5` has its value in the field `Value`.
fn source(device: &str, text: &str) -> Option<(Model, Option<String>)> {
    let mut words = text.split(['(', ')', ' ']).filter(|w| !w.is_empty());
    let function = words.next()?.to_uppercase();
    let is = |k: &&crate::Kind| {
        k.family == Family::Source && k.device == device && k.function == function
    };
    let mut model = Model::new(kinds().iter().find(is)?);
    let words: Vec<&str> = words.collect();
    if let ("DC", [value]) = (function.as_str(), &words[..]) {
        return Some((model, Some((*value).to_owned())));
    }
    if words.len() > model.parameters.len() {
        return None;
    }
    for (i, word) in words.into_iter().enumerate() {
        model.set(i, &convert(word, Notation::Spice, Notation::Si));
    }
    Some((model, None))
}

/// `10Meg` was mega for SPICE and is `10M` today.
fn without_meg(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    let letter = |c: char| c.is_ascii_lowercase();
    while let Some(at) = rest.find('M') {
        let is_meg = rest[at..].get(1..3).is_some_and(|eg| eg.eq_ignore_ascii_case("eg"))
            && !rest[at + 3..].starts_with(letter)
            && at > 0
            && !rest[..at].ends_with(letter);
        out.push_str(&rest[..=at]);
        rest = &rest[at + if is_meg { 3 } else { 1 }..];
    }
    out + rest
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_sources() {
        let (sine, value) = source("V", "sin(0 1.5 1Meg)").unwrap();
        assert_eq!((sine.kind.subtype, value), ("SIN", None));
        assert_eq!([0, 1, 2].map(|i| sine.value(i)), ["0", "1.5", "1M"]);
        let (dc, value) = source("I", "DC 5").unwrap();
        assert_eq!((dc.kind.device, value.as_deref()), ("I", Some("5")));
        assert!(source("V", "wave 1").is_none());
        assert!(source("V", "").is_none());
    }

    #[test]
    fn replaces_meg() {
        assert_eq!(without_meg("10Meg"), "10M");
        assert_eq!(without_meg("1MEG 2Meg Megan"), "1M 2M Megan");
        assert_eq!(without_meg("IRFMeg"), "IRFM");
        assert_eq!(without_meg("OmegaM"), "OmegaM");
    }
}
