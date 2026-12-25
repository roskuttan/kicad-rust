//! A part's simulation model: its kind, pins and parameters.

use crate::kind::{Family, Kind};
use crate::parameter::{Group, Parameter};
use crate::value::{Notation, convert, is_plain};
use std::sync::Arc;

/// A pin of a model and the pin of the symbol that goes there.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Pin {
    pub name: String,
    /// The number on the symbol. Empty if there is none.
    pub number: String,
}

/// A model with the values that a part or a library gives it.
#[derive(Clone, Debug)]
pub struct Model {
    pub kind: &'static Kind,
    pub parameters: Arc<[Parameter]>,
    /// By parameter. Empty ones are those of the base, or else the simulator's own.
    values: Vec<String>,
    pub pins: Vec<Pin>,
    /// The model of a library that this one changes.
    pub base: Option<Arc<Model>>,
    /// A library has it, but in a way that we cannot read. It can be used, but not changed.
    pub opaque: bool,
}

impl Model {
    pub fn new(kind: &'static Kind) -> Model {
        Model::with(kind, kind.table().parameters)
    }

    pub(crate) fn with(kind: &'static Kind, parameters: Arc<[Parameter]>) -> Model {
        let first = |p: &Parameter| match p.choices.is_empty() {
            true => String::new(),
            false => p.default.to_string(),
        };
        Model {
            kind,
            values: parameters.iter().map(first).collect(),
            parameters,
            pins: Vec::new(),
            base: None,
            opaque: false,
        }
    }

    pub(crate) fn opaque(kind: &'static Kind) -> Model {
        Model { opaque: true, ..Model::with(kind, Arc::default()) }
    }

    /// A model that is like `base` until it gets values of its own.
    pub fn based_on(base: Arc<Model>) -> Model {
        // The pins of subcircuits are only known to the library.
        let pins = match base.kind.family {
            Family::Subcircuit => base.pins.clone(),
            _ => Vec::new(),
        };
        let own = Model::with(base.kind, base.parameters.clone());
        Model { pins, opaque: base.opaque, base: Some(base), ..own }
    }

    /// The value of a parameter as schematics write it. Empty if nobody gave one.
    pub fn value(&self, index: usize) -> &str {
        match &self.base {
            Some(base) if self.values[index].is_empty() => base.value(index),
            _ => &self.values[index],
        }
    }

    /// The value without that of the base.
    pub fn own_value(&self, index: usize) -> &str {
        &self.values[index]
    }

    pub fn find(&self, name: &str) -> Option<usize> {
        let is = |p: &Parameter| p.name.eq_ignore_ascii_case(name);
        let with_mark =
            |p: &Parameter| p.name.strip_suffix('_').is_some_and(|n| n.eq_ignore_ascii_case(name));
        let all = &self.parameters;
        all.iter().position(is).or_else(|| all.iter().position(with_mark))
    }

    /// The value of the parameter with this name.
    pub fn get(&self, name: &str) -> &str {
        self.find(name).map_or("", |i| self.value(i))
    }

    pub fn set(&mut self, index: usize, value: &str) {
        let value = match value.contains(',') {
            true => convert(value, Notation::Si, Notation::Si),
            false => value.to_owned(),
        };
        if self.kind.family == Family::Source && !value.is_empty() {
            // SPICE tells the values of a source by their order, so none before may be missing.
            let default = &self.parameters[index].default;
            let filling = if default.parse::<f64>().is_ok() { default } else { "0" }.to_owned();
            for before in 0..index {
                if self.value(before).is_empty() {
                    self.values[before].clone_from(&filling);
                }
            }
        }
        self.values[index] = value;
    }

    pub fn set_named(&mut self, name: &str, value: &str) -> Result<(), String> {
        let index = self.find(name).ok_or_else(|| format!("unknown parameter `{name}`"))?;
        self.set(index, value);
        Ok(())
    }

    /// Takes a parameter from a `.model` line.
    pub(crate) fn set_from_library(&mut self, name: &str, value: &str) -> Result<(), String> {
        if name.eq_ignore_ascii_case("level") || name.eq_ignore_ascii_case("version") {
            return Ok(());
        }
        let value = match is_plain(value) {
            true => value.to_owned(),
            false => convert(value, Notation::Spice, Notation::Si),
        };
        let all = &self.parameters;
        let is = |p: &Parameter, name: &str| p.name.eq_ignore_ascii_case(name);
        let of_model = |p: &&Parameter| !p.on_part && p.group != Group::Alias;
        let with_mark = format!("{name}_");
        let named = |name: &str| all.iter().find(|p| of_model(p) && is(p, name));
        let by_alias = || {
            let id = all.iter().find(|p| !p.on_part && is(p, name))?.id;
            all.iter().find(|p| p.group != Group::Alias && p.id == id)
        };
        match named(name).or_else(|| named(&with_mark)).or_else(by_alias) {
            Some(found) => {
                let index = all.iter().position(|p| std::ptr::eq(p, found)).unwrap_or(0);
                self.set(index, &value);
                Ok(())
            }
            None if self.can_ignore(name) => Ok(()),
            None => Err(format!("unknown parameter `{name}`")),
        }
    }

    /// Whether a parameter that ngspice does not have is only there to inform, or without effect.
    fn can_ignore(&self, name: &str) -> bool {
        let more: &[&str] = match (self.kind.device, self.kind.subtype) {
            ("D", _) => &["perim", "isw", "ns", "rsw", "cjsw", "vjsw", "mjsw", "fcs"],
            ("NPN" | "PNP", "GUMMELPOON") => &[
                "icrating", "vceo", "bvcbo", "nbvcbo", "tbvcbo1", "tbvcbo2", "bvbe", "ibvbe",
                "nbvbe",
            ],
            ("NPN" | "PNP", _) => &["icrating", "vceo"],
            (_, "VDMOS") => &["vds", "ron", "qg"],
            _ => &[],
        };
        ["mfg", "type"].iter().chain(more).any(|n| n.eq_ignore_ascii_case(name))
    }

    /// Pairs the pins of the model with those of the symbol in their order.
    pub fn pair_pins(&mut self, numbers: &[String]) {
        for (i, name) in self.kind.table().pins.into_iter().enumerate() {
            let can_miss = name.starts_with('<');
            let name = name.trim_matches(['<', '>']).to_owned();
            match numbers.get(i) {
                Some(number) => self.pins.push(Pin { name, number: number.clone() }),
                None if can_miss => {}
                None => self.pins.push(Pin { name, number: String::new() }),
            }
        }
    }

    /// Connects a pin of the symbol to one of the model, by its name or by its place from 1.
    pub fn connect(&mut self, name: &str, number: &str) -> Result<(), String> {
        let bare = name.trim_matches(['<', '>']);
        let digits = name.bytes().take_while(u8::is_ascii_digit).count();
        let place = name[..digits].parse::<usize>().ok().filter(|&place| place > 0);
        if self.kind.family == Family::Text && !self.opaque {
            // Text has no names for its pins.
            if let Some(place) = place.filter(|&place| place < 10_000) {
                for i in self.pins.len()..place {
                    self.pins.push(Pin { name: (i + 1).to_string(), number: String::new() });
                }
                number.clone_into(&mut self.pins[place - 1].number);
            }
            return Ok(());
        }
        let by_name = self.pins.iter().position(|p| p.name == name || p.name == bare);
        let by_place = place.map(|place| place - 1).filter(|&i| i < self.pins.len());
        match by_name.or(by_place) {
            Some(i) => number.clone_into(&mut self.pins[i].number),
            None if self.opaque => {
                self.pins.push(Pin { name: name.to_owned(), number: number.to_owned() });
            }
            None => return Err(format!("the model has no pin `{name}`")),
        }
        Ok(())
    }

    /// The pins in the order in which a netlist has them.
    pub fn pins_in_order(&self) -> Vec<&Pin> {
        match (self.kind.family, self.kind.subtype, &self.pins[..]) {
            // The switch itself comes first.
            (Family::Switch, "V", [plus, minus, rest @ ..]) => {
                rest.iter().chain([plus, minus]).collect()
            }
            (Family::Switch, _, [_, _, rest @ ..]) => rest.iter().collect(),
            _ => self.pins.iter().collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(device: &str, subtype: &str) -> Model {
        Model::new(Kind::of_fields(device, subtype).unwrap())
    }

    #[test]
    fn fills_the_values_of_sources() {
        let mut sine = model("V", "SIN");
        sine.set_named("dc", "1").unwrap();
        sine.set_named("ac", "2").unwrap();
        let values: Vec<&str> = (0..8).map(|i| sine.value(i)).collect();
        assert_eq!(values, ["1", "0", "0", "0", "0", "0", "2", ""]);
        assert!(sine.set_named("volume", "11").is_err());
    }

    #[test]
    fn knows_other_names_of_parameters() {
        let mut diode = model("D", "");
        diode.set_from_library("CJ0", "4p").unwrap();
        assert_eq!(diode.get("cjo"), "4p");
        diode.set_from_library("M", "0.4").unwrap();
        assert_eq!(diode.get("m_"), "0.4");
        assert_eq!(diode.get("m"), "");
        diode.set_from_library("mfg", "Somebody").unwrap();
        assert!(diode.set_from_library("colour", "red").is_err());
    }

    #[test]
    fn pairs_pins() {
        let mut transistor = model("NPN", "GUMMELPOON");
        transistor.pair_pins(&["1", "2", "3"].map(String::from));
        assert_eq!(transistor.pins.len(), 3);
        transistor.connect("E", "1").unwrap();
        transistor.connect("1", "3").unwrap();
        let numbers: Vec<&str> = transistor.pins.iter().map(|p| p.number.as_str()).collect();
        assert_eq!(numbers, ["3", "2", "1"]);
        assert!(transistor.connect("X", "4").is_err());
    }
}
