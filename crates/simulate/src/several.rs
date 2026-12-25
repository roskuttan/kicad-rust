//! Parts whose units each have the model on their own, such as the two halves of a dual amplifier
//! with the model of a single one. A subcircuit with one of it for each unit goes around them.

use crate::kind::Kind;
use crate::model::{Model, Pin};
use std::collections::BTreeMap;
use std::fmt::Write;

/// What `Sim.Decomposition` says if the model is there once for each unit: the pins that they
/// have in common, such as the supply.
pub(crate) fn shared_pins(field: &str) -> Option<Vec<&str>> {
    let value = |name: &str| field.split_whitespace().find_map(|word| word.strip_prefix(name));
    let repeats = value("mode=").is_some_and(|mode| mode.eq_ignore_ascii_case("repeat"));
    let shared = value("shared=").unwrap_or("").split(',').filter(|pin| !pin.is_empty());
    repeats.then(|| shared.collect())
}

/// A subcircuit made for one part.
pub(crate) struct Wrapper {
    pub name: String,
    pub definition: String,
    pub model: Model,
}

/// The pins of a unit by the pin of the model they go to.
type Unit = BTreeMap<String, String>;

/// `units` has the numbers of the pins of each unit and the pins of the model they go to.
pub(crate) fn wrap(
    base: &Model,
    base_name: &str,
    units: &[Vec<(String, String)>],
    shared: &[&str],
) -> Result<Wrapper, String> {
    if !base.parameters.is_empty() {
        return Err(format!("`{base_name}` has parameters, so it can't be there for each unit"));
    }
    let order: Vec<&str> = base.pins.iter().map(|p| p.name.as_str()).collect();
    let is_shared = |pin: &str| shared.contains(&pin);
    if let Some(pin) = shared.iter().find(|pin| !order.contains(pin)) {
        return Err(format!("`{base_name}` has no pin `{pin}` that its units could share"));
    }
    let mut all: Vec<Unit> = Vec::new();
    for pins in units {
        let mut unit = Unit::new();
        for (number, pin) in pins {
            if !order.contains(&pin.as_str()) {
                return Err(format!("`{base_name}` has no pin `{pin}`"));
            }
            if unit.insert(pin.clone(), number.clone()).is_some_and(|old| old != *number) {
                return Err(format!("two pins of a unit go to `{pin}` of `{base_name}`"));
            }
        }
        all.push(unit);
    }
    // Where the shared pins go, whichever unit has them.
    let mut common = BTreeMap::new();
    for &pin in shared {
        for number in all.iter().filter_map(|unit| unit.get(pin)) {
            if common.insert(pin, number.clone()).is_some_and(|old| old != *number) {
                return Err(format!("the shared pin `{pin}` is there more than once"));
            }
        }
        if !common.contains_key(pin) {
            return Err(format!("no unit has the shared pin `{pin}`"));
        }
    }
    let missing = |pin: &&&str| !is_shared(pin) && !all.iter().any(|unit| unit.contains_key(**pin));
    if let Some(pin) = order.iter().find(missing) {
        return Err(format!("no unit has the pin `{pin}` of `{base_name}`"));
    }
    // A unit that only has the supply is none of them.
    all.retain(|unit| unit.keys().any(|pin| !is_shared(pin)));
    if all.is_empty() {
        return Err("no unit has a pin of its own".to_owned());
    }

    let mut pins: Vec<Pin> = Vec::new();
    let mut add = |number: &String| {
        let name = node(number);
        if !pins.iter().any(|p| p.name == name) {
            pins.push(Pin { name, number: number.clone() });
        }
    };
    for unit in &all {
        order
            .iter()
            .filter(|pin| !is_shared(pin))
            .filter_map(|&pin| unit.get(pin))
            .for_each(&mut add);
    }
    order.iter().filter_map(|pin| common.get(pin)).for_each(&mut add);

    let nodes = |(i, unit): (usize, &Unit)| -> Vec<String> {
        let node_of = |pin: &&str| match common.get(pin).or_else(|| unit.get(*pin)) {
            Some(number) => node(number),
            None => format!("nc_{i}_{}", encode(pin)),
        };
        order.iter().map(node_of).collect()
    };
    let inside: Vec<Vec<String>> = all.iter().enumerate().map(nodes).collect();
    // Equal parts have the same subcircuit, and so the same name.
    let names: Vec<&str> = pins.iter().map(|p| p.name.as_str()).collect();
    let mut text = format!("{base_name}|{},|", names.join(","));
    for nodes in &inside {
        let _ = write!(text, "{},;", nodes.join(","));
    }
    let name = format!("kicad_mu_{}_{}u_{:016x}", encode(base_name), all.len(), hash(&text));
    let mut definition = format!(".subckt {name} {}\n", names.join(" "));
    for (i, nodes) in inside.iter().enumerate() {
        let _ = writeln!(definition, "X{} {} {base_name}", i + 1, nodes.join(" "));
    }
    definition.push_str(".ends\n");
    let mut model = Model::new(Kind::subcircuit());
    model.pins = pins;
    Ok(Wrapper { name, definition, model })
}

fn node(number: &str) -> String {
    format!("n{}", encode(number))
}

/// Makes a name of letters and digits. Different texts have different ones.
fn encode(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        match b.is_ascii_alphanumeric() {
            true => out.push(char::from(b)),
            false => {
                let _ = write!(out, "_{b:02X}");
            }
        }
    }
    out
}

/// FNV-1a. It has to be the same on every computer.
fn hash(text: &str) -> u64 {
    let start = 14_695_981_039_346_656_037;
    text.bytes().fold(start, |hash, b| (hash ^ u64::from(b)).wrapping_mul(1_099_511_628_211))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn amplifier() -> Model {
        let mut model = Model::new(Kind::subcircuit());
        let names = ["+IN", "-IN", "VCC", "VEE", "OUT"].iter().zip(1..);
        let pin = |(name, i): (&&str, i32)| Pin { name: (*name).into(), number: i.to_string() };
        model.pins = names.map(pin).collect();
        model
    }

    fn unit(text: &str) -> Vec<(String, String)> {
        let all = crate::fields::pins(text).unwrap().into_iter();
        all.map(|(number, name)| (number.to_owned(), name.to_owned())).collect()
    }

    #[test]
    fn wraps_units() {
        let shared = shared_pins("mode=repeat shared=VCC,VEE").unwrap();
        let units = [unit("1=OUT 2=-IN 3=+IN"), unit("5=+IN 6=-IN 7=OUT"), unit("4=VEE 8=VCC")];
        let wrapper = wrap(&amplifier(), "uopamp_single", &units, &shared).unwrap();
        // This is what KiCad writes.
        let wanted = ".subckt kicad_mu_uopamp_5Fsingle_2u_f1f37155f0ebec70 n3 n2 n1 n5 n6 n7 n8 n4\n\
                      X1 n3 n2 n8 n4 n1 uopamp_single\nX2 n5 n6 n8 n4 n7 uopamp_single\n.ends\n";
        assert_eq!(wrapper.definition, wanted);
        assert!(wrap(&amplifier(), "x", &units[..1], &shared).is_err());
        assert!(wrap(&amplifier(), "x", &[unit("1=IN")], &[]).is_err());
        assert!(shared_pins("shared=VCC").is_none());
    }
}
