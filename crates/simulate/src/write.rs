//! Writes the lines of a part for a netlist. Port of KiCad's `SPICE_GENERATOR` and those that are
//! based on it.

use crate::circuit::Item;
use crate::kind::Family;
use crate::model::Model;
use crate::parameter::Group;
use crate::value::{general, number, short, to_spice};
use std::fmt::Write;

impl Model {
    /// Whether the netlist needs a `.model` line for a part, because no library has just that.
    pub(crate) fn needs_line(&self, base_name: &str) -> bool {
        let Some(base) = self.base.as_ref().filter(|_| !base_name.is_empty()) else {
            return !matches!(self.kind.family, Family::Subcircuit | Family::Text);
        };
        let changed = |i: usize| {
            let (own, old) = (self.own_value(i), base.value(i));
            // Early files repeat all values of the base in their own way.
            !self.parameters[i].on_part
                && !own.is_empty()
                && own != old
                && number(old).is_none_or(|old| short(old) != own)
        };
        match self.kind.family {
            Family::Subcircuit | Family::Text => false,
            Family::Switch => true,
            _ => (0..self.parameters.len()).any(changed),
        }
    }

    /// The value of a parameter as SPICE writes it, or `default` if it has none.
    fn spice(&self, name: &str, default: &str) -> String {
        let value = to_spice(self.get(name));
        if value.is_empty() { default.to_owned() } else { value }
    }

    /// The `.model` line under this name.
    pub(crate) fn line(&self, name: &str) -> String {
        match self.kind.family {
            Family::Potentiometer => {
                let position = match self.spice("pos", "") {
                    position if position.is_empty() => position,
                    position => format!(" position={position}"),
                };
                let r = self.spice("r", "0");
                return format!(".model {name} potentiometer( r={r}{position} )\n");
            }
            Family::Line => return self.transmission_line(name),
            Family::Switch | Family::Device => {}
            _ => return String::new(),
        }
        let kind = self.kind;
        let mut out = format!(".model {name} ");
        let indent = " ".repeat(out.len() - 1);
        out.push_str(kind.model);
        if !kind.has_usual_level() {
            let _ = write!(out, " level={}", kind.level);
        }
        if !kind.version.is_empty() {
            let _ = write!(out, " version={}", kind.version);
        }
        out.push('\n');
        for (i, p) in self.parameters.iter().enumerate().filter(|(_, p)| !p.on_part) {
            let value = to_spice(self.value(i));
            match p.group {
                _ if value.is_empty() => {}
                Group::Flag if value == "1" => {
                    let _ = writeln!(out, "+{}", p.spice_name());
                }
                Group::Flag => {}
                _ => {
                    let _ = writeln!(out, "+{indent}{}={value}", p.spice_name());
                }
            }
        }
        out
    }

    fn transmission_line(&self, name: &str) -> String {
        if self.kind.subtype == "RLGC" {
            let value = |name: &str| self.spice(name, "0");
            let (r, l, g, c) = (value("r"), value("l"), value("g"), value("c"));
            let length = self.spice("len", "1");
            return format!(".model {name} LTRA( r={r} l={l} g={g} c={c} len={length} )\n");
        }
        match (number(self.get("z0")), number(self.get("td"))) {
            (Some(z0), Some(delay)) => {
                let (l, c) = (general(delay * z0), general(delay / z0));
                format!(".model {name} LTRA( r=0 l={l} g=0 c={c} len=1 )\n")
            }
            _ => format!(".model {name} LTRA()\n"),
        }
    }

    /// What follows the nodes of a source.
    fn source(&self) -> String {
        let mut out = String::new();
        let (dc, ac) = (self.spice("dc", ""), self.spice("ac", ""));
        if !dc.is_empty() {
            let _ = write!(out, "DC {dc} ");
        }
        match self.kind.device {
            _ if !matches!(self.kind.function, "" | "DC") => {
                let _ = write!(out, "{}( {}) ", self.kind.function, self.arguments(!ac.is_empty()));
            }
            "E" | "G" => {
                let _ = write!(out, "{} ", self.spice("gain", "1.0"));
            }
            "H" | "F" => {
                let (control, gain) = (self.spice("control", "V?"), self.spice("gain", "1.0"));
                let _ = write!(out, "{control} {gain} ");
            }
            _ => {}
        }
        if !ac.is_empty() {
            let _ = write!(out, "AC {ac} {} ", self.spice("ph", ""));
        }
        let port = self.spice("portnum", "");
        if !port.is_empty() {
            let _ = write!(out, "portnum {port} ");
            let z0 = self.spice("z0", "");
            if !z0.is_empty() {
                let _ = write!(out, "z0 {z0} ");
            }
        }
        out
    }

    /// The arguments of a source's function over time.
    fn arguments(&self, has_ac: bool) -> String {
        // ngspice has one function for all kinds of noise, and one for all random values.
        let listed: &[(&str, &str)] = match self.kind.subtype {
            "PWL" => return points(self.value(0)),
            "WHITENOISE" => &[("rms", "0"), ("dt", "0"), ("", "0 0 0 0 0")],
            "PINKNOISE" => &[("", "0"), ("dt", "0"), ("slope", "0"), ("rms", "0"), ("", "0 0 0")],
            "BURSTNOISE" => &[("", "0 0 0 0"), ("ampl", "0"), ("tcapt", "0"), ("temit", "0")],
            "RANDUNIFORM" => {
                &[("", "1"), ("ts", "0"), ("td", "0"), ("range", "1"), ("offset", "0")]
            }
            "RANDGAUSSIAN" => {
                &[("", "2"), ("ts", "0"), ("td", "0"), ("stddev", "1"), ("mean", "0")]
            }
            "RANDEXP" => &[("", "3"), ("ts", "0"), ("td", "0"), ("mean", "1"), ("offset", "0")],
            "RANDPOISSON" => {
                &[("", "4"), ("ts", "0"), ("td", "0"), ("lambda", "1"), ("offset", "0")]
            }
            _ => &[],
        };
        let mut out: String =
            listed.iter().map(|(name, default)| self.spice(name, default) + " ").collect();
        if listed.is_empty() {
            for (i, p) in self.parameters.iter().enumerate() {
                let value = to_spice(self.value(i));
                let is_ac = matches!(&*p.name, "ac" | "ph");
                if !value.is_empty() && !(has_ac && is_ac) && p.group != Group::Port {
                    out.push_str(&value);
                    out.push(' ');
                }
            }
        }
        let once = self.get("per").is_empty() && self.get("np").is_empty();
        if self.kind.subtype == "PULSE" && once {
            // Without a period, some versions of ngspice repeat the pulse and others don't.
            out.push_str("0 1 ");
        }
        out
    }
}

/// The points of a piecewise linear source: numbers, and formulas in braces.
fn points(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text.trim_start();
    while !rest.is_empty() {
        let mut depth = 0;
        let end = rest.find(|c: char| {
            depth += i32::from(c == '{') - i32::from(c == '}' && depth > 0);
            depth == 0 && c.is_whitespace()
        });
        let (point, after) = rest.split_at(end.unwrap_or(rest.len()));
        match point.starts_with('{') {
            true => out.push_str(&formula(point)),
            false => out.push_str(&to_spice(point)),
        }
        out.push(' ');
        rest = after.trim_start();
    }
    out
}

/// Rewrites the numbers in a formula: `{t + 1M}` is `{t + 1Meg}` for SPICE.
fn formula(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    let mut in_word = false;
    while let Some(c) = rest.chars().next() {
        let digits = |text: &str| text.bytes().take_while(u8::is_ascii_digit).count();
        let mut end = digits(rest);
        if rest[end..].starts_with('.') && end + digits(&rest[end + 1..]) > 0 {
            end += 1 + digits(&rest[end + 1..]);
        }
        if end == 0 || in_word {
            in_word = c.is_ascii_alphanumeric() || c == '_';
            out.push(c);
            rest = &rest[c.len_utf8()..];
            continue;
        }
        if let Some(exponent) = rest[end..].strip_prefix(['e', 'E']) {
            let sign = usize::from(exponent.starts_with(['+', '-']));
            let count = digits(&exponent[sign..]);
            end += if count > 0 { 1 + sign + count } else { 0 };
        }
        let mut letters = rest[end..].chars();
        let is_prefix = letters.next().is_some_and(|c| "afpnumkKMGTPE".contains(c));
        if is_prefix && !letters.next().is_some_and(|c| c.is_ascii_alphabetic()) {
            end += 1;
        }
        out.push_str(&to_spice(&rest[..end]));
        rest = &rest[end..];
        in_word = true;
    }
    out
}

impl Item {
    /// The nodes in the order of the model's pins.
    pub fn nodes_in_order(&self) -> Vec<String> {
        let mut free = 0;
        let mut not_connected = || {
            free += 1;
            format!("NC-{}-{}", self.reference, free - 1)
        };
        let pins = self.model.pins_in_order();
        if pins.is_empty() && self.model.kind.family == Family::Text {
            return self.nodes.iter().map(|(_, node)| node.clone()).collect();
        }
        let node = |number: &str| self.nodes.iter().find(|(n, _)| n == number);
        let node = |number: &str| node(number).map(|(_, node)| node.clone());
        pins.into_iter().map(|p| node(&p.number).unwrap_or_else(&mut not_connected)).collect()
    }

    /// The line of this part. Empty if its model makes nothing of it.
    pub fn line(&self) -> String {
        let model = &self.model;
        let first = || to_spice(model.value(0));
        let mut before = String::new();
        let mut end = match model.kind.family {
            Family::Value if first().is_empty() => return String::new(),
            Family::Formula if matches!(model.kind.device, "V" | "I") => {
                format!("{}={}", model.kind.device, first())
            }
            Family::Value | Family::Formula => first(),
            Family::Source => model.source().trim_end().to_owned(),
            Family::Coupling | Family::Text => String::new(),
            Family::Switch if model.kind.subtype == "I" => {
                // It measures the current with a voltage source.
                let node = |i: usize| {
                    let number = &model.pins.get(i)?.number;
                    let found = self.nodes.iter().find(|(n, _)| n == number);
                    found.map(|(_, node)| node.clone())
                };
                let node = |i: usize| node(i).unwrap_or_else(|| format!("NC-{}-c{i}", self.name));
                let _ = writeln!(before, "V__{} {} {} 0", self.reference, node(0), node(1));
                format!("V__{} {}", self.reference, self.model_name)
            }
            _ => self.model_name.clone(),
        };
        for (i, p) in model.parameters.iter().enumerate().filter(|(_, p)| p.on_part) {
            let value = to_spice(model.value(i));
            let text = match (model.kind.family, p.group) {
                _ if value.is_empty() => continue,
                (Family::Switch, _) if value == "none" => continue,
                (Family::Text, _) if p.name != "model" => continue,
                (Family::Switch | Family::Coupling | Family::Text, _) => value,
                (_, Group::Flag) if value == "1" => p.spice_name().to_owned(),
                (_, Group::Flag) => continue,
                _ => format!("{}={value}", p.spice_name()),
            };
            end.push_str(if end.is_empty() { "" } else { " " });
            end.push_str(&text);
        }
        let mut out = before + &self.name;
        for node in self.nodes_in_order() {
            out.push(' ');
            out.push_str(&node);
        }
        format!("{out} {end}\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Kind;

    fn model(device: &str, subtype: &str, params: &str) -> Model {
        let mut model = Model::new(Kind::of_fields(device, subtype).unwrap());
        model.pair_pins(&["1", "2", "3", "4"].map(String::from));
        model.read_params(params, "").unwrap();
        model
    }

    fn line(device: &str, subtype: &str, params: &str) -> String {
        let nodes = ["a", "b", "c", "d"].iter().zip(1..);
        let item = Item {
            part: 0,
            reference: "Q1".to_owned(),
            name: "Q1".to_owned(),
            base_name: String::new(),
            model_name: "M".to_owned(),
            model: model(device, subtype, params),
            nodes: nodes.map(|(node, i)| (i.to_string(), (*node).to_owned())).collect(),
            definition: String::new(),
        };
        item.line()
    }

    #[test]
    fn writes_sources() {
        assert_eq!(line("V", "DC", "dc=5"), "Q1 a b DC 5\n");
        assert_eq!(
            line("V", "SIN", "dc=0 ampl=1M f=1k ac=1"),
            "Q1 a b DC 0 SIN( 0 1Meg 1k 0 0 0 ) AC 1\n"
        );
        assert_eq!(line("V", "PULSE", "y1=0 y2=5"), "Q1 a b PULSE( 0 5 0 1 )\n");
        assert_eq!(line("I", "WHITENOISE", "rms=1m dt=1u"), "Q1 a b TRNOISE( 1m 1u 0 0 0 0 0 )\n");
        let points = "Q1 a b PWL( 0 {t_1 + 1Meg} 1u 2Meg )\n";
        assert_eq!(line("V", "PWL", "pwl=\"0 {t_1 + 1M} 1u 2M\""), points);
        assert_eq!(line("E", "", "gain=2"), "Q1 a b c d 2\n");
        assert_eq!(line("H", "", "gain=2 control=V1"), "Q1 a b V1 2\n");
    }

    #[test]
    fn writes_other_parts() {
        assert_eq!(line("R", "", "r=1M"), "Q1 a b 1Meg\n");
        assert_eq!(line("R", "", ""), "");
        assert_eq!(line("I", "=", "i=\"V(a) * 2\""), "Q1 a b I=V(a) * 2\n");
        assert_eq!(line("SW", "V", "thr=1 ic=on"), "Q1 c d a b M on\n");
        assert_eq!(line("SW", "I", "thr=1"), "V__Q1 a b 0\nQ1 c d V__Q1 M\n");
        assert_eq!(line("K", "", "l1=L1 l2=L2 k=1"), "Q1 L1 L2 1\n");
        assert_eq!(line("NPN", "GUMMELPOON", "bf=100 area=2"), "Q1 a b c d M area=2\n");
    }

    #[test]
    fn writes_models() {
        let switch = model("SW", "V", "thr=1 ron=2M").line("S");
        assert_eq!(switch, ".model S SW\n+        vt=1\n+        ron=2Meg\n");
        let transistor = model("NMOS", "BSIM4", "").line("X");
        assert_eq!(transistor, ".model X NMOS level=14\n");
        let line = model("TLINE", "", "z0=50 td=1n").line("T");
        assert_eq!(line, ".model T LTRA( r=0 l=5e-08 g=0 c=2e-11 len=1 )\n");
        let pot = model("R", "POT", "r=10k pos=0.5").line("P");
        assert_eq!(pot, ".model P potentiometer( r=10k position=0.5 )\n");
    }
}
