//! The circuit of a schematic. Port of KiCad's `NETLIST_EXPORTER_SPICE`.

use crate::fields::{
    DEVICE, Fields, LIBRARY, NAME, NODES, PARAMS, PINS, SUBTYPE, UNITS, pins as read_pins,
};
use crate::infer::infer;
use crate::kind::{Family, Kind};
use crate::legacy;
use crate::library::Library;
use crate::model::Model;
use crate::nodes::{fill, node_name};
use crate::several::{shared_pins, wrap};
use crate::sources::Sources;
use ecad_schematic::{
    Design, DrawingKind, Item as OnNet, Nets, Simulated, natural_order, stacked_numbers, unescape,
};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;

/// A part with its model and the nodes it is on.
#[derive(Clone, Debug)]
pub struct Item {
    /// Index into [`Design::parts`].
    pub part: usize,
    pub reference: String,
    /// What it is called in the netlist, where the first letter says what a part is.
    pub name: String,
    /// The model in the library. Empty if the schematic says it all.
    pub base_name: String,
    /// The model in the netlist.
    pub model_name: String,
    pub model: Model,
    /// The number of each pin with its node.
    pub nodes: Vec<(String, String)>,
    /// Its `.model` line or subcircuit, if no library has it.
    pub definition: String,
}

/// Something that is wrong with the simulation of a schematic.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    /// Index into [`Design::parts`].
    pub part: Option<usize>,
    pub text: String,
    /// The part is not in the circuit.
    pub is_left_out: bool,
}

/// What a schematic is for a simulator.
#[derive(Clone, Debug, Default)]
pub struct Circuit {
    pub items: Vec<Item>,
    /// The files with the models.
    pub libraries: Vec<PathBuf>,
    /// Texts on the pages that are meant for SPICE.
    pub directives: Vec<String>,
    pub problems: Vec<Problem>,
    /// Libraries inside the schematic, which nobody else could open.
    embedded: Vec<(PathBuf, String)>,
}

impl Circuit {
    pub fn new(design: &Design, nets: &Nets, sources: &Sources) -> Circuit {
        let mut reader = Reader::new(design, nets, sources);
        reader.read();
        reader.out
    }

    /// The item of a part.
    pub fn find(&self, reference: &str) -> Option<&Item> {
        self.items.iter().find(|i| i.reference.eq_ignore_ascii_case(reference))
    }

    /// Writes the netlist.
    pub fn to_spice(&self) -> String {
        let mut out = ".title KiCad schematic\n".to_owned();
        for path in &self.libraries {
            match self.embedded.iter().find(|(p, _)| p == path) {
                Some((_, text)) => out.extend([text.trim_end(), "\n"]),
                None => {
                    let path = path.to_string_lossy().replace('\\', "/");
                    out.push_str(&format!(".include \"{path}\"\n"));
                }
            }
        }
        let mut done = HashSet::new();
        for item in self.items.iter().filter(|i| !i.definition.is_empty()) {
            if done.insert(&item.model_name) {
                out.push_str(&item.definition);
            }
        }
        // ngspice crashes if there are commands but no parts.
        if !self.items.is_empty() {
            self.directives.iter().for_each(|text| out.extend([text, "\n"]));
        }
        out.extend(self.items.iter().map(Item::line));
        out + ".end\n"
    }
}

struct Reader<'a> {
    design: &'a Design,
    sources: &'a Sources,
    simulated: Simulated<'a>,
    /// The net of each pin, by its part and its index in the library symbol.
    net_of: HashMap<(u32, u32), &'a str>,
    /// The parts by their reference in small letters.
    by_reference: HashMap<String, Vec<usize>>,
    libraries: BTreeMap<PathBuf, Library>,
    /// Those that text for SPICE names, which come after the others.
    more: BTreeSet<PathBuf>,
    /// The names in the netlist, in small letters.
    names: HashSet<String>,
    out: Circuit,
}

/// A pin with the net it is on.
struct Connected<'a> {
    number: String,
    net: &'a str,
    /// The pin of the symbol, which can go to several pads.
    source: &'a str,
}

/// The reference without its number: `R` for `R12` and `R?`.
fn prefix(reference: &str) -> String {
    let end = |c: char| c.is_ascii_digit() || matches!(c, '?' | '*');
    reference.replace('~', " ").trim_end_matches(end).trim().to_owned()
}

fn by_number(a: &str, b: &str) -> Ordering {
    natural_order(&a.to_lowercase(), &b.to_lowercase())
}

impl<'a> Reader<'a> {
    fn new(design: &'a Design, nets: &'a Nets, sources: &'a Sources) -> Reader<'a> {
        let mut net_of = HashMap::new();
        for net in &nets.all {
            for (_, item) in &net.items {
                if let OnNet::Pin { part, pin } = item {
                    net_of.insert((*part, *pin), net.name.as_str());
                }
            }
        }
        let mut by_reference: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, part) in design.parts.iter().enumerate() {
            by_reference.entry(part.reference.to_lowercase()).or_default().push(i);
        }
        Reader {
            design,
            sources,
            simulated: design.simulated(),
            net_of,
            by_reference,
            libraries: BTreeMap::new(),
            more: BTreeSet::new(),
            names: HashSet::new(),
            out: Circuit::default(),
        }
    }

    fn read(&mut self) {
        self.read_directives();
        let mut done = HashSet::new();
        let mut free = 0;
        for (sheet, s) in self.design.sheets.iter().enumerate() {
            if !self.simulated.has_sheet(sheet) {
                continue;
            }
            let mut parts: Vec<usize> = s.parts.clone().collect();
            parts.sort_by_key(|&i| &self.design.symbol(&self.design.parts[i]).uuid);
            for i in parts {
                let part = &self.design.parts[i];
                if part.reference.starts_with('#') || !self.simulated.has_part(i) {
                    continue;
                }
                let page = self.design.page(sheet);
                let Some(lib) = page.lib(self.design.symbol(part)) else { continue };
                // All units of a package are one part.
                if lib.units > 1 && !done.insert(part.reference.to_lowercase()) {
                    continue;
                }
                match self.item(i, &mut free) {
                    Ok(item) => self.out.items.push(item),
                    Err(text) => self.out.problems.push(Problem {
                        part: Some(i),
                        text: format!("{}: {text}", part.reference),
                        is_left_out: true,
                    }),
                }
            }
        }
        let more = std::mem::take(&mut self.more);
        self.out.libraries.extend(self.libraries.keys().cloned());
        self.out.libraries.extend(more.into_iter().filter(|p| !self.libraries.contains_key(p)));
        for path in &self.out.libraries {
            if self.sources.is_embedded(path)
                && let Ok(text) = self.sources.read(path)
            {
                self.out.embedded.push((path.clone(), ecad_spice::decode(text)));
            }
        }
    }

    fn warn(&mut self, part: usize, text: &str) {
        let text = format!("{}: {text}", self.design.parts[part].reference);
        self.out.problems.push(Problem { part: Some(part), text, is_left_out: false });
    }

    /// The other parts with the same reference, which are its units, and the part itself first.
    fn units(&self, part: usize) -> Vec<usize> {
        let all = &self.by_reference[&self.design.parts[part].reference.to_lowercase()];
        std::iter::once(part).chain(all.iter().copied().filter(|&i| i != part)).collect()
    }

    fn unit_count(&self, part: usize) -> u32 {
        let part = &self.design.parts[part];
        let lib = self.design.page(part.sheet).lib(self.design.symbol(part));
        lib.map_or(1, |lib| lib.units)
    }

    /// The numbers of all pins that the symbol has in the library, whatever its unit.
    fn numbers(&self, part: usize) -> Vec<String> {
        let part = &self.design.parts[part];
        let lib = self.design.page(part.sheet).lib(self.design.symbol(part));
        let pins = lib.map_or(&[][..], |lib| &lib.pins);
        let mut all: Vec<String> = pins.iter().map(|p| p.number.clone()).collect();
        all.sort_by(|a, b| by_number(a, b));
        all
    }

    /// The fields of a part that matter, as they read.
    fn fields(&mut self, index: usize) -> Fields {
        let part = &self.design.parts[index];
        let symbol = self.design.symbol(part);
        let renewed = legacy::is_old(symbol).then(|| {
            let mut symbol = symbol.clone();
            // In old files, each use of a page has its own value.
            legacy::set(&mut symbol, "Value", &part.value);
            let numbers = self.numbers(index);
            let load = |library: &str, name: &str| {
                let base = self.library(library).ok()?.find(name)?.clone();
                let mut model = Model::based_on(base);
                model.pair_pins(&numbers);
                Some(model)
            };
            legacy::renew(&mut symbol, &prefix(&part.reference), &numbers, load);
            symbol
        });
        let symbol = renewed.as_ref().unwrap_or(symbol);
        let shown = |text: &str| unescape(&self.design.symbol_value(symbol, text, part.sheet));
        let is_ours = |name: &str| name == "Value" || name.starts_with("Sim.");
        let ours = symbol.fields.iter().filter(|f| is_ours(&f.name));
        let mut fields = Fields(ours.map(|f| (f.name.clone(), shown(&f.value))).collect());
        if renewed.is_none() {
            fields.set("Value", unescape(&part.value));
        }
        fields
    }

    fn library(&mut self, name: &str) -> Result<&Library, String> {
        let path = self.sources.find(name, None).ok_or_else(|| format!("no file `{name}`"))?;
        if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("ibs")) {
            return Err("models of IBIS files can't be simulated yet".to_owned());
        }
        if !self.libraries.contains_key(&path) {
            let library = Library::read(&path, self.sources);
            let library = library.map_err(|e| format!("can't read `{name}`: {e}"))?;
            for text in &library.warnings {
                let text = text.clone();
                self.out.problems.push(Problem { part: None, text, is_left_out: false });
            }
            self.libraries.insert(path.clone(), library);
        }
        Ok(&self.libraries[&path])
    }

    fn item(&mut self, index: usize, free: &mut usize) -> Result<Item, String> {
        let reference = self.design.parts[index].reference.clone();
        let is_package = self.unit_count(index) > 1;
        let mut fields = self.fields(index);
        let units: Vec<(usize, Fields)> = match is_package {
            true => self.units(index).into_iter().map(|i| (i, self.fields(i))).collect(),
            false => Vec::new(),
        };
        let of_units = units.iter().map(|(_, fields)| fields.get(UNITS));
        let decomposition = of_units.into_iter().find(|text| !text.is_empty()).unwrap_or("");
        let shared = shared_pins(decomposition);
        if shared.is_none() && is_package {
            // Each unit has the pins that it knows.
            let mut all: Vec<(&str, &str)> = Vec::new();
            for (_, fields) in &units {
                for (number, name) in read_pins(fields.get(PINS)).unwrap_or_default() {
                    if !all.iter().any(|(n, _)| *n == number) {
                        all.push((number, name));
                    }
                }
            }
            if !all.is_empty() {
                let all: Vec<String> = all.iter().map(|(n, name)| format!("{n}={name}")).collect();
                fields.set(PINS, all.join(" "));
            }
        }
        let (base_name, mut model) = self.model(index, &mut fields)?;
        let mut definition = String::new();
        let model_name;
        if let Some(shared) = shared {
            if model.kind.family != Family::Subcircuit || base_name.is_empty() {
                return Err("only a subcircuit can be there once for each unit".to_owned());
            }
            let wrapper = wrap(&model, &base_name, &self.pins_of_units(&units)?, &shared)?;
            model = wrapper.model;
            model_name = wrapper.name;
            definition = wrapper.definition;
        } else if model.needs_line(&base_name) {
            let start = match base_name.is_empty() {
                true => format!("__{reference}"),
                false => format!("{reference}.{base_name}"),
            };
            model_name = self.new_name(&start.replace(char::is_whitespace, "_"), "#");
            definition = model.line(&model_name);
        } else {
            model_name = base_name.clone();
        }
        if model.kind.family == Family::Text && !model.get("lib").is_empty() {
            match self.sources.find(model.get("lib"), None) {
                Some(path) => _ = self.more.insert(path),
                None => self.warn(index, &format!("no file `{}`", model.get("lib"))),
            }
        }
        let mut nodes: Vec<(String, String)> = Vec::new();
        for pin in self.connected(index) {
            let mut node = node_name(pin.net);
            if node.is_empty() {
                *free += 1;
                node = format!("NC-{free}");
            }
            nodes.push((pin.number, node));
        }
        if !fields.get(NODES).is_empty() {
            let bare: Vec<String> = nodes.iter().map(|(_, node)| node.clone()).collect();
            let filled = fill(fields.get(NODES), &bare)?;
            nodes.iter_mut().zip(filled).for_each(|((_, node), new)| *node = new);
        }
        let letter = match model.kind.family {
            Family::Text => model.get("type"),
            _ => model.kind.letter,
        };
        let start = if reference.starts_with(letter) { "" } else { letter };
        let name = format!("{start}{reference}").replace(char::is_whitespace, "_");
        let unique = self.new_name(&name, "_");
        if unique != name {
            self.warn(index, "another part has this reference too");
        }
        Ok(Item {
            part: index,
            reference,
            name: unique,
            base_name,
            model_name,
            model,
            nodes,
            definition,
        })
    }

    /// Adds a number to a name that is taken.
    fn new_name(&mut self, name: &str, mark: &str) -> String {
        let mut new = name.to_owned();
        let mut count = 0;
        while !self.names.insert(new.to_lowercase()) {
            count += 1;
            new = format!("{name}{mark}{count}");
        }
        new
    }

    /// The pins of each unit as they go to those of the model, in the order of the units.
    fn pins_of_units(
        &self,
        units: &[(usize, Fields)],
    ) -> Result<Vec<Vec<(String, String)>>, String> {
        let mut all = BTreeMap::new();
        for (i, fields) in units {
            let pins = read_pins(fields.get(PINS))?;
            if !pins.is_empty() {
                let pins = pins.into_iter().map(|(a, b)| (a.to_owned(), b.to_owned())).collect();
                all.entry(self.design.parts[*i].unit).or_insert(pins);
            }
        }
        Ok(all.into_values().collect())
    }

    /// The name of its model in a library, and the model. Port of `SIM_LIB_MGR::CreateModel`.
    fn model(&mut self, index: usize, fields: &mut Fields) -> Result<(String, Model), String> {
        let part = &self.design.parts[index];
        let mut own: Vec<String> = self.design.pins(part).map(|p| p.pin.number.clone()).collect();
        own.sort();
        infer(fields, &prefix(&part.reference), &own);

        let numbers = self.numbers(index);
        let kind = Kind::of_fields(fields.get(DEVICE), fields.get(SUBTYPE));
        let base_name = fields.get(NAME).to_owned();
        let library = fields.get(LIBRARY);
        if !library.is_empty() {
            let found = self.library(library)?.find(&base_name).cloned();
            let missing = || match base_name.is_empty() {
                true => format!("the field `{NAME}` does not say which model of `{library}`"),
                false => format!("`{library}` has no model `{base_name}`"),
            };
            let mut model = Model::based_on(found.ok_or_else(missing)?);
            model.pair_pins(&numbers);
            let result = model.read_pins(fields.get(PINS));
            let read_params = |()| model.read_params(fields.get(PARAMS), fields.get("Value"));
            if let Err(text) = result.and_then(read_params) {
                self.warn(index, &text);
            }
            return Ok((base_name, model));
        }

        if fields.get(DEVICE) == "IBIS" {
            return Err("models of IBIS files can't be simulated yet".to_owned());
        }
        let mut model = Model::new(kind.unwrap_or(&crate::kinds()[0]));
        model.pair_pins(&numbers);
        let result = model
            .read_pins(fields.get(PINS))
            .and_then(|()| model.read_params(fields.get(PARAMS), fields.get("Value")));
        if result.is_err() {
            // SPICE may understand what we don't.
            let text = Some(fields.get(PARAMS)).filter(|text| !text.is_empty());
            model = Model::of_text(text.unwrap_or(fields.get("Value")));
            model.read_pins(fields.get(PINS))?;
        }
        match model.kind.family {
            Family::Unknown => match fields.get(DEVICE) {
                "" => Err("it has no simulation model".to_owned()),
                device => Err(format!("unknown model `{device} {}`", fields.get(SUBTYPE))),
            },
            _ => Ok((base_name, model)),
        }
    }

    /// The pads of a part, or of all units of its package, with their nets.
    fn connected(&self, index: usize) -> Vec<Connected<'a>> {
        let units = if self.unit_count(index) > 1 { self.units(index) } else { vec![index] };
        let mut all: Vec<Connected> = Vec::new();
        for i in units.into_iter().filter(|&i| self.simulated.has_part(i)) {
            let part = &self.design.parts[i];
            for pin in self.design.pins(part) {
                let Some(net) = self.net_of.get(&(i as u32, pin.index as u32)) else { continue };
                let source = pin.pin.number.as_str();
                let pads = stacked_numbers(&self.design.pad(part, source)).into_iter();
                all.extend(pads.map(|number| Connected { number, net, source }));
            }
        }
        all.sort_by(|a, b| by_number(&a.number, &b.number));
        let mut out: Vec<Connected> = Vec::new();
        let is_automatic = |net: &str| net.starts_with("Net-(") || net.starts_with("unconnected-(");
        for pin in all {
            // The same pin of several units. If its nets differ, the one with a name counts.
            let same = |p: &&mut Connected| {
                p.number == pin.number && (p.net == pin.net || p.source == pin.source)
            };
            match out.iter_mut().rev().find(same) {
                Some(old) if is_automatic(old.net) && !is_automatic(pin.net) => *old = pin,
                Some(_) => {}
                None => out.push(pin),
            }
        }
        out
    }

    /// Collects the texts on the pages that have commands for SPICE.
    fn read_directives(&mut self) {
        for sheet in 0..self.design.sheets.len() {
            for drawing in &self.design.page(sheet).drawings {
                let text = match &drawing.kind {
                    DrawingKind::Note(note) => &note.text,
                    DrawingKind::Box(text) => &text.text,
                    _ => continue,
                };
                let text = unescape(&self.design.shown(text, sheet, &[]));
                if has_command(&text) && self.simulated.has_text(sheet, drawing) {
                    self.out.directives.push(text);
                }
            }
        }
    }
}

/// The commands that make a text on a page one for SPICE.
const COMMANDS: [&str; 41] = [
    "ac", "control", "csparam", "disto", "dc", "else", "elseif", "end", "endc", "endif", "ends",
    "four", "func", "global", "ic", "if", "include", "inc", "lib", "meas", "measure", "model",
    "nodeset", "noise", "op", "options", "option", "param", "plot", "print", "probe", "pz", "save",
    "sens", "sp", "subckt", "temp", "tf", "title", "tran", "width",
];

fn has_command(text: &str) -> bool {
    text.lines().any(|line| {
        let mut words = line.split_whitespace();
        if let Some(command) = line.strip_prefix('.') {
            let command = command.split(char::is_whitespace).next().unwrap_or("");
            return COMMANDS.iter().any(|c| c.eq_ignore_ascii_case(command));
        }
        // Coupled inductors, `K1 L1 L2 0.99`.
        let mut starts_with = |letter: &u8| {
            words.next().is_some_and(|word| word.as_bytes()[0].eq_ignore_ascii_case(letter))
        };
        !line.starts_with(char::is_whitespace)
            && b"KLL".iter().all(&mut starts_with)
            && words.next().is_some_and(|k| k.starts_with(|c: char| "0123456789.{'".contains(c)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_commands() {
        assert!(has_command("Notes\n.tran 1u 10m"));
        assert!(has_command("k1 L1 L2 0.9"));
        assert!(has_command("K1 L1 L2 {k}"));
        assert!(!has_command("Known Limits Listed here"));
        assert!(!has_command("...and more"));
        assert!(!has_command("K1 L1 L2"));
    }

    #[test]
    fn takes_numbers_off() {
        assert_eq!(["R12", "U?", "TP3*", "~C1"].map(prefix), ["R", "U", "TP", "C"]);
    }
}
