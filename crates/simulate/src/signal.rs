//! What to show of a simulation: `V(/out)`, `I(R1)`, `P(U1)`, and formulas such as
//! `db(V(/out)/V(/in))`.

use crate::circuit::Circuit;
use crate::nodes::node_name;
use crate::unit::Unit;
use ecad_sim::{Complex, Probe, Samples};
use ecad_spice::{Analysis, Binary, Expr};
use std::collections::HashMap;

/// A pin of a part in the simulated circuit.
struct Contact {
    /// What the model calls it.
    pin: String,
    /// Index into [`ecad_spice::Circuit::nodes`].
    node: usize,
    /// The elements it leads to, with the terminal of each.
    terminals: Vec<(usize, usize)>,
}

/// Finds what the names in signals stand for.
pub(crate) struct Finder<'a> {
    circuit: &'a Circuit,
    analysis: &'a Analysis,
    /// All in small letters.
    nodes: HashMap<&'a str, usize>,
    elements: HashMap<&'a str, usize>,
    ports: HashMap<&'a str, Vec<&'a ecad_spice::Port>>,
    items: HashMap<String, usize>,
    /// What to record.
    pub probes: Vec<Probe>,
    places: HashMap<Probe, usize>,
}

/// A signal that is ready to be worked out.
pub(crate) struct Signal {
    expr: Expr,
    leaves: Vec<Leaf>,
}

enum Leaf {
    /// Time, frequency or the swept value.
    Axis,
    /// Probes with a factor for each, added up.
    Sum(Vec<(usize, f64)>, Unit),
    /// Voltages, and the currents that belong to each.
    Power(Vec<(usize, Vec<usize>)>),
}

impl<'a> Finder<'a> {
    pub fn new(
        circuit: &'a Circuit,
        expanded: &'a ecad_spice::Circuit,
        analysis: &'a Analysis,
    ) -> Finder<'a> {
        let mut ports: HashMap<&str, Vec<_>> = HashMap::new();
        for port in &expanded.ports {
            ports.entry(&port.user).or_default().push(port);
        }
        let mut items = HashMap::new();
        for (i, item) in circuit.items.iter().enumerate() {
            items.insert(item.name.to_lowercase(), i);
        }
        for (i, item) in circuit.items.iter().enumerate() {
            items.entry(item.reference.to_lowercase()).or_insert(i);
        }
        let nodes = expanded.nodes.iter().enumerate();
        let elements = expanded.elements.iter().enumerate();
        Finder {
            circuit,
            analysis,
            nodes: nodes.map(|(i, name)| (name.as_str(), i)).collect(),
            elements: elements.map(|(i, element)| (element.name.as_str(), i)).collect(),
            ports,
            items,
            probes: Vec::new(),
            places: HashMap::new(),
        }
    }

    /// All signals that parts and nets of the schematic have.
    pub fn all(&self) -> Vec<String> {
        let mut nets: Vec<&str> = Vec::new();
        for (_, net) in self.circuit.items.iter().flat_map(|item| &item.nodes) {
            let is_real = !net.starts_with("unconnected-_") && !net.starts_with("NC-");
            if is_real && self.node(net).is_some_and(|node| node != 0) {
                nets.push(net);
            }
        }
        nets.sort_by(|a, b| ecad_schematic::natural_order(a, b));
        nets.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        let mut all: Vec<String> = nets.into_iter().map(|net| format!("V({net})")).collect();
        let mut powers = Vec::new();
        let mut items: Vec<usize> = (0..self.circuit.items.len()).collect();
        let name = |i: usize| &self.circuit.items[i].reference;
        items.sort_by(|&a, &b| ecad_schematic::natural_order(name(a), name(b)));
        for i in items {
            let (contacts, name) = (self.contacts(i), name(i));
            if contacts.len() == 2 {
                all.push(format!("I({name})"));
            } else {
                all.extend(contacts.iter().map(|contact| format!("I({name}:{})", contact.pin)));
            }
            let has_power = !matches!(self.analysis, Analysis::SmallSignal { .. });
            if has_power && contacts.len() >= 2 {
                powers.push(format!("P({name})"));
            }
        }
        all.extend(powers);
        all
    }

    fn node(&self, name: &str) -> Option<usize> {
        let name = name.to_lowercase();
        match name.as_str() {
            "0" | "gnd" => Some(0),
            name => self.nodes.get(name).copied(),
        }
    }

    /// A node by its name in the netlist or by the name of its net.
    fn net(&self, name: &str) -> Option<usize> {
        let name = name.trim().trim_matches('"');
        let net = node_name(name);
        self.node(name).or_else(|| self.node(&net)).or_else(|| self.node(&format!("/{net}")))
    }

    /// The pins of a part in the order in which the netlist has them.
    fn contacts(&self, item: usize) -> Vec<Contact> {
        let item = &self.circuit.items[item];
        let name = item.name.to_lowercase();
        let nodes = item.nodes_in_order();
        let pins = item.model.pins_in_order();
        let ports = self.ports.get(name.as_str());
        let element = self.elements.get(name.as_str());
        let contact = |(i, (node, pin)): (usize, (&String, &&crate::Pin))| {
            let terminals = match (ports, element) {
                (Some(ports), _) => ports.get(i)?.terminals.clone(),
                (None, element) => vec![(*element?, i)],
            };
            Some(Contact { pin: pin.name.clone(), node: self.node(node)?, terminals })
        };
        nodes.iter().zip(&pins).enumerate().filter_map(contact).collect()
    }

    fn probe(&mut self, probe: Probe) -> usize {
        *self.places.entry(probe).or_insert_with(|| {
            self.probes.push(probe);
            self.probes.len() - 1
        })
    }

    fn currents(&mut self, terminals: &[(usize, usize)]) -> Vec<usize> {
        let probe = |&(element, terminal)| self.probe(Probe::Current { element, terminal });
        terminals.iter().map(probe).collect()
    }

    /// The part and the pin in `U1` or `U1:out`.
    fn part(&self, name: &str) -> Option<(usize, Option<usize>)> {
        let name = name.trim().trim_matches('"').to_lowercase();
        if let Some(&item) = self.items.get(&name) {
            return Some((item, None));
        }
        let (part, pin) = name.rsplit_once(':')?;
        let item = *self.items.get(part)?;
        let pins = self.circuit.items[item].model.pins_in_order();
        let by_name = pins.iter().position(|p| p.name.to_lowercase() == pin);
        let place = by_name.or_else(|| pins.iter().position(|p| p.number.to_lowercase() == pin))?;
        Some((item, Some(place)))
    }

    /// The element with a name in the netlist, such as `xu1.r3`. ngspice says `r.xu1.r3`.
    fn element(&self, name: &str) -> Option<usize> {
        let name = name.trim().to_lowercase();
        let other = || name.split_once('.').and_then(|(_, name)| self.elements.get(name));
        self.elements.get(name.as_str()).or_else(other).copied()
    }

    fn voltage(&mut self, text: &str) -> Result<Leaf, String> {
        let mut parts: Vec<(usize, f64)> = Vec::new();
        if let Some(node) = self.net(text) {
            parts.push((node, 1.0));
        } else if let Some((a, b)) = text.split_once(',') {
            let find =
                |name: &str| self.net(name).ok_or_else(|| format!("there is no net `{name}`"));
            parts.extend([(find(a)?, 1.0), (find(b)?, -1.0)]);
        } else {
            let (item, pin) = self.part(text).ok_or_else(|| format!("there is no net `{text}`"))?;
            match (&self.contacts(item)[..], pin) {
                (contacts, Some(pin)) if pin < contacts.len() => {
                    parts.push((contacts[pin].node, 1.0))
                }
                // Across a part, from its first pin to its second, as its current flows.
                ([a, b], None) => parts.extend([(a.node, 1.0), (b.node, -1.0)]),
                _ => return Err(format!("`{text}` needs a pin, as in `V({text}:1)`")),
            }
        }
        parts.retain(|(node, _)| *node != 0);
        let probe = |(node, sign)| (self.probe(Probe::Voltage(node)), sign);
        Ok(Leaf::Sum(parts.into_iter().map(probe).collect(), Unit::VOLT))
    }

    fn current(&mut self, text: &str) -> Result<Leaf, String> {
        let missing = || format!("there is no part `{text}`");
        let terminals = match self.part(text) {
            Some((item, pin)) => {
                let mut contacts = self.contacts(item);
                let pin = pin.unwrap_or(0);
                if pin >= contacts.len() {
                    return Err(format!("the current of `{text}` is not known"));
                }
                contacts.swap_remove(pin).terminals
            }
            None => vec![(self.element(text).ok_or_else(missing)?, 0)],
        };
        let probes = self.currents(&terminals);
        Ok(Leaf::Sum(probes.into_iter().map(|probe| (probe, 1.0)).collect(), Unit::AMPERE))
    }

    fn power(&mut self, text: &str) -> Result<Leaf, String> {
        if matches!(self.analysis, Analysis::SmallSignal { .. }) {
            return Err("small signals have no power".to_owned());
        }
        let Some((item, _)) = self.part(text) else {
            let element = self.element(text).ok_or_else(|| format!("there is no part `{text}`"))?;
            return Ok(Leaf::Sum(vec![(self.probe(Probe::Power(element)), 1.0)], Unit::WATT));
        };
        let contacts = self.contacts(item);
        if contacts.is_empty() {
            return Err(format!("the power of `{text}` is not known"));
        }
        let contacts = contacts.into_iter().filter(|contact| contact.node != 0);
        let parts = contacts.map(|contact| {
            (self.probe(Probe::Voltage(contact.node)), self.currents(&contact.terminals))
        });
        Ok(Leaf::Power(parts.collect()))
    }

    /// Reads a signal, and has all recorded that it needs.
    pub fn read(&mut self, text: &str) -> Result<Signal, String> {
        let mut leaves = Vec::new();
        // Names of nets may hold any character, so each of them becomes a plain word.
        let mut plain = String::new();
        let mut put = |plain: &mut String, leaf: Leaf| {
            plain.push_str(&format!("leaf{}", leaves.len()));
            leaves.push(leaf);
        };
        let is_name =
            |c: char| c.is_alphanumeric() || matches!(c, '_' | '.' | '#' | '$' | '@' | ':');
        let mut rest = text;
        while let Some(first) = rest.chars().next() {
            if first.is_ascii_digit() || first == '.' {
                // A number with its prefix or exponent: `1.5e-3`, `10k`.
                let mut last = ' ';
                let end = rest.find(|c: char| {
                    let goes_on = matches!(c, '+' | '-') && matches!(last, 'e' | 'E');
                    last = c;
                    !(c.is_ascii_alphanumeric() || c == '.' || goes_on)
                });
                let (number, after) = rest.split_at(end.unwrap_or(rest.len()));
                plain.push_str(number);
                rest = after;
                continue;
            }
            if !is_name(first) || first == ':' {
                plain.push(first);
                rest = &rest[first.len_utf8()..];
                continue;
            }
            let end = rest.find(|c: char| !is_name(c)).unwrap_or(rest.len());
            // The colon of `a ? b : c` stands free.
            let end = end - rest[..end].len() + rest[..end].trim_end_matches(':').len();
            let (word, after) = rest.split_at(end);
            let name = word.to_lowercase();
            rest = after;
            let Some(inside) = after.trim_start().strip_prefix('(') else {
                let leaf = match name.as_str() {
                    "time" | "frequency" | "freq" | "hertz" => Leaf::Axis,
                    "pi" | "e" => {
                        plain.push_str(&name);
                        continue;
                    }
                    // ngspice's own names.
                    name => match (name.strip_suffix(":power"), name.strip_suffix("#branch")) {
                        (Some(part), _) => self.power(part)?,
                        (_, Some(part)) => self.current(part)?,
                        _ if name.contains(':') => self.current(name)?,
                        _ => self.voltage(name)?,
                    },
                };
                put(&mut plain, leaf);
                continue;
            };
            // `vdb(out)` is short for `db(v(out))`.
            let kind = name.get(..1).unwrap_or("");
            let function = match name.get(1..).unwrap_or("") {
                "" if matches!(kind, "v" | "i" | "p") => Some(""),
                "db" if kind != "p" => Some("db"),
                "m" => Some("mag"),
                "p" => Some("ph"),
                "r" => Some("real"),
                "i" => Some("imag"),
                _ => None,
            };
            let Some(function) = function.filter(|f| f.is_empty() || matches!(kind, "v" | "i"))
            else {
                plain.push_str(&name);
                continue;
            };
            let mut depth = 1;
            let end = inside.char_indices().find(|(_, c)| {
                depth += i32::from(*c == '(') - i32::from(*c == ')');
                depth == 0
            });
            let (end, _) = end.ok_or_else(|| format!("a bracket after `{word}` is not closed"))?;
            let leaf = match kind {
                "v" => self.voltage(&inside[..end])?,
                "i" => self.current(&inside[..end])?,
                _ => self.power(&inside[..end])?,
            };
            plain.push_str(function);
            plain.push('(');
            put(&mut plain, leaf);
            plain.push(')');
            rest = &inside[end + 1..];
        }
        Ok(Signal { expr: Expr::parse(&plain)?, leaves })
    }
}

/// Values for all points, or one that is always the same.
#[derive(Clone, Debug, PartialEq)]
enum Data {
    Fixed(f64),
    Real(Vec<f64>),
    Complex(Vec<Complex>),
}

/// What the values of signals belong to.
pub(crate) struct Axis<'a> {
    pub values: &'a [f64],
    pub unit: Unit,
    /// After how many points the axis starts again, if there is a second sweep.
    pub run: usize,
}

impl Signal {
    /// Works out the values from what was recorded.
    pub fn values(&self, axis: &Axis, recorded: &[Samples]) -> Result<(Samples, Unit), String> {
        let (data, unit) = self.eval(&self.expr, axis, recorded)?;
        let samples = match data {
            Data::Fixed(value) => Samples::Real(vec![value; axis.values.len()]),
            Data::Real(values) => Samples::Real(values),
            Data::Complex(values) => Samples::Complex(values),
        };
        Ok((samples, unit))
    }

    fn eval(&self, expr: &Expr, axis: &Axis, of: &[Samples]) -> Result<(Data, Unit), String> {
        let eval = |expr: &Expr| self.eval(expr, axis, of);
        Ok(match expr {
            Expr::Number(value) => (Data::Fixed(*value), Unit::NONE),
            Expr::Name(name) => match name.strip_prefix("leaf").and_then(|n| n.parse().ok()) {
                Some(leaf) => {
                    self.leaf(&self.leaves[usize::min(leaf, self.leaves.len() - 1)], axis, of)
                }
                None => match name.as_str() {
                    "pi" => (Data::Fixed(std::f64::consts::PI), Unit::NONE),
                    _ => (Data::Fixed(std::f64::consts::E), Unit::NONE),
                },
            },
            Expr::Negate(a) => {
                let (a, unit) = eval(a)?;
                (a.map(|a| -a, |a| -a), unit)
            }
            Expr::Not(a) => (eval(a)?.0.real("!")?.map_real(|a| f64::from(a == 0.0)), Unit::NONE),
            Expr::Binary(op, a, b) => {
                let ((a, first), (b, second)) = (eval(a)?, eval(b)?);
                binary(*op, a, b, first, second)?
            }
            Expr::Choice(parts) => {
                let [when, a, b] = [&parts[0], &parts[1], &parts[2]].map(eval);
                let ((when, _), (a, unit), (b, _)) = (when?, a?, b?);
                let (when, a, b) = (when.real("?")?, a.real("?")?, b.real("?")?);
                // Where the condition fails, `a` is replaced by `b`.
                let count = axis.values.len();
                let pick = |i| if when.at(i) != 0.0 { a.at(i) } else { b.at(i) };
                (Data::Real((0..count).map(pick).collect()), unit)
            }
            Expr::Call(name, args) => {
                let args = args.iter().map(eval).collect::<Result<Vec<_>, _>>()?;
                call(name, args, axis)?
            }
            Expr::Voltage(..) | Expr::Current(_) | Expr::Text(_) => {
                return Err("this formula cannot be read".to_owned());
            }
        })
    }

    fn leaf(&self, leaf: &Leaf, axis: &Axis, of: &[Samples]) -> (Data, Unit) {
        let sum = |parts: &[(usize, f64)]| match parts.first().map(|(probe, _)| &of[*probe]) {
            Some(Samples::Complex(first)) => {
                let mut sum = vec![Complex::default(); first.len()];
                for (probe, factor) in parts {
                    let Samples::Complex(values) = &of[*probe] else { continue };
                    for (sum, value) in sum.iter_mut().zip(values) {
                        *sum += Complex::new(value.re * factor, value.im * factor);
                    }
                }
                Data::Complex(sum)
            }
            _ => {
                let mut sum = vec![0.0; axis.values.len()];
                for (probe, factor) in parts {
                    let Samples::Real(values) = &of[*probe] else { continue };
                    sum.iter_mut().zip(values).for_each(|(sum, value)| *sum += value * factor);
                }
                Data::Real(sum)
            }
        };
        match leaf {
            Leaf::Axis => (Data::Real(axis.values.to_vec()), axis.unit),
            Leaf::Sum(parts, unit) => (sum(parts), *unit),
            Leaf::Power(parts) => {
                let mut total = Data::Fixed(0.0);
                for (voltage, currents) in parts {
                    let currents: Vec<(usize, f64)> = currents.iter().map(|&i| (i, 1.0)).collect();
                    let power =
                        sum(&[(*voltage, 1.0)]).with(sum(&currents), |v, i| v * i, |v, i| v * i);
                    total = total.with(power, |a, b| a + b, |a, b| a + b);
                }
                (total, Unit::WATT)
            }
        }
    }
}

impl Data {
    /// A value of real data. Complex data has none.
    fn at(&self, i: usize) -> f64 {
        match self {
            Data::Fixed(value) => *value,
            Data::Real(values) => values[i],
            Data::Complex(_) => f64::NAN,
        }
    }

    fn real(self, of: &str) -> Result<Data, String> {
        match self {
            Data::Complex(_) => Err(format!("`{of}` needs real values, such as `mag(...)`")),
            data => Ok(data),
        }
    }

    fn map_real(self, f: impl Fn(f64) -> f64) -> Data {
        self.map(f, |c| c)
    }

    fn map(self, real: impl Fn(f64) -> f64, complex: impl Fn(Complex) -> Complex) -> Data {
        match self {
            Data::Fixed(value) => Data::Fixed(real(value)),
            Data::Real(values) => Data::Real(values.into_iter().map(real).collect()),
            Data::Complex(values) => Data::Complex(values.into_iter().map(complex).collect()),
        }
    }

    /// Turns complex values into real ones.
    fn flat(self, real: impl Fn(f64) -> f64, complex: impl Fn(Complex) -> f64) -> Data {
        match self {
            Data::Complex(values) => Data::Real(values.into_iter().map(complex).collect()),
            data => data.map(real, |c| c),
        }
    }

    fn with(
        self,
        other: Data,
        real: impl Fn(f64, f64) -> f64,
        complex: impl Fn(Complex, Complex) -> Complex,
    ) -> Data {
        match (self, other) {
            (Data::Fixed(a), Data::Fixed(b)) => Data::Fixed(real(a, b)),
            (Data::Fixed(a), Data::Real(b)) => {
                Data::Real(b.into_iter().map(|b| real(a, b)).collect())
            }
            (Data::Real(a), Data::Fixed(b)) => {
                Data::Real(a.into_iter().map(|a| real(a, b)).collect())
            }
            (Data::Real(a), Data::Real(b)) => {
                Data::Real(a.into_iter().zip(b).map(|(a, b)| real(a, b)).collect())
            }
            (Data::Complex(a), Data::Complex(b)) => {
                Data::Complex(a.into_iter().zip(b).map(|(a, b)| complex(a, b)).collect())
            }
            (Data::Complex(a), b) => {
                let b = |i| if let Data::Fixed(b) = b { b } else { b.at(i) }.into();
                Data::Complex(a.into_iter().enumerate().map(|(i, a)| complex(a, b(i))).collect())
            }
            (a, Data::Complex(b)) => {
                let a = |i| if let Data::Fixed(a) = a { a } else { a.at(i) }.into();
                Data::Complex(b.into_iter().enumerate().map(|(i, b)| complex(a(i), b)).collect())
            }
        }
    }
}

fn power(a: Complex, b: Complex) -> Complex {
    if a == Complex::default() {
        return Complex::from(if b == Complex::default() { 1.0 } else { 0.0 });
    }
    exp(b * ln(a))
}

fn ln(a: Complex) -> Complex {
    Complex::new(a.magnitude().ln(), a.im.atan2(a.re))
}

fn exp(a: Complex) -> Complex {
    Complex::polar(a.re.exp(), a.im.to_degrees())
}

fn binary(op: Binary, a: Data, b: Data, first: Unit, second: Unit) -> Result<(Data, Unit), String> {
    // A plain number takes the unit of what it is added to.
    let same = if matches!(a, Data::Fixed(_)) { second } else { first };
    let holds = |test: fn(f64, f64) -> bool| move |a: f64, b: f64| f64::from(test(a, b));
    let test = |f: fn(f64, f64) -> bool, a: Data, b: Data| {
        let (a, b) = (a.real("a comparison")?, b.real("a comparison")?);
        Ok::<_, String>((a.with(b, holds(f), |a, _| a), Unit::NONE))
    };
    Ok(match op {
        Binary::Add => (a.with(b, |a, b| a + b, |a, b| a + b), same),
        Binary::Subtract => (a.with(b, |a, b| a - b, |a, b| a - b), same),
        Binary::Multiply => (a.with(b, |a, b| a * b, |a, b| a * b), first.times(second, 1)),
        Binary::Divide => (a.with(b, |a, b| a / b, |a, b| a / b), first.times(second, -1)),
        Binary::DivideWhole => {
            (a.real("\\")?.with(b.real("\\")?, |a, b| (a / b).trunc(), |a, _| a), Unit::NONE)
        }
        Binary::Remainder => (a.real("%")?.with(b.real("%")?, |a, b| a % b, |a, _| a), first),
        Binary::Power => {
            let unit = match b {
                Data::Fixed(b) if b.fract() == 0.0 && b.abs() < 8.0 => {
                    Unit::NONE.times(first, b as i8)
                }
                _ => Unit::NONE,
            };
            (a.with(b, f64::powf, power), unit)
        }
        Binary::Or => test(|a, b| a != 0.0 || b != 0.0, a, b)?,
        Binary::And => test(|a, b| a != 0.0 && b != 0.0, a, b)?,
        Binary::Equal => test(|a, b| a == b, a, b)?,
        Binary::NotEqual => test(|a, b| a != b, a, b)?,
        Binary::Less => test(|a, b| a < b, a, b)?,
        Binary::LessEqual => test(|a, b| a <= b, a, b)?,
        Binary::Greater => test(|a, b| a > b, a, b)?,
        Binary::GreaterEqual => test(|a, b| a >= b, a, b)?,
    })
}

fn decibel(size: f64) -> f64 {
    20.0 * size.max(1e-300).log10()
}

fn call(name: &str, mut args: Vec<(Data, Unit)>, axis: &Axis) -> Result<(Data, Unit), String> {
    let wrong = |count: usize| format!("`{name}` needs {count} values");
    if matches!(name, "min" | "max" | "atan2" | "pow" | "pwr" | "hypot") {
        let [(a, unit), (b, _)] = <[_; 2]>::try_from(args).map_err(|_| wrong(2))?;
        let f = match name {
            "min" => f64::min,
            "max" => f64::max,
            "atan2" => f64::atan2,
            "hypot" => f64::hypot,
            "pow" => |a: f64, b: f64| a.abs().powf(b),
            _ => |a: f64, b: f64| a.abs().powf(b).copysign(a),
        };
        let unit = if matches!(name, "min" | "max" | "hypot") { unit } else { Unit::NONE };
        return Ok((a.real(name)?.with(b.real(name)?, f, |a, _| a), unit));
    }
    let (a, unit) = match args.pop() {
        Some(arg) if args.is_empty() => arg,
        _ => return Err(wrong(1)),
    };
    let real =
        |a: Data, f: fn(f64) -> f64| Ok::<_, String>((a.real(name)?.map_real(f), Unit::NONE));
    let count = axis.values.len();
    let all = |a: &Data| (0..count).map(|i| a.at(i)).collect::<Vec<f64>>();
    let runs = || (0..count).step_by(axis.run.max(1)).map(|at| at..(at + axis.run).min(count));
    Ok(match name {
        // Signals in brackets.
        "" => (a, unit),
        "abs" | "mag" | "magnitude" => (a.flat(f64::abs, Complex::magnitude), unit),
        "db" => (a.flat(|a| decibel(a.abs()), |a| decibel(a.magnitude())), Unit::Decibel),
        "ph" | "phase" => {
            (a.flat(|a| if a < 0.0 { 180.0 } else { 0.0 }, Complex::phase), Unit::Degree)
        }
        // The phase without jumps.
        "cph" | "unwrap" => {
            let mut values = all(&a.flat(|a| if a < 0.0 { 180.0 } else { 0.0 }, Complex::phase));
            for i in 1..values.len() {
                values[i] -= 360.0 * ((values[i] - values[i - 1]) / 360.0).round();
            }
            (Data::Real(values), Unit::Degree)
        }
        "real" | "re" => (a.flat(|a| a, |a| a.re), unit),
        "imag" | "im" | "img" => (a.flat(|_| 0.0, |a| a.im), unit),
        "conj" => (a.map(|a| a, |a| Complex::new(a.re, -a.im)), unit),
        "sqrt" => (a.map(f64::sqrt, |a| power(a, 0.5.into())), Unit::NONE),
        "exp" => (a.map(f64::exp, exp), Unit::NONE),
        "ln" => (a.map(f64::ln, ln), Unit::NONE),
        "log" | "log10" => {
            let scale = Complex::from(std::f64::consts::LOG10_E);
            (a.map(f64::log10, |a| ln(a) * scale), Unit::NONE)
        }
        "sin" => real(a, f64::sin)?,
        "cos" => real(a, f64::cos)?,
        "tan" => real(a, f64::tan)?,
        "asin" => real(a, f64::asin)?,
        "acos" => real(a, f64::acos)?,
        "atan" => real(a, f64::atan)?,
        "sinh" => real(a, f64::sinh)?,
        "cosh" => real(a, f64::cosh)?,
        "tanh" => real(a, f64::tanh)?,
        "sgn" => real(a, |a| if a == 0.0 { 0.0 } else { a.signum() })?,
        "u" => real(a, |a| f64::from(a > 0.0))?,
        "floor" => (a.real(name)?.map_real(f64::floor), unit),
        "ceil" => (a.real(name)?.map_real(f64::ceil), unit),
        "int" => (a.real(name)?.map_real(f64::trunc), unit),
        "deriv" | "ddt" => {
            let values = all(&a.real(name)?);
            let mut out = vec![0.0; count];
            for run in runs().filter(|run| run.len() > 1) {
                for i in run.clone() {
                    let (low, high) = (i.max(run.start + 1) - 1, (i + 1).min(run.end - 1));
                    out[i] = (values[high] - values[low]) / (axis.values[high] - axis.values[low]);
                }
            }
            (Data::Real(out), unit.times(axis.unit, -1))
        }
        "integ" | "sdt" => {
            let values = all(&a.real(name)?);
            let mut out = vec![0.0; count];
            for i in runs().flat_map(|run| run.skip(1)) {
                let step = axis.values[i] - axis.values[i - 1];
                out[i] = out[i - 1] + 0.5 * step * (values[i] + values[i - 1]);
            }
            (Data::Real(out), unit.times(axis.unit, 1))
        }
        _ => return Err(format!("there is no function `{name}`")),
    })
}
