//! Names of parameters, functions, models and nodes, and where they can be seen.

use crate::expr::{Binary, Expr};
use crate::formula::{Builder, Ends, Input, One, Op, Table, Two};
use crate::netlist::{Body, Function, Model, Subcircuit};
use crate::{Dialect, Formula};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::Arc;

/// One expansion of a subcircuit. The netlist itself is the first frame.
pub(crate) struct Frame<'a> {
    /// What stands before names in this frame, such as `xu1.`.
    pub prefix: String,
    /// The frame that contains the subcircuit's definition.
    pub outer: Option<usize>,
    /// The frame that uses the subcircuit.
    pub user: Option<usize>,
    /// The subcircuit, and the branches of its conditions that apply.
    pub bodies: Vec<&'a Body>,
    /// Parameters from the first line of the subcircuit and from the line that uses it, with the
    /// frame in which they are calculated.
    pub given: HashMap<&'a str, (&'a Expr, usize)>,
    /// Parameters that are known already, or are being calculated.
    pub known: RefCell<HashMap<&'a str, Option<f64>>>,
}

pub(crate) struct Scopes<'a> {
    pub frames: Vec<Frame<'a>>,
    pub dialect: Dialect,
    pub temperature: f64,
    pub seed: Cell<u64>,
}

/// Finds what `v()` and `i()` refer to.
pub(crate) trait Quantities {
    fn voltage(&mut self, frame: usize, node: &str) -> Input;
    fn current(&mut self, frame: usize, element: &str) -> Result<Input, String>;
}

/// For values that cannot depend on the circuit.
struct Nothing;

impl Quantities for Nothing {
    fn voltage(&mut self, _: usize, _: &str) -> Input {
        Input::Voltage(0)
    }
    fn current(&mut self, _: usize, _: &str) -> Result<Input, String> {
        Ok(Input::Current(0))
    }
}

/// How deep functions and parameters may refer to each other.
const MAX_DEPTH: usize = 300;

/// An expression being turned into a formula.
struct Binder<'s, 'a, 'q> {
    scopes: &'s Scopes<'a>,
    builder: Builder,
    quantities: &'q mut dyn Quantities,
    /// Whether this is the value of a parameter. Some functions differ there.
    fixed: bool,
    depth: usize,
}

type Args<'e> = &'e [(&'e str, u32)];

impl<'a> Scopes<'a> {
    /// Frames from `frame` on through those that use it.
    fn users(&self, frame: usize) -> impl Iterator<Item = usize> + '_ {
        std::iter::successors(Some(frame), |&frame| self.frames[frame].user)
    }

    /// Frames from `frame` on through those whose definitions can be seen from it.
    fn visible(&self, frame: usize) -> impl Iterator<Item = usize> + '_ {
        std::iter::successors(Some(frame), |&frame| self.frames[frame].outer)
    }

    pub fn model(&self, frame: usize, name: &str) -> Option<(usize, &'a Model)> {
        self.visible(frame).find_map(|frame| {
            let model = self.frames[frame].bodies.iter().find_map(|body| body.models.get(name));
            Some((frame, model?))
        })
    }

    pub fn subcircuit(&self, frame: usize, name: &str) -> Option<(usize, &'a Subcircuit)> {
        self.visible(frame).find_map(|frame| {
            let found = self.frames[frame].bodies.iter().find_map(|b| b.subcircuits.get(name));
            Some((frame, found?))
        })
    }

    fn function(&self, frame: usize, name: &str) -> Option<&'a Arc<Function>> {
        let find = |frame: usize| {
            self.frames[frame].bodies.iter().find_map(|body| body.functions.get(name))
        };
        self.users(frame).chain(self.visible(frame)).find_map(find)
    }

    /// The value of a parameter as seen from `frame`.
    fn parameter(&self, frame: usize, name: &str) -> Option<Result<f64, String>> {
        for at in self.users(frame) {
            let frame = &self.frames[at];
            let (key, expr, place) = if let Some((key, given)) = frame.given.get_key_value(name) {
                (*key, given.0, given.1)
            } else {
                let find = |body: &&'a Body| body.params.get_key_value(name);
                let Some((key, expr)) = frame.bodies.iter().rev().find_map(find) else { continue };
                (key.as_str(), expr, at)
            };
            let known = frame.known.borrow().get(key).copied();
            match known {
                Some(Some(value)) => return Some(Ok(value)),
                // It is being calculated: `x={x}` means the one further out.
                Some(None) => continue,
                None => {}
            }
            frame.known.borrow_mut().insert(key, None);
            let value = self.number(place, expr);
            match value {
                Ok(value) => frame.known.borrow_mut().insert(key, Some(value)),
                Err(_) => frame.known.borrow_mut().remove(key),
            };
            return Some(value.map_err(|error| match error.starts_with('`') {
                true => error,
                false => format!("`{name}`: {error}"),
            }));
        }
        None
    }

    /// Calculates an expression that does not depend on the circuit.
    pub fn number(&self, frame: usize, expr: &Expr) -> Result<f64, String> {
        if let Expr::Number(value) = expr {
            return Ok(*value);
        }
        let builder = Builder::default();
        let quantities = &mut Nothing;
        let mut binder = Binder { scopes: self, builder, quantities, fixed: true, depth: 0 };
        let root = binder.bind(frame, &[], expr)?;
        binder.builder.fixed(root).ok_or_else(|| "the value depends on the circuit".to_string())
    }

    /// Turns an expression into a formula of voltages and currents.
    pub fn formula(
        &self,
        frame: usize,
        expr: &Expr,
        quantities: &mut dyn Quantities,
    ) -> Result<Formula, String> {
        let builder = Builder::default();
        let mut binder = Binder { scopes: self, builder, quantities, fixed: false, depth: 0 };
        let root = binder.bind(frame, &[], expr)?;
        Ok(binder.builder.finish(root))
    }

    /// A curve of which an expression is the input.
    pub fn table(
        &self,
        frame: usize,
        expr: &Expr,
        table: Table,
        quantities: &mut dyn Quantities,
    ) -> Result<Formula, String> {
        let builder = Builder::default();
        let mut binder = Binder { scopes: self, builder, quantities, fixed: false, depth: 0 };
        let x = binder.bind(frame, &[], expr)?;
        let root = binder.builder.table(table, x);
        Ok(binder.builder.finish(root))
    }

    /// Whether an expression depends on voltages, currents, time or frequency.
    pub fn varies(&self, frame: usize, expr: &Expr) -> bool {
        self.varies_within(frame, expr, 0)
    }

    fn varies_within(&self, frame: usize, expr: &Expr, depth: usize) -> bool {
        let varies = |expr: &Expr| self.varies_within(frame, expr, depth);
        match expr {
            Expr::Voltage(..) | Expr::Current(_) => true,
            Expr::Name(name) => matches!(name.as_str(), "time" | "hertz"),
            Expr::Number(_) | Expr::Text(_) => false,
            Expr::Negate(a) | Expr::Not(a) => varies(a),
            Expr::Binary(_, a, b) => varies(a) || varies(b),
            Expr::Choice(parts) => parts.iter().any(varies),
            Expr::Call(name, args) => {
                args.iter().any(varies)
                    || depth < MAX_DEPTH
                        && self.function(frame, name).is_some_and(|function| {
                            self.varies_within(frame, &function.body, depth + 1)
                        })
            }
        }
    }

    /// A number between -1 and 1, evenly spread.
    fn random(&self) -> f64 {
        let mut x = self.seed.get();
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.seed.set(x);
        (x >> 11) as f64 / (1u64 << 52) as f64 - 1.0
    }

    /// A number with a normal distribution around 0.
    fn normal(&self) -> f64 {
        loop {
            let (a, b) = (self.random(), self.random());
            let r = a * a + b * b;
            if r > 0.0 && r < 1.0 {
                return a * (-2.0 * r.ln() / r).sqrt();
            }
        }
    }
}

impl Binder<'_, '_, '_> {
    fn bind(&mut self, frame: usize, args: Args, expr: &Expr) -> Result<u32, String> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err("the functions refer to themselves".to_string());
        }
        let at = match expr {
            Expr::Number(value) => self.builder.constant(*value),
            Expr::Name(name) => self.name(frame, args, name)?,
            Expr::Text(text) => return Err(format!("the text \"{text}\" is not a number")),
            Expr::Negate(a) => {
                let a = self.bind(frame, args, a)?;
                self.one(One::Negate, a)
            }
            Expr::Not(a) => {
                let a = self.bind(frame, args, a)?;
                self.one(One::Not, a)
            }
            Expr::Binary(op, a, b) => {
                let a = self.bind(frame, args, a)?;
                let b = self.bind(frame, args, b)?;
                self.binary(*op, a, b)
            }
            Expr::Choice(parts) => {
                let [c, a, b] = [0, 1, 2].map(|i| self.bind(frame, args, &parts[i]));
                self.choice(c?, a, b)?
            }
            Expr::Voltage(a, b) => {
                self.check_varies("v()")?;
                let a = self.voltage(frame, a);
                match b {
                    Some(b) => {
                        let b = self.voltage(frame, b);
                        self.two(Two::Subtract, a, b)
                    }
                    None => a,
                }
            }
            Expr::Current(name) => {
                self.check_varies("i()")?;
                let input = self.quantities.current(frame, name)?;
                self.builder.input(input)
            }
            Expr::Call(name, values) => self.call(frame, args, name, values)?,
        };
        self.depth -= 1;
        Ok(at)
    }

    fn check_varies(&self, what: &str) -> Result<(), String> {
        match self.fixed {
            true => Err(format!("{what} cannot be used here")),
            false => Ok(()),
        }
    }

    fn voltage(&mut self, frame: usize, node: &str) -> u32 {
        match self.quantities.voltage(frame, node) {
            Input::Voltage(0) => self.builder.constant(0.0),
            input => self.builder.input(input),
        }
    }

    fn one(&mut self, f: One, a: u32) -> u32 {
        self.builder.add(Op::One(f, a))
    }

    fn two(&mut self, f: Two, a: u32, b: u32) -> u32 {
        self.builder.add(Op::Two(f, a, b))
    }

    /// The branch that is not taken may be wrong if the condition is known.
    fn choice(
        &mut self,
        condition: u32,
        then: Result<u32, String>,
        otherwise: Result<u32, String>,
    ) -> Result<u32, String> {
        match self.builder.fixed(condition) {
            Some(value) => {
                if value != 0.0 {
                    then
                } else {
                    otherwise
                }
            }
            None => Ok(self.builder.add(Op::Choice(condition, then?, otherwise?))),
        }
    }

    fn binary(&mut self, op: Binary, a: u32, b: u32) -> u32 {
        let dialect = self.scopes.dialect;
        let (f, a, b) = match op {
            Binary::Or => (Two::Or, a, b),
            Binary::And => (Two::And, a, b),
            Binary::Equal => (Two::Equal, a, b),
            Binary::NotEqual => {
                let equal = self.two(Two::Equal, a, b);
                return self.one(One::Not, equal);
            }
            Binary::Less => (Two::Less, a, b),
            Binary::LessEqual => (Two::LessEqual, a, b),
            Binary::Greater => (Two::Less, b, a),
            Binary::GreaterEqual => (Two::LessEqual, b, a),
            Binary::Add => (Two::Add, a, b),
            Binary::Subtract => (Two::Subtract, a, b),
            Binary::Multiply => (Two::Multiply, a, b),
            Binary::Divide if self.fixed => (Two::Divide, a, b),
            Binary::Divide => (Two::DivideSafe, a, b),
            Binary::Remainder => (Two::Remainder, a, b),
            Binary::DivideWhole => (Two::DivideWhole, a, b),
            Binary::Power if dialect.hspice => (Two::PowerHs, a, b),
            Binary::Power if dialect.ltspice => (Two::PowerLt, a, b),
            Binary::Power => (Two::PowerAbs, a, b),
        };
        self.two(f, a, b)
    }

    fn name(&mut self, frame: usize, args: Args, name: &str) -> Result<u32, String> {
        if let Some((_, at)) = args.iter().rev().find(|(arg, _)| *arg == name) {
            return Ok(*at);
        }
        match name {
            "time" if !self.fixed => return Ok(self.builder.add(Op::Time)),
            "hertz" if !self.fixed => return Ok(self.builder.add(Op::Frequency)),
            "temper" => return Ok(self.builder.constant(self.scopes.temperature)),
            _ => {}
        }
        if let Some(value) = self.scopes.parameter(frame, name) {
            return Ok(self.builder.constant(value?));
        }
        let value = match name {
            "pi" => std::f64::consts::PI,
            "e" => std::f64::consts::E,
            "temp" => self.scopes.temperature,
            // As ngspice defines them for PSpice models.
            "vt" => (self.scopes.temperature + 273.15) * 8.6173303e-5,
            "gmin" => 1e-12,
            "boltz" | "k" => 1.38064852e-23,
            "echarge" | "q" => 1.6021766208e-19,
            "true" => 1.0,
            "false" => 0.0,
            "time" | "hertz" => return self.check_varies(name).map(|()| 0),
            _ => return Err(format!("there is no parameter `{name}`")),
        };
        Ok(self.builder.constant(value))
    }

    fn call(
        &mut self,
        frame: usize,
        args: Args,
        name: &str,
        values: &[Expr],
    ) -> Result<u32, String> {
        let wrong =
            |wanted: &str| Err(format!("`{name}` takes {wanted}, but has {} given", values.len()));
        if let Some(function) = self.scopes.function(frame, name) {
            if function.args.len() != values.len() {
                return wrong(&format!("{} arguments", function.args.len()));
            }
            let mut inner = Vec::with_capacity(values.len());
            for (arg, value) in function.args.iter().zip(values) {
                inner.push((arg.as_str(), self.bind(frame, args, value)?));
            }
            return self.bind(frame, &inner, &function.body);
        }
        let bound: Vec<_> = values.iter().map(|value| self.bind(frame, args, value)).collect();
        if let ("if" | "ternary_fcn", [c, a, b]) = (name, &bound[..]) {
            return self.choice(c.clone()?, a.clone(), b.clone());
        }
        let at = bound.into_iter().collect::<Result<Vec<_>, _>>()?;
        match at[..] {
            [a] => {
                if let Some(at) = self.call_one(name, a) {
                    return Ok(at);
                }
            }
            [a, b] => {
                if let Some(at) = self.call_two(name, a, b) {
                    return Ok(at);
                }
            }
            [a, b, c] => {
                if let Some(at) = self.call_three(name, a, b, c) {
                    return Ok(at);
                }
            }
            _ => {}
        }
        match name {
            "pwl" | "table" | "tbl" if at.len() >= 3 && at.len() % 2 == 1 => {
                let known: Option<Vec<f64>> =
                    at[1..].iter().map(|&i| self.builder.fixed(i)).collect();
                let Some(known) = known else {
                    return Err(format!("the points of `{name}` must be fixed"));
                };
                let points = known.chunks(2).map(|pair| (pair[0], pair[1])).collect();
                let ends = if name == "pwl" { Ends::Extend } else { Ends::Hold };
                let table = Table::new(points, ends, 0.0)?;
                Ok(self.builder.table(table, at[0]))
            }
            "min" | "max" if at.len() > 1 => {
                let f = if name == "min" { Two::Min } else { Two::Max };
                Ok(at.into_iter().reduce(|a, b| self.two(f, a, b)).unwrap_or(0))
            }
            _ if KNOWN.contains(&name) => wrong("another number of arguments"),
            _ => Err(format!("there is no function `{name}`")),
        }
    }

    fn call_one(&mut self, name: &str, a: u32) -> Option<u32> {
        let zero = self.builder.constant(0.0);
        let f = match name {
            "abs" => One::Abs,
            "sgn" | "sign" => One::Sign,
            "sqrt" => One::Sqrt,
            "exp" if self.fixed => One::Exp,
            "exp" if self.scopes.dialect.pspice => One::ExpLinear,
            "exp" => One::ExpCapped,
            "ln" | "log" => One::Ln,
            "log10" => One::Log10,
            "sin" => One::Sin,
            "cos" => One::Cos,
            "tan" => One::Tan,
            "asin" | "arcsin" => One::Asin,
            "acos" | "arccos" => One::Acos,
            "atan" | "arctan" => One::Atan,
            "sinh" => One::Sinh,
            "cosh" => One::Cosh,
            "tanh" => One::Tanh,
            "asinh" => One::Asinh,
            "acosh" => One::Acosh,
            "atanh" => One::Atanh,
            "ceil" => One::Ceil,
            "floor" => One::Floor,
            "nint" | "round" => One::Round,
            "int" => One::Truncate,
            "u" | "stp" => One::Step,
            "u2" => One::Ramp,
            "sqr" => return Some(self.two(Two::Multiply, a, a)),
            "uramp" => return Some(self.two(Two::Max, a, zero)),
            "ddt" if !self.fixed => return Some(self.builder.rate(a)),
            "eq0" => One::Not,
            "ne0" => {
                let not = self.one(One::Not, a);
                return Some(self.one(One::Not, not));
            }
            "gt0" => return Some(self.two(Two::Less, zero, a)),
            "lt0" => return Some(self.two(Two::Less, a, zero)),
            "ge0" => return Some(self.two(Two::LessEqual, zero, a)),
            "le0" => return Some(self.two(Two::LessEqual, a, zero)),
            "v" | "i" => return None,
            _ => return None,
        };
        Some(self.one(f, a))
    }

    fn call_two(&mut self, name: &str, a: u32, b: u32) -> Option<u32> {
        let Dialect { pspice, ltspice, .. } = self.scopes.dialect;
        let f = match name {
            "min" => Two::Min,
            "max" => Two::Max,
            "pow" if self.fixed => Two::Power,
            "pow" if ltspice => Two::PowerLt,
            "pow" => Two::PowerAbs,
            "pwr" if self.fixed || pspice => Two::PowerAbs,
            "pwr" | "pwrs" => Two::PowerSigned,
            "atan2" | "arctan2" => {
                // The angle of the point (b, a), from the half angle: it has no jumps to step over.
                let aa = self.two(Two::Multiply, a, a);
                let bb = self.two(Two::Multiply, b, b);
                let sum = self.two(Two::Add, aa, bb);
                let length = self.one(One::Sqrt, sum);
                let base = self.two(Two::Add, length, b);
                let tangent = self.two(Two::DivideSafe, a, base);
                let half = self.one(One::Atan, tangent);
                return Some(self.two(Two::Add, half, half));
            }
            "hypot" => {
                let aa = self.two(Two::Multiply, a, a);
                let bb = self.two(Two::Multiply, b, b);
                let sum = self.two(Two::Add, aa, bb);
                return Some(self.one(One::Sqrt, sum));
            }
            // Random values are drawn once, when the circuit is read.
            "unif" | "aunif" | "limit" => {
                let (nominal, spread) = (self.builder.fixed(a)?, self.builder.fixed(b)?);
                let random = self.scopes.random();
                let value = match name {
                    "unif" => nominal + nominal * spread * random,
                    "aunif" => nominal + spread * random,
                    _ => nominal + spread * if random > 0.0 { 1.0 } else { -1.0 },
                };
                return Some(self.builder.constant(value));
            }
            _ => return None,
        };
        Some(self.two(f, a, b))
    }

    fn call_three(&mut self, name: &str, a: u32, b: u32, c: u32) -> Option<u32> {
        let one = self.builder.constant(1.0);
        let two = self.builder.constant(2.0);
        let zero = self.builder.constant(0.0);
        match name {
            "limit" => {
                let low = self.two(Two::Min, b, c);
                let high = self.two(Two::Max, b, c);
                let least = self.two(Two::Min, a, high);
                Some(self.two(Two::Max, least, low))
            }
            "agauss" | "gauss" => {
                let nominal = self.builder.fixed(a)?;
                let (spread, sigma) = (self.builder.fixed(b)?, self.builder.fixed(c)?);
                let mut value = nominal;
                if spread > 0.0 && sigma > 0.0 {
                    let scale = if name == "gauss" { nominal } else { 1.0 };
                    value += scale * spread / sigma * self.scopes.normal();
                }
                Some(self.builder.constant(value))
            }
            // Limits with a soft corner of width `c`, from LTspice.
            "uplim" | "dnlim" | "uplim_tanh" | "dnlim_tanh" => {
                let up = name.starts_with("up");
                // How far the value is past the start of the corner.
                let past = if up {
                    let start = self.two(Two::Subtract, b, c);
                    self.two(Two::Subtract, a, start)
                } else {
                    let start = self.two(Two::Add, b, c);
                    self.two(Two::Subtract, start, a)
                };
                let past = self.two(Two::Max, past, zero);
                let bend = if name.ends_with("tanh") {
                    let ratio = self.two(Two::DivideSafe, past, c);
                    self.one(One::Tanh, ratio)
                } else {
                    let width = self.two(Two::Multiply, two, c);
                    let near = self.two(Two::Min, past, width);
                    let ratio = self.two(Two::DivideSafe, near, width);
                    let left = self.two(Two::Subtract, ratio, one);
                    let square = self.two(Two::Multiply, left, left);
                    self.two(Two::Subtract, one, square)
                };
                let bend = self.two(Two::Multiply, bend, c);
                Some(if up {
                    let start = self.two(Two::Subtract, b, c);
                    let base = self.two(Two::Min, a, start);
                    self.two(Two::Add, base, bend)
                } else {
                    let start = self.two(Two::Add, b, c);
                    let base = self.two(Two::Max, a, start);
                    self.two(Two::Subtract, base, bend)
                })
            }
            _ => None,
        }
    }
}

/// Functions that exist, to tell a wrong name from a wrong number of arguments.
const KNOWN: [&str; 49] = [
    "abs",
    "sgn",
    "sign",
    "sqrt",
    "exp",
    "ln",
    "log",
    "log10",
    "sin",
    "cos",
    "tan",
    "asin",
    "acos",
    "atan",
    "arctan",
    "sinh",
    "cosh",
    "tanh",
    "asinh",
    "acosh",
    "atanh",
    "ceil",
    "floor",
    "nint",
    "int",
    "u",
    "stp",
    "u2",
    "sqr",
    "uramp",
    "ddt",
    "eq0",
    "ne0",
    "gt0",
    "lt0",
    "ge0",
    "le0",
    "min",
    "max",
    "pow",
    "pwr",
    "pwrs",
    "atan2",
    "limit",
    "if",
    "ternary_fcn",
    "pwl",
    "table",
    "agauss",
];

impl Table {
    /// A curve through points, which have to be in ascending order.
    pub(crate) fn new(points: Vec<(f64, f64)>, ends: Ends, smooth: f64) -> Result<Table, String> {
        if points.is_empty() {
            return Err("the table has no points".to_string());
        }
        if points.windows(2).any(|pair| pair[0].0 >= pair[1].0) {
            return Err("the points of the table are not in ascending order".to_string());
        }
        Ok(Table { points, ends, smooth })
    }
}

/// A sum of products, as `poly(n)` sources have it.
pub(crate) fn polynomial(inputs: &[Expr], factors: &[f64]) -> Expr {
    let binary = |op, a, b| Expr::Binary(op, Box::new(a), Box::new(b));
    let mut powers = vec![0; inputs.len()];
    // A single factor is the gain of the first input, not a constant.
    if factors.len() == 1 {
        next_powers(&mut powers);
    }
    let mut sum = Expr::Number(0.0);
    for &factor in factors {
        if factor != 0.0 {
            let mut term = Expr::Number(factor);
            for (input, &power) in inputs.iter().zip(&powers) {
                for _ in 0..power {
                    term = binary(Binary::Multiply, term, input.clone());
                }
            }
            sum = binary(Binary::Add, sum, term);
        }
        next_powers(&mut powers);
    }
    sum
}

/// The exponents of the next term: for two inputs 1, a, b, a², ab, b², a³ and so on.
fn next_powers(powers: &mut [u32]) {
    let last = powers.len() - 1;
    let total: u32 = powers.iter().sum();
    // All of the power is with the last input: start with the next higher total.
    if powers[last] == total {
        powers[last] = 0;
        powers[0] = total + 1;
        return;
    }
    // Move one from the last input that has some, but for the very last, to its neighbour, and
    // let the neighbour have what the very last one had.
    let from = (0..last).rev().find(|&i| powers[i] > 0).unwrap_or(0);
    let rest = std::mem::take(&mut powers[last]);
    powers[from] -= 1;
    powers[from + 1] = rest + 1;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terms_of_polynomials() {
        let mut powers = [0, 0, 0];
        let mut terms = Vec::new();
        for _ in 0..20 {
            let name = |(i, &power): (usize, &u32)| "abc"[i..=i].repeat(power as usize);
            terms.push(powers.iter().enumerate().map(name).collect::<String>());
            next_powers(&mut powers);
        }
        assert_eq!(
            terms.join(" "),
            " a b c aa ab ac bb bc cc aaa aab aac abb abc acc bbb bbc bcc ccc"
        );
    }
}
