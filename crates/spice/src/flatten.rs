//! Expands subcircuits and turns each line into an element with all its values.

use crate::circuit::{
    Circuit, Element, Kind, Model, Port, Setting, Settings, Shape, Source, Start, Wave,
};
use crate::expr::{Binary, Expr};
use crate::formula::{Ends, Input, Table};
use crate::netlist::{Body, Card, Netlist};
use crate::number;
use crate::scan::{Item, Value};
use crate::scope::{Frame, Quantities, Scopes, polynomial};
use crate::{Error, Formula};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

/// How deep subcircuits may contain each other.
const MAX_LEVELS: usize = 60;

struct Flattener<'a> {
    scopes: Scopes<'a>,
    netlist: &'a Netlist,
    /// The factor by which each frame's elements are multiplied (`m=` where it is used).
    counts: Vec<f64>,
    /// Lines that are elements, with the frame they are in.
    cards: Vec<(usize, &'a Card)>,
    names: Names,
    /// The elements of `cards`, in the same order.
    elements: Vec<Element>,
    /// Further elements that some lines need.
    extra: Vec<Element>,
    models: Vec<Model>,
    known_models: HashMap<(usize, &'a str), usize>,
    warnings: Vec<Error>,
}

/// Nodes and elements by name.
#[derive(Default)]
struct Names {
    nodes: Vec<String>,
    node_places: HashMap<String, usize>,
    elements: HashMap<String, usize>,
    globals: Vec<String>,
    /// For each frame, its prefix and what its ports are connected to.
    frames: Vec<(String, HashMap<String, Connection>)>,
    /// The ports of the subcircuits that the netlist itself uses.
    ports: Vec<Port>,
}

#[derive(Clone, Copy)]
struct Connection {
    node: usize,
    /// The port of [`Names::ports`] through which it leads there.
    port: Option<usize>,
}

impl Netlist {
    /// Expands the netlist for a temperature in degrees Celsius.
    pub fn circuit(&self, temperature: f64) -> Result<Circuit, Error> {
        let names = Names {
            nodes: vec!["0".to_string()],
            node_places: HashMap::from([("0".to_string(), 0)]),
            globals: self.globals.clone(),
            ..Names::default()
        };
        let mut flattener = Flattener {
            scopes: Scopes {
                frames: Vec::new(),
                dialect: self.dialect,
                temperature,
                seed: Cell::new(0x2545_f491_4f6c_dd1d),
            },
            netlist: self,
            counts: Vec::new(),
            cards: Vec::new(),
            names,
            elements: Vec::new(),
            extra: Vec::new(),
            models: Vec::new(),
            known_models: HashMap::new(),
            warnings: Vec::new(),
        };
        flattener.run()
    }

    /// Calculates an expression with the parameters of the netlist.
    pub(crate) fn top_number(&self, expr: &Expr) -> Result<f64, String> {
        if let Expr::Number(value) = expr {
            return Ok(*value);
        }
        let frame = Frame {
            prefix: String::new(),
            outer: None,
            user: None,
            bodies: vec![&self.body],
            given: HashMap::new(),
            known: RefCell::default(),
        };
        let scopes = Scopes {
            frames: vec![frame],
            dialect: self.dialect,
            temperature: self.temperature(),
            seed: Cell::new(1),
        };
        scopes.number(0, expr)
    }

    /// The temperature that the netlist asks for, in degrees Celsius.
    pub fn temperature(&self) -> f64 {
        let option = self.options.iter().rev().find(|o| o.name.as_deref() == Some("temp"));
        let command = self.commands.iter().rev().find_map(|statement| {
            statement.text.strip_prefix(".temp").and_then(|rest| number::word(rest.trim()))
        });
        command.or_else(|| number::word(&option?.value.text)).unwrap_or(27.0)
    }
}

/// The words and named values of an element.
struct Words<'a> {
    words: Vec<&'a Value>,
    named: Vec<(&'a str, &'a Value)>,
}

impl<'a> Words<'a> {
    fn new(items: &'a [Item]) -> Words<'a> {
        let named = items.iter().filter_map(|item| Some((item.name.as_deref()?, &item.value)));
        let words = items.iter().filter(|item| item.name.is_none()).map(|item| &item.value);
        Words { words: words.collect(), named: named.collect() }
    }

    fn named(&self, name: &str) -> Option<&'a Value> {
        self.named.iter().rev().find(|(other, _)| *other == name).map(|(_, value)| *value)
    }

    fn text(&self, at: usize) -> &'a str {
        self.words.get(at).map_or("", |word| &word.text)
    }

    /// The value written as `key=value` or as `key value`, and the place of the word after it.
    fn keyed(&self, key: &str, from: usize) -> Option<(&'a Value, usize)> {
        if let Some(value) = self.named(key) {
            return Some((value, from));
        }
        let at = (from..self.words.len()).find(|&at| self.text(at) == key)?;
        Some((self.words.get(at + 1)?, at + 2))
    }

    fn nodes(&self, count: usize) -> Result<Vec<&'a str>, String> {
        if self.words.len() < count {
            return Err(format!("{count} nodes are needed, but only {} given", self.words.len()));
        }
        Ok((0..count).map(|at| self.text(at)).collect())
    }
}

impl<'a> Flattener<'a> {
    fn run(&mut self) -> Result<Circuit, Error> {
        self.enter(None, &self.netlist.body, HashMap::new(), HashMap::new(), "", None, 1.0)?;
        let mut starts = Vec::new();
        let mut frame = 0;
        while frame < self.scopes.frames.len() {
            self.expand(frame, &mut starts)?;
            frame += 1;
        }
        for (at, (frame, card)) in self.cards.iter().enumerate() {
            let name = format!("{}{}", self.scopes.frames[*frame].prefix, card.name);
            if self.names.elements.insert(name, at).is_some() {
                let message = format!("there is another `{}`", card.name);
                return Err(Error { place: card.place.clone(), message });
            }
        }
        for at in 0..self.cards.len() {
            let (frame, card) = self.cards[at];
            let element = self.element(frame, card).map_err(|message| {
                let prefix = &self.scopes.frames[frame].prefix;
                let message = format!("{prefix}{}: {message}", card.name);
                Error { place: card.place.clone(), message }
            })?;
            self.elements.push(element);
        }
        self.elements.append(&mut self.extra);
        self.add_meters();
        let options = Words::new(&self.netlist.options);
        let mut settings = Settings::default();
        for word in options.words {
            settings.0.insert(word.text.clone(), Setting::Flag);
        }
        for (name, value) in options.named {
            let value = self.setting(0, value).unwrap_or(Setting::Text(value.text.clone()));
            settings.0.insert(name.to_string(), value);
        }
        Ok(Circuit {
            title: self.netlist.title.clone(),
            nodes: std::mem::take(&mut self.names.nodes),
            elements: std::mem::take(&mut self.elements),
            models: std::mem::take(&mut self.models),
            starts,
            options: settings,
            warnings: std::mem::take(&mut self.warnings),
            ports: std::mem::take(&mut self.names.ports),
        })
    }

    /// Adds a frame for the content of a subcircuit.
    #[allow(clippy::too_many_arguments)]
    fn enter(
        &mut self,
        user: Option<usize>,
        body: &'a Body,
        given: HashMap<&'a str, (&'a Expr, usize)>,
        ports: HashMap<&'a str, Connection>,
        name: &str,
        outer: Option<usize>,
        count: f64,
    ) -> Result<(), Error> {
        let prefix = match user {
            Some(user) => format!("{}{name}.", self.scopes.frames[user].prefix),
            None => String::new(),
        };
        let owned = ports.iter().map(|(port, to)| (port.to_string(), *to)).collect();
        self.names.frames.push((prefix.clone(), owned));
        self.counts.push(count);
        self.scopes.frames.push(Frame {
            prefix,
            outer,
            user,
            bodies: vec![body],
            given,
            known: RefCell::default(),
        });
        let frame = self.scopes.frames.len() - 1;
        let mut at = 0;
        while at < self.scopes.frames[frame].bodies.len() {
            for branches in &self.scopes.frames[frame].bodies[at].choices {
                for branch in branches {
                    let holds = match &branch.condition {
                        Some(condition) => self.scopes.number(frame, condition),
                        None => Ok(1.0),
                    };
                    let place = &branch.place;
                    if holds.map_err(|message| Error { place: place.clone(), message })? != 0.0 {
                        self.scopes.frames[frame].bodies.push(&branch.body);
                        break;
                    }
                }
            }
            at += 1;
        }
        Ok(())
    }

    /// Lists the elements of a frame and adds frames for the subcircuits it uses.
    fn expand(&mut self, frame: usize, starts: &mut Vec<Start>) -> Result<(), Error> {
        for body in self.scopes.frames[frame].bodies.clone() {
            for card in &body.cards {
                if card.name.starts_with('x') {
                    self.instance(frame, card)
                        .map_err(|message| Error { place: card.place.clone(), message })?;
                } else {
                    self.cards.push((frame, card));
                }
            }
            for start in &body.starts {
                let voltage = self.scopes.number(frame, &start.value);
                let place = &start.place;
                starts.push(Start {
                    node: self.names.node(frame, &start.node),
                    voltage: voltage.map_err(|message| Error { place: place.clone(), message })?,
                    holds: start.holds,
                });
            }
        }
        Ok(())
    }

    /// A line that uses a subcircuit.
    fn instance(&mut self, frame: usize, card: &'a Card) -> Result<(), String> {
        let mut words = Words::new(&card.items);
        words.words.retain(|word| word.text != "params:");
        let name = words.words.pop().ok_or("the subcircuit is not named")?.text.as_str();
        let (outer, subcircuit) = self
            .scopes
            .subcircuit(frame, name)
            .ok_or_else(|| format!("there is no subcircuit `{name}`"))?;
        if self.scopes.frames[frame].prefix.matches('.').count() > MAX_LEVELS {
            return Err(format!("the subcircuit `{name}` contains itself"));
        }
        let (most, least) =
            (subcircuit.ports.len() + subcircuit.optional.len(), subcircuit.ports.len());
        if !(least..=most).contains(&words.words.len()) {
            let found = words.words.len();
            return Err(format!(
                "the subcircuit `{name}` has {least} nodes, but {found} are given"
            ));
        }
        let mut ports = HashMap::new();
        let mut connect = |port: &'a str, name: &str| {
            let node = self.names.node(frame, name);
            let mut through = self.names.port(frame, name);
            if frame == 0 {
                through = Some(self.names.ports.len());
                let (user, name) = (card.name.clone(), port.to_owned());
                self.names.ports.push(Port { user, name, node, terminals: Vec::new() });
            }
            ports.insert(port, Connection { node, port: through });
        };
        for (port, node) in subcircuit.ports.iter().zip(&words.words) {
            connect(port, &node.text);
        }
        for (at, (port, node)) in subcircuit.optional.iter().enumerate() {
            connect(port, words.words.get(least + at).map_or(node.as_str(), |word| &word.text));
        }
        // Defaults are calculated where the subcircuit is, given values where it is used.
        let inner = self.scopes.frames.len();
        let mut given = HashMap::new();
        let read = |name: &str, value: &'a Value| match &value.expr {
            Ok(expr) => Ok(expr),
            Err(error) => Err(format!("`{name}`: {error}")),
        };
        for (name, value) in &subcircuit.params {
            given.insert(name.as_str(), (read(name, value)?, inner));
        }
        let mut count = self.counts[frame];
        for (name, value) in words.named {
            let expr = read(name, value)?;
            if name == "m" && !given.contains_key("m") {
                count *= self.scopes.number(frame, expr)?;
            }
            given.insert(name, (expr, frame));
        }
        self.enter(Some(frame), &subcircuit.body, given, ports, &card.name, Some(outer), count)
            .map_err(|error| error.to_string())
    }

    /// The current through an element that has no unknown for it is measured by a voltage source
    /// of 0 V in series with it.
    fn add_meters(&mut self) {
        let mut meters = HashMap::new();
        let count = self.elements.len();
        let mut wanted = Vec::new();
        for element in &self.elements {
            element.for_currents(|through| wanted.push(*through));
        }
        for through in wanted {
            let element = &mut self.elements[through];
            if element.kind.has_current() || meters.contains_key(&through) {
                continue;
            }
            let node = self.names.nodes.len();
            self.names.nodes.push(format!("{}#sense", element.name));
            let outside = std::mem::replace(&mut element.nodes[0], node);
            let meter = Element {
                name: format!("{}#sense", element.name),
                kind: Kind::VoltageSource(Source { dc: Some(0.0), ..Source::default() }),
                nodes: vec![outside, node],
                model: None,
                settings: Settings::default(),
                place: element.place.clone(),
            };
            meters.insert(through, self.elements.len());
            self.elements.push(meter);
        }
        if !meters.is_empty() {
            for element in &mut self.elements[..count] {
                element.for_currents_mut(|through| {
                    if let Some(meter) = meters.get(through) {
                        *through = *meter;
                    }
                });
            }
        }
    }

    /// A value of a model or an element.
    fn setting(&self, frame: usize, value: &Value) -> Result<Setting, String> {
        let one = |value: &Value| match &value.expr {
            Ok(Expr::Text(_)) => Ok(Setting::Text(value.text.clone())),
            Ok(expr) => match self.scopes.number(frame, expr) {
                Ok(number) => Ok(Setting::Number(number)),
                // A word, unless it was meant as an expression.
                Err(_) if matches!(expr, Expr::Name(_)) && !value.text.starts_with(['{', '\'']) => {
                    Ok(Setting::Text(value.text.clone()))
                }
                Err(error) => Err(error),
            },
            Err(_) if !value.text.starts_with(['{', '\'']) => Ok(Setting::Text(value.text.clone())),
            Err(error) => Err(error.clone()),
        };
        if value.more.is_empty() {
            return one(value);
        }
        let number = |value| match one(value)? {
            Setting::Number(number) => Ok(number),
            _ => Err(format!("`{}` is not a number", value.text)),
        };
        Ok(Setting::List(value.all().map(number).collect::<Result<_, String>>()?))
    }

    fn settings(&self, frame: usize, named: &[(&str, &Value)]) -> Result<Settings, String> {
        let mut settings = Settings::default();
        for (name, value) in named {
            let value = self.setting(frame, value).map_err(|error| format!("`{name}`: {error}"))?;
            settings.0.insert(name.to_string(), value);
        }
        if self.counts[frame] != 1.0 {
            settings.set("m", settings.or("m", 1.0) * self.counts[frame]);
        }
        Ok(settings)
    }

    fn number(&self, frame: usize, value: &Value) -> Result<f64, String> {
        self.scopes.number(frame, value.expr.as_ref().map_err(String::clone)?)
    }

    /// The model with a name, as seen from a frame.
    fn model(&mut self, frame: usize, name: &str) -> Result<usize, String> {
        let (at, model) =
            self.scopes.model(frame, name).ok_or_else(|| format!("there is no model `{name}`"))?;
        if let Some(known) = self.known_models.get(&(at, model.name.as_str())) {
            return Ok(*known);
        }
        let mut settings = Settings::default();
        let mut kind = model.kind.clone();
        if let Some(base) = &model.base {
            if *base == model.name {
                return Err(format!("the model `{name}` is based on itself"));
            }
            let base = self.model(at, base)?;
            let base = &self.models[base];
            settings = base.settings.clone();
            if kind.is_empty() {
                kind.clone_from(&base.kind);
            }
        }
        let words = Words::new(&model.items);
        for word in &words.words {
            settings.0.insert(word.text.clone(), Setting::Flag);
        }
        for (name, value) in words.named {
            if matches!(name, "dev" | "lot" | "mfg") {
                continue;
            }
            match self.setting(at, value) {
                Ok(value) => settings.0.insert(name.to_string(), value),
                Err(error) => {
                    return Err(format!("`{name}` of the model `{}`: {error}", model.name));
                }
            };
        }
        let place = model.place.clone();
        self.models.push(Model { name: model.name.clone(), kind, settings, place });
        self.known_models.insert((at, &model.name), self.models.len() - 1);
        Ok(self.models.len() - 1)
    }

    fn formula(&mut self, frame: usize, expr: &Expr) -> Result<Formula, String> {
        self.scopes.formula(frame, expr, &mut self.names)
    }

    fn element(&mut self, frame: usize, card: &'a Card) -> Result<Element, String> {
        let words = Words::new(&card.items);
        let kind = card.name.as_bytes()[0];
        match kind {
            b'r' | b'c' | b'l' => self.passive(frame, card, &words, kind),
            b'k' => self.coupling(frame, card, &words),
            b'v' | b'i' => {
                let nodes = words.nodes(2)?;
                let source = self.source(frame, &words)?;
                let kind = match kind {
                    b'v' => Kind::VoltageSource(source),
                    _ => Kind::CurrentSource(source),
                };
                self.finish(frame, card, &words, kind, &nodes, None)
            }
            b'b' => {
                let nodes = words.nodes(2)?;
                let (voltage, value) = match (words.named("v"), words.named("i")) {
                    (Some(value), _) => (true, value),
                    (None, Some(value)) => (false, value),
                    _ => return Err("neither `v=` nor `i=` is given".to_string()),
                };
                let expr = value.expr.as_ref().map_err(String::clone)?;
                self.behaviour(frame, card, &words, &nodes, expr, voltage, false)
            }
            b'e' | b'g' => self.gain(frame, card, &words, kind == b'e'),
            b'f' | b'h' => self.current_gain(frame, card, &words, kind == b'h'),
            b's' => {
                let nodes = words.nodes(4)?;
                let model = self.model(frame, words.text(4))?;
                let kind = Kind::Switch { on: words.text(5) == "on" };
                self.finish(frame, card, &words, kind, &nodes, Some(model))
            }
            b'w' => {
                let nodes = words.nodes(2)?;
                let through = self.names.element(frame, words.text(2))?;
                let model = self.model(frame, words.text(3))?;
                let kind = Kind::CurrentSwitch { through, on: words.text(4) == "on" };
                self.finish(frame, card, &words, kind, &nodes, Some(model))
            }
            b'd' => self.with_model(frame, card, &words, Kind::Diode, 2, 3),
            b'q' => self.with_model(frame, card, &words, Kind::Bipolar, 3, 5),
            b'j' | b'z' => self.with_model(frame, card, &words, Kind::JunctionFet, 3, 3),
            b'm' => self.with_model(frame, card, &words, Kind::Mosfet, 3, 7),
            b'o' => self.with_model(frame, card, &words, Kind::LossyLine, 4, 4),
            b't' => {
                let nodes = words.nodes(4)?;
                self.finish(frame, card, &words, Kind::Line, &nodes, None)
            }
            _ => Err("this kind of element is not supported yet".to_string()),
        }
    }

    fn finish(
        &mut self,
        frame: usize,
        card: &Card,
        words: &Words,
        kind: Kind,
        nodes: &[&str],
        model: Option<usize>,
    ) -> Result<Element, String> {
        // A substrate may stand in brackets.
        let plain = nodes.iter().map(|n| n.trim_start_matches('[').trim_end_matches(']'));
        for (terminal, node) in plain.clone().enumerate() {
            if let Some(port) = self.names.port(frame, node) {
                self.names.ports[port].terminals.push((self.elements.len(), terminal));
            }
        }
        let nodes = plain.map(|node| self.names.node(frame, node)).collect();
        Ok(Element {
            name: format!("{}{}", self.scopes.frames[frame].prefix, card.name),
            kind,
            nodes,
            model,
            settings: self.settings(frame, &words.named)?,
            place: card.place.clone(),
        })
    }

    /// Semiconductors: some nodes, the model, then perhaps an area and words such as `off`.
    fn with_model(
        &mut self,
        frame: usize,
        card: &Card,
        words: &Words,
        kind: Kind,
        least: usize,
        most: usize,
    ) -> Result<Element, String> {
        let last = most.min(words.words.len().saturating_sub(1));
        let count =
            (least..=last)
                .find(|&at| self.scopes.model(frame, words.text(at)).is_some())
                .ok_or_else(|| format!("there is no model `{}`", words.text(last.max(least))))?;
        let nodes = words.nodes(count)?;
        let model = self.model(frame, words.text(count))?;
        let mut element = self.finish(frame, card, words, kind, &nodes, Some(model))?;
        for word in &words.words[count + 1..] {
            match self.number(frame, word) {
                Ok(area) => element.settings.set("area", area),
                Err(_) => {
                    element.settings.0.insert(word.text.clone(), Setting::Flag);
                }
            }
        }
        Ok(element)
    }

    /// Resistors, capacitors and inductors.
    fn passive(
        &mut self,
        frame: usize,
        card: &Card,
        words: &Words,
        kind: u8,
    ) -> Result<Element, String> {
        let nodes = words.nodes(2)?;
        let name = ["r", "c", "l"][match kind {
            b'r' => 0,
            b'c' => 1,
            _ => 2,
        }];
        let mut value = words.named(name);
        let mut model = None;
        let mut flags = Vec::new();
        for word in &words.words[2..] {
            // `4k7` could also be the name of a model.
            if self.scopes.model(frame, &word.text).is_some() {
                model = Some(self.model(frame, &word.text)?);
            } else if value.is_none() {
                value = Some(word);
            } else {
                flags.push(word.text.as_str());
            }
        }
        let charge = words.named("q").filter(|_| kind == b'c');
        if let Some(expr) = charge.or(value).and_then(|value| value.expr.as_ref().ok())
            && (charge.is_some() || self.scopes.varies(frame, expr))
        {
            return self.varying_passive(frame, card, words, kind, &nodes, expr, charge.is_some());
        }
        let ideal = [Kind::Resistor, Kind::Capacitor, Kind::Inductor];
        let [resistor, capacitor, inductor] = ideal;
        let element_kind = match kind {
            b'r' => resistor,
            b'c' => capacitor,
            _ => inductor,
        };
        let mut element = self.finish(frame, card, words, element_kind, &nodes, model)?;
        if let Some(value) = value {
            let plain = number::part_value(&value.text);
            let number = match plain {
                Some(number) => number,
                None => self.number(frame, value)?,
            };
            element.settings.set(name, number);
        }
        // `tc=a,b` stands for two values.
        if let Some(list) = element.settings.list("tc").map(<[f64]>::to_vec) {
            for (name, value) in ["tc1", "tc2"].into_iter().zip(list) {
                element.settings.set(name, value);
            }
        }
        for flag in flags {
            element.settings.0.insert(flag.to_string(), Setting::Flag);
        }
        Ok(element)
    }

    /// A resistor, capacitor or inductor whose value depends on the circuit.
    #[allow(clippy::too_many_arguments)]
    fn varying_passive(
        &mut self,
        frame: usize,
        card: &Card,
        words: &Words,
        kind: u8,
        nodes: &[&str],
        value: &Expr,
        is_charge: bool,
    ) -> Result<Element, String> {
        let value = Box::new(value.clone());
        let across = Expr::Voltage(nodes[0].to_string(), Some(nodes[1].to_string()));
        let rate = |of: Expr| Box::new(Expr::Call("ddt".to_string(), vec![of]));
        let (expr, voltage) = match kind {
            b'r' => (Expr::Binary(Binary::Divide, Box::new(across), value), false),
            b'c' if is_charge => (*rate(*value), false),
            b'c' => (Expr::Binary(Binary::Multiply, value, rate(across)), false),
            _ => {
                let through = Expr::Current(card.name.clone());
                (Expr::Binary(Binary::Multiply, value, rate(through)), true)
            }
        };
        self.behaviour(frame, card, words, nodes, &expr, voltage, kind == b'r')
    }

    /// A source that follows an expression.
    #[allow(clippy::too_many_arguments)]
    fn behaviour(
        &mut self,
        frame: usize,
        card: &Card,
        words: &Words,
        nodes: &[&str],
        expr: &Expr,
        voltage: bool,
        divides: bool,
    ) -> Result<Element, String> {
        let skip = ["v", "i", "r", "c", "l", "q", "value", "vol", "cur", "table"];
        let named: Vec<_> =
            words.named.iter().filter(|(name, _)| !skip.contains(name)).copied().collect();
        let settings = self.settings(frame, &named)?;
        let temperature =
            settings.get("temp").unwrap_or(self.scopes.temperature + settings.or("dtemp", 0.0));
        let dt = temperature - 27.0;
        let mut factor = 1.0 + (settings.or("tc1", 0.0) + settings.or("tc2", 0.0) * dt) * dt;
        if divides || settings.flag("reciproctc") {
            factor = 1.0 / factor;
        }
        if !voltage {
            let count = settings.or("m", 1.0);
            factor *= if settings.flag("reciprocm") { 1.0 / count } else { count };
        }
        let scaled;
        let expr = if factor == 1.0 {
            expr
        } else {
            let factor = Box::new(Expr::Number(factor));
            scaled = Expr::Binary(Binary::Multiply, Box::new(expr.clone()), factor);
            &scaled
        };
        let formula = self.formula(frame, expr)?;
        let words = Words { words: Vec::new(), named: Vec::new() };
        let kind =
            if voltage { Kind::VoltageFormula(formula) } else { Kind::CurrentFormula(formula) };
        let mut element = self.finish(frame, card, &words, kind, nodes, None)?;
        element.settings = Settings::default();
        Ok(element)
    }

    fn coupling(&mut self, frame: usize, card: &Card, words: &Words) -> Result<Element, String> {
        let mut inductors = words.words.clone();
        let factor = match words.named("k") {
            Some(factor) => factor,
            None => inductors.pop().ok_or("the coupling factor is missing")?,
        };
        let factor = self.number(frame, factor)?;
        let find = |word: &&Value| self.names.element(frame, &word.text);
        let inductors = inductors.iter().map(find).collect::<Result<Vec<_>, _>>()?;
        let mut elements = Vec::new();
        for (at, &a) in inductors.iter().enumerate() {
            for &b in &inductors[at + 1..] {
                let kind = Kind::Coupling { inductors: [a, b], factor };
                elements.push(self.finish(frame, card, words, kind, &[], None)?);
            }
        }
        let mut elements = elements.into_iter();
        let first = elements.next().ok_or("two inductors are needed")?;
        self.extra.extend(elements);
        Ok(first)
    }

    /// Voltage controlled sources, E and G.
    fn gain(
        &mut self,
        frame: usize,
        card: &Card,
        words: &Words,
        voltage: bool,
    ) -> Result<Element, String> {
        let nodes = words.nodes(2)?;
        let keys = ["value", if voltage { "vol" } else { "cur" }];
        for key in keys {
            if let Some((value, _)) = words.keyed(key, 2) {
                let expr = value.expr.as_ref().map_err(String::clone)?;
                return self.behaviour(frame, card, words, &nodes, expr, voltage, false);
            }
        }
        let numbers = |from: usize| -> Result<Vec<f64>, String> {
            words.words[from..].iter().map(|word| self.number(frame, word)).collect()
        };
        match words.text(2) {
            "table" => {
                let expr = words.words.get(3).ok_or("the table has no input")?;
                let expr = expr.expr.as_ref().map_err(String::clone)?.clone();
                let points = numbers(4)?.as_chunks().0.iter().map(|&[x, y]| (x, y)).collect();
                let count = words.named("m").map_or(Ok(1.0), |m| self.number(frame, m))?;
                let count = if voltage { 1.0 } else { count * self.counts[frame] };
                let mut table = Table::new(points, Ends::Hold, 0.1)?;
                for point in &mut table.points {
                    point.1 *= count;
                }
                let formula = self.scopes.table(frame, &expr, table, &mut self.names)?;
                let kind = match voltage {
                    true => Kind::VoltageFormula(formula),
                    false => Kind::CurrentFormula(formula),
                };
                self.finish(frame, card, &Words::new(&[]), kind, &nodes, None)
            }
            "poly" => {
                let count = numbers(3)?.first().map_or(0, |count| *count as usize);
                let end = 4 + 2 * count;
                if count == 0 || words.words.len() <= end {
                    return Err("the polynomial has no factors".to_string());
                }
                let factors = numbers(end)?;
                let mut expr_inputs = Vec::new();
                for at in 0..count {
                    let [a, b] = [0, 1].map(|i| words.text(4 + 2 * at + i).to_string());
                    expr_inputs.push(Expr::Voltage(a, Some(b)));
                }
                self.polynomial(frame, card, words, &nodes, &expr_inputs, &factors, voltage)
            }
            "laplace" | "freq" | "chebyshev" => {
                Err(format!("`{}` is not supported yet", words.text(2)))
            }
            _ => {
                let skip = usize::from(matches!(words.text(2), "vcvs" | "vccs"));
                let gain = words.words.get(4 + skip).ok_or("the gain is missing")?;
                let gain = self.number(frame, gain)?;
                let nodes = [nodes[0], nodes[1], words.text(2 + skip), words.text(3 + skip)];
                let kind = match voltage {
                    true => Kind::VoltageByVoltage { gain },
                    false => Kind::CurrentByVoltage { gain },
                };
                self.finish(frame, card, words, kind, &nodes, None)
            }
        }
    }

    /// Current controlled sources, F and H.
    fn current_gain(
        &mut self,
        frame: usize,
        card: &Card,
        words: &Words,
        voltage: bool,
    ) -> Result<Element, String> {
        let nodes = words.nodes(2)?;
        if words.text(2) == "poly" {
            let count = words.words.get(3).ok_or("the number of inputs is missing")?;
            let count = self.number(frame, count)? as usize;
            if count == 0 || words.words.len() <= 4 + count {
                return Err("the polynomial has no factors".to_string());
            }
            let inputs: Vec<_> =
                (0..count).map(|at| Expr::Current(words.text(4 + at).to_string())).collect();
            let factors = words.words[4 + count..].iter().map(|word| self.number(frame, word));
            let factors = factors.collect::<Result<Vec<_>, _>>()?;
            return self.polynomial(frame, card, words, &nodes, &inputs, &factors, voltage);
        }
        let skip = usize::from(matches!(words.text(2), "cccs" | "ccvs"));
        let through = self.names.element(frame, words.text(2 + skip))?;
        let gain = words.words.get(3 + skip).ok_or("the gain is missing")?;
        let gain = self.number(frame, gain)?;
        let kind = match voltage {
            true => Kind::VoltageByCurrent { through, gain },
            false => Kind::CurrentByCurrent { through, gain },
        };
        self.finish(frame, card, words, kind, &nodes, None)
    }

    #[allow(clippy::too_many_arguments)]
    fn polynomial(
        &mut self,
        frame: usize,
        card: &Card,
        words: &Words,
        nodes: &[&str],
        inputs: &[Expr],
        factors: &[f64],
        voltage: bool,
    ) -> Result<Element, String> {
        let expr = polynomial(inputs, factors);
        self.behaviour(frame, card, words, nodes, &expr, voltage, false)
    }

    /// The values of an independent source.
    fn source(&self, frame: usize, words: &Words) -> Result<Source, String> {
        let mut source = Source::default();
        let mut at = 2;
        let number = |at: usize| words.words.get(at).and_then(|w| self.number(frame, w).ok());
        if let Some(value) = words.named("dc") {
            source.dc = Some(self.number(frame, value)?);
        }
        if let Some(value) = words.named("ac") {
            let list = value.all().map(|value| self.number(frame, value));
            let list = list.collect::<Result<Vec<_>, _>>()?;
            source.ac = Some((list[0], list.get(1).copied().unwrap_or(0.0)));
        }
        while at < words.words.len() {
            let word = words.words[at];
            at += 1;
            let shape = match word.text.as_str() {
                "dc" => {
                    if let Some(value) = number(at) {
                        source.dc = Some(value);
                        at += 1;
                    }
                    continue;
                }
                "ac" => {
                    let magnitude = number(at);
                    let phase = magnitude.and_then(|_| number(at + 1));
                    at += usize::from(magnitude.is_some()) + usize::from(phase.is_some());
                    source.ac = Some((magnitude.unwrap_or(1.0), phase.unwrap_or(0.0)));
                    continue;
                }
                "pulse" => Shape::Pulse,
                "sin" | "sine" => Shape::Sine,
                "exp" => Shape::Exponential,
                "sffm" => Shape::Sffm,
                "am" => Shape::Am,
                "pwl" => Shape::Points,
                "trnoise" => Shape::Noise,
                "trrandom" => Shape::Random,
                "external" | "distof1" | "distof2" | "portnum" | "z0" => {
                    return Err(format!("`{}` is not supported", word.text));
                }
                _ => {
                    // A number that stands alone is the constant value.
                    source.dc = Some(self.number(frame, word)?);
                    continue;
                }
            };
            let mut args = Vec::new();
            while let Some(value) = words.words.get(at) {
                match self.number(frame, value) {
                    Ok(value) => args.push(value),
                    Err(_) if matches!(value.text.as_str(), "ac" | "dc") => break,
                    Err(error) => return Err(error),
                }
                at += 1;
            }
            let named = |name| words.named(name).map(|v| self.number(frame, v)).transpose();
            let (repeat, delay) = (named("r")?, named("td")?.unwrap_or(0.0));
            source.wave = Some(Wave { shape, args, repeat, delay });
        }
        Ok(source)
    }
}

impl Element {
    /// Calls `f` for each element whose current this one uses.
    fn for_currents(&self, mut f: impl FnMut(&usize)) {
        match &self.kind {
            Kind::VoltageByCurrent { through, .. }
            | Kind::CurrentByCurrent { through, .. }
            | Kind::CurrentSwitch { through, .. } => f(through),
            Kind::VoltageFormula(formula) | Kind::CurrentFormula(formula) => {
                for input in &formula.inputs {
                    if let Input::Current(through) = input {
                        f(through);
                    }
                }
            }
            _ => {}
        }
    }

    fn for_currents_mut(&mut self, mut f: impl FnMut(&mut usize)) {
        match &mut self.kind {
            Kind::VoltageByCurrent { through, .. }
            | Kind::CurrentByCurrent { through, .. }
            | Kind::CurrentSwitch { through, .. } => f(through),
            Kind::VoltageFormula(formula) | Kind::CurrentFormula(formula) => {
                for input in &mut formula.inputs {
                    if let Input::Current(through) = input {
                        f(through);
                    }
                }
            }
            _ => {}
        }
    }
}

impl Kind {
    /// Whether the current through the element is one of the unknowns.
    pub fn has_current(&self) -> bool {
        matches!(
            self,
            Kind::VoltageSource(_)
                | Kind::Inductor
                | Kind::VoltageFormula(_)
                | Kind::VoltageByVoltage { .. }
                | Kind::VoltageByCurrent { .. }
        )
    }
}

impl Names {
    /// The node with a name, as seen from a frame. It is made if it is new.
    fn node(&mut self, frame: usize, name: &str) -> usize {
        let (prefix, ports) = &self.frames[frame];
        if let Some(to) = ports.get(name) {
            return to.node;
        }
        let full = match name {
            "0" | "gnd" | "gnd!" => return 0,
            _ if self.globals.iter().any(|global| global == name) => name.to_string(),
            // PSpice's own global nodes.
            _ if name.starts_with("$g_") => name.to_string(),
            _ => format!("{prefix}{name}"),
        };
        *self.node_places.entry(full).or_insert_with_key(|full| {
            self.nodes.push(full.clone());
            self.nodes.len() - 1
        })
    }

    /// The port of the netlist's own subcircuits through which a node is connected.
    fn port(&self, frame: usize, name: &str) -> Option<usize> {
        self.frames[frame].1.get(name)?.port
    }

    /// The element with a name, as seen from a frame.
    fn element(&self, frame: usize, name: &str) -> Result<usize, String> {
        let find = |name: &str| self.elements.get(name).copied();
        find(&format!("{}{name}", self.frames[frame].0))
            .or_else(|| find(name))
            // ngspice writes `v.xu1.v1` for what is `xu1.v1` here.
            .or_else(|| find(name.split_once('.')?.1))
            .ok_or_else(|| format!("there is no element `{name}`"))
    }
}

impl Quantities for Names {
    fn voltage(&mut self, frame: usize, node: &str) -> Input {
        Input::Voltage(self.node(frame, node))
    }

    fn current(&mut self, frame: usize, element: &str) -> Result<Input, String> {
        self.element(frame, element).map(Input::Current)
    }
}
