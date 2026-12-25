//! The models and subcircuits that a SPICE library has.

use crate::kind::Kind;
use crate::model::{Model, Pin};
use crate::parameter::{Group, Parameter};
use crate::sources::Sources;
use ecad_spice::{Dialect, decode, statements};
use std::path::Path;
use std::sync::Arc;

/// How deep libraries may include each other.
const MAX_INCLUDES: usize = 32;

/// The models of a library file and of those it includes, by the names they have there.
#[derive(Debug, Default)]
pub struct Library {
    pub models: Vec<(String, Arc<Model>)>,
    pub warnings: Vec<String>,
}

impl Library {
    pub fn read(path: &Path, sources: &Sources) -> std::io::Result<Library> {
        let text = decode(sources.read(path)?);
        let mut library = Library::default();
        library.add(&text, path, sources, 0);
        Ok(library)
    }

    /// Finds a model. SPICE does not tell capitals from small letters.
    pub fn find(&self, name: &str) -> Option<&Arc<Model>> {
        self.models.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, model)| model)
    }

    fn add(&mut self, text: &str, path: &Path, sources: &Sources, depth: usize) {
        // How many subcircuits we are in. What they have inside is their own.
        let mut inside = 0;
        let mut control = false;
        for (_, line) in statements(text, 0, Dialect::LTSPICE_PSPICE) {
            let end = line.find(char::is_whitespace).unwrap_or(line.len());
            let (command, rest) = (line[..end].to_ascii_lowercase(), line[end..].trim());
            match command.as_str() {
                ".control" => control = true,
                ".endc" => control = false,
                _ if control => {}
                ".subckt" => {
                    if inside == 0 {
                        self.models.extend(subcircuit(rest));
                    }
                    inside += 1;
                }
                ".ends" => inside = (inside - 1).max(0),
                _ if inside > 0 => {}
                ".model" => self.models.extend(self.model(rest)),
                ".include" | ".inc" | ".incl" => self.include(rest, path, sources, depth, true),
                // This could also be the start of a section.
                ".lib" => self.include(rest, path, sources, depth, false),
                _ => {}
            }
        }
    }

    fn include(&mut self, name: &str, from: &Path, sources: &Sources, depth: usize, must: bool) {
        let name = name.trim_matches(['"', '\'']);
        let found = sources.find(name, from.parent());
        let found = found.filter(|_| depth < MAX_INCLUDES);
        match found.and_then(|path| Some((decode(sources.read(&path).ok()?), path))) {
            Some((text, path)) => self.add(&text, &path, sources, depth + 1),
            None if must => {
                self.warnings
                    .push(format!("{} includes `{name}`, which is missing", from.display()));
            }
            None => {}
        }
    }

    /// Reads what follows on a `.model` line.
    fn model(&self, text: &str) -> Option<(String, Arc<Model>)> {
        let (name, rest) = word(text)?;
        let (kind, rest) = word(rest)?;
        let base = kind.get(..4).filter(|start| start.eq_ignore_ascii_case("ako:"));
        let (mut model, rest) = if base.is_some() {
            let (base, rest) = match word(&kind[4..]) {
                Some((base, _)) => (base, rest),
                None => word(rest)?,
            };
            let base = self.find(base)?;
            (Model::clone(base), rest)
        } else {
            let all = assignments(rest);
            let get = |name: &str| {
                let found = all.iter().find(|(n, _)| n.eq_ignore_ascii_case(name));
                found.and_then(|(_, value)| *value).unwrap_or("")
            };
            let channel = all.first().filter(|(_, value)| value.is_none()).map_or("", |(n, _)| n);
            let spice_kind = match kind.eq_ignore_ascii_case("vdmos") {
                true => format!("{kind} {channel}"),
                false => kind.to_owned(),
            };
            (Model::new(Kind::of_model(&spice_kind, get("level"), get("version"))), rest)
        };
        for (parameter, value) in assignments(rest) {
            let result = match value {
                Some(value) => model.set_from_library(parameter, value),
                None => {
                    let flag = model.find(parameter);
                    if let Some(i) = flag.filter(|&i| model.parameters[i].group == Group::Flag) {
                        model.set(i, "1");
                    }
                    Ok(())
                }
            };
            if result.is_err() {
                return Some((name.to_owned(), Arc::new(Model::opaque(model.kind))));
            }
        }
        Some((name.to_owned(), Arc::new(model)))
    }
}

/// Reads what follows on a `.subckt` line: the name, the pins and the parameters.
fn subcircuit(text: &str) -> Option<(String, Arc<Model>)> {
    let (name, mut rest) = word(text)?;
    let mut pins = Vec::new();
    while let Some((pin, after)) = word(rest) {
        let head = pin.to_ascii_lowercase();
        if after.trim_start().starts_with('=') {
            break;
        }
        rest = after;
        if matches!(head.as_str(), "params:" | "optional:") {
            break;
        }
        pins.push(Pin { name: pin.to_owned(), number: (pins.len() + 1).to_string() });
    }
    let parameters = assignments(rest).into_iter().filter_map(|(name, value)| {
        Some(Parameter::of_subcircuit(name.to_owned(), value?.to_owned()))
    });
    let mut model = Model::with(Kind::subcircuit(), parameters.collect());
    model.pins = pins;
    Some((name.to_owned(), Arc::new(model)))
}

fn separates(c: char) -> bool {
    c.is_whitespace() || matches!(c, '(' | ')' | ',')
}

/// Takes a word off the start of the text.
fn word(text: &str) -> Option<(&str, &str)> {
    let text = text.trim_start_matches(separates);
    let end = text.find(|c| separates(c) || c == '=').unwrap_or(text.len());
    (end > 0).then(|| text.split_at(end))
}

/// Splits `a=1 b={2*x} off` into names and values.
fn assignments(text: &str) -> Vec<(&str, Option<&str>)> {
    let mut all = Vec::new();
    let mut rest = text;
    loop {
        rest = rest.trim_start_matches(|c| separates(c) || c == '=');
        let Some((name, after)) = word(rest) else { return all };
        let Some(value) = after.trim_start().strip_prefix('=') else {
            all.push((name, None));
            rest = after;
            continue;
        };
        let value = value.trim_start();
        let close = match value.chars().next() {
            Some('{') => Some('}'),
            Some('[') => Some(']'),
            Some(quote @ ('"' | '\'')) => Some(quote),
            _ => None,
        };
        let closed = close.and_then(|close| value[1..].find(close)).map(|at| at + 2);
        let end = closed.or_else(|| value.find(separates)).unwrap_or(value.len());
        all.push((name, Some(&value[..end])));
        rest = &value[end..];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn library(text: &str) -> Library {
        let mut library = Library::default();
        library.add(text, Path::new("test.lib"), &Sources::default(), 0);
        library
    }

    #[test]
    fn reads_models() {
        let library = library(
            "* Parts\n.MODEL Fast D(Is=1p Rs=2\n+ Cjo=4pF mfg=Me)\n\
             .model Slow ako:Fast (rs=3)\n.model P VDMOS(pchan Vto=-3 Rg=5)\n\
             .model Odd NPN(bf=100 magic=1)\n.model Big NMOS level = 14 version=4.5 tnom=25",
        );
        let get = |name: &str| library.find(name).unwrap();
        assert_eq!(get("FAST").get("is"), "1p");
        assert_eq!(get("fast").get("cjo"), "4p");
        assert_eq!((get("slow").get("rs"), get("slow").get("is")), ("3", "1p"));
        assert_eq!((get("p").kind.device, get("p").get("vto")), ("PMOS", "-3"));
        assert!(get("odd").opaque && get("odd").kind.device == "NPN");
        assert_eq!(get("big").kind.subtype, "BSIM4");
    }

    #[test]
    fn reads_subcircuits() {
        let library = library(
            ".subckt Amp in+ in- out PARAMS: Gain=1Meg pole = {1/x}\n.model inner D\n\
             .subckt deep a\n.ends\n.ends\n.SUBCKT Two 1 2 r=5 ; done\n.ends Two\n",
        );
        assert_eq!(library.models.len(), 2);
        let amp = library.find("amp").unwrap();
        let pins: Vec<&str> = amp.pins.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(pins, ["in+", "in-", "out"]);
        let names: Vec<&str> = amp.parameters.iter().map(|p| &*p.name).collect();
        assert_eq!(names, ["Gain", "pole"]);
        assert_eq!(amp.parameters[1].default, "{1/x}");
        assert_eq!(library.find("two").unwrap().pins.len(), 2);
    }
}
