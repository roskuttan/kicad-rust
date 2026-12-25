//! Expressions ready to be calculated again and again while a circuit is simulated.

use std::collections::HashMap;
use std::sync::Arc;

/// An expression whose names are all resolved, with its derivatives.
///
/// The value at each step is found from the steps before it, so each part of an expression that
/// occurs several times is calculated once.
#[derive(Clone, Debug, Default)]
pub struct Formula {
    ops: Vec<Op>,
    tables: Vec<Arc<Table>>,
    /// What the formula depends on. Values are passed in this order.
    pub inputs: Vec<Input>,
    /// How many time derivatives (`ddt`) it takes.
    pub rates: usize,
}

/// A quantity of the circuit that a formula reads.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Input {
    /// The voltage at a node against ground.
    Voltage(usize),
    /// The current through an element, by its place in [`crate::Circuit::elements`].
    Current(usize),
}

/// Values at one point of a simulation.
#[derive(Clone, Copy, Debug, Default)]
pub struct Moment<'a> {
    pub time: f64,
    pub frequency: f64,
    /// How the rate of change of a value follows from the value: `slope * value + offset`, with
    /// an offset for each `ddt`. Without offsets, rates are zero.
    pub slope: f64,
    pub offsets: &'a [f64],
}

/// Memory for calculating formulas. It can be shared by all of them.
#[derive(Clone, Debug, Default)]
pub struct Work {
    values: Vec<f64>,
    weights: Vec<f64>,
}

/// A number that can be compared bit by bit.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) struct Real(u64);

impl From<f64> for Real {
    fn from(value: f64) -> Real {
        Real(value.to_bits())
    }
}

/// One step. The numbers are the places of earlier steps.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum Op {
    Constant(Real),
    Input(u32),
    Time,
    Frequency,
    One(One, u32),
    Two(Two, u32, u32),
    /// The second if the first is not zero, else the third.
    Choice(u32, u32, u32),
    Table(u32, u32),
    /// The rate of change of a value.
    Rate(u32, u32),
}

/// Functions of one value.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum One {
    Negate,
    Not,
    Abs,
    Sign,
    Exp,
    /// Stays below 1e99.
    ExpCapped,
    /// Goes on as a straight line above 14, as PSpice models expect.
    ExpLinear,
    /// Natural logarithm, -1e99 at zero.
    Ln,
    Log10,
    Sqrt,
    Sin,
    Cos,
    Tan,
    Asin,
    Acos,
    Atan,
    Sinh,
    Cosh,
    Tanh,
    Asinh,
    Acosh,
    Atanh,
    Ceil,
    Floor,
    Round,
    Truncate,
    /// 0 below zero, 1 above, 0.5 at zero.
    Step,
    /// The value kept between 0 and 1.
    Ramp,
}

/// Functions of two values.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum Two {
    Add,
    Subtract,
    Multiply,
    Divide,
    /// Gives a large number instead of infinity.
    DivideSafe,
    Remainder,
    DivideWhole,
    Min,
    Max,
    Less,
    LessEqual,
    Equal,
    And,
    Or,
    /// The plain mathematical power.
    Power,
    /// The power of the magnitude.
    PowerAbs,
    /// Zero where a negative number has a fractional exponent, as in LTspice.
    PowerLt,
    /// The exponent is rounded for negative numbers, as in HSPICE.
    PowerHs,
    /// The power of the magnitude, with the sign of the number.
    PowerSigned,
}

/// A curve through points.
#[derive(Clone, PartialEq, Debug)]
pub struct Table {
    /// Points in ascending order.
    pub points: Vec<(f64, f64)>,
    pub ends: Ends,
    /// How much of the shorter neighbouring line is bent around each corner.
    pub smooth: f64,
}

/// What a table does outside its points.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Ends {
    /// The last value stays.
    Hold,
    /// The last line goes on.
    Extend,
}

/// Keeps divisions by zero finite.
const TINY: f64 = 1e-32;

impl One {
    pub fn value(self, x: f64) -> f64 {
        let truth = |is: bool| if is { 1.0 } else { 0.0 };
        match self {
            One::Negate => -x,
            One::Not => truth(x == 0.0),
            One::Abs => x.abs(),
            One::Sign => truth(x > 0.0) - truth(x < 0.0),
            One::Exp => x.exp(),
            One::ExpLinear if x > 14.0 => EXP_14 * (x - 13.0),
            One::ExpCapped | One::ExpLinear => {
                if x > 227.9559242 {
                    1e99
                } else {
                    x.exp()
                }
            }
            One::Ln if x == 0.0 => -1e99,
            One::Ln => x.ln(),
            One::Log10 if x == 0.0 => -1e99,
            One::Log10 => x.log10(),
            One::Sqrt => x.sqrt(),
            One::Sin => x.sin(),
            One::Cos => x.cos(),
            One::Tan => x.tan(),
            One::Asin => x.asin(),
            One::Acos => x.acos(),
            One::Atan => x.atan(),
            One::Sinh => x.sinh(),
            One::Cosh => x.cosh(),
            One::Tanh => x.tanh(),
            One::Asinh => x.asinh(),
            One::Acosh => x.acosh(),
            One::Atanh => x.atanh(),
            One::Ceil => x.ceil(),
            One::Floor => x.floor(),
            One::Round => x.round_ties_even(),
            One::Truncate => x.trunc(),
            One::Step => 0.5 * (1.0 + truth(x > 0.0) - truth(x < 0.0)),
            One::Ramp => x.clamp(0.0, 1.0),
        }
    }

    /// The derivative at `x`, where the function has the value `y`.
    fn slope(self, x: f64, y: f64) -> f64 {
        match self {
            One::Negate => -1.0,
            One::Abs => One::Sign.value(x),
            One::Exp => y,
            One::ExpLinear if x > 14.0 => EXP_14,
            One::ExpCapped | One::ExpLinear if x > 227.9559242 => 0.0,
            One::ExpCapped | One::ExpLinear => y,
            One::Ln => divide(1.0, x),
            One::Log10 => divide(std::f64::consts::LOG10_E, x),
            One::Sqrt => divide(0.5, y),
            One::Sin => x.cos(),
            One::Cos => -x.sin(),
            One::Tan => 1.0 + y * y,
            One::Asin => divide(1.0, (1.0 - x * x).sqrt()),
            One::Acos => -divide(1.0, (1.0 - x * x).sqrt()),
            One::Atan => 1.0 / (1.0 + x * x),
            One::Sinh => x.cosh(),
            One::Cosh => x.sinh(),
            One::Tanh => 1.0 - y * y,
            One::Asinh => 1.0 / (x * x + 1.0).sqrt(),
            One::Acosh => divide(1.0, (x * x - 1.0).sqrt()),
            One::Atanh => divide(1.0, 1.0 - x * x),
            One::Ramp if x > 0.0 && x <= 1.0 => 1.0,
            One::Not
            | One::Sign
            | One::Ceil
            | One::Floor
            | One::Round
            | One::Truncate
            | One::Step
            | One::Ramp => 0.0,
        }
    }
}

/// The slope at which `exp` goes on above 14.
const EXP_14: f64 = 1202604.284;

fn divide(a: f64, b: f64) -> f64 {
    a / if b >= 0.0 { b + TINY } else { b - TINY }
}

/// Whether a number is whole but for errors in its last digits.
fn is_whole(x: f64) -> bool {
    (x - x.round_ties_even()).abs() <= 10.0 * f64::EPSILON * x.abs()
}

impl Two {
    pub fn value(self, a: f64, b: f64) -> f64 {
        let truth = |is: bool| if is { 1.0 } else { 0.0 };
        match self {
            Two::Add => a + b,
            Two::Subtract => a - b,
            Two::Multiply => a * b,
            Two::Divide => a / b,
            Two::DivideSafe => divide(a, b),
            Two::Remainder => a - b * (a / b).trunc(),
            Two::DivideWhole => (a / b).abs().trunc(),
            Two::Min => {
                if a > b {
                    b
                } else {
                    a
                }
            }
            Two::Max => {
                if a > b {
                    a
                } else {
                    b
                }
            }
            Two::Less => truth(a < b),
            Two::LessEqual => truth(a <= b),
            Two::Equal => truth(a == b),
            Two::And => truth(a != 0.0 && b != 0.0),
            Two::Or => truth(a != 0.0 || b != 0.0),
            Two::Power => a.powf(b),
            Two::PowerAbs => a.abs().powf(b),
            Two::PowerLt if a >= 0.0 => a.powf(b),
            Two::PowerLt if is_whole(b) => a.powf(b.round()),
            Two::PowerLt => 0.0,
            Two::PowerHs if a < 0.0 => a.powf(b.round()),
            Two::PowerHs if a == 0.0 => 0.0,
            Two::PowerHs => a.powf(b),
            Two::PowerSigned if a < 0.0 => -(-a).powf(b),
            Two::PowerSigned if a == 0.0 && b < 0.0 => TINY.powf(b),
            Two::PowerSigned => a.powf(b),
        }
    }

    /// The derivatives by both values, where the function has the value `y`.
    fn slopes(self, a: f64, b: f64, y: f64) -> (f64, f64) {
        match self {
            Two::Add => (1.0, 1.0),
            Two::Subtract => (1.0, -1.0),
            Two::Multiply => (b, a),
            Two::Divide | Two::DivideSafe => (divide(1.0, b), -divide(y, b)),
            Two::Min if a > b => (0.0, 1.0),
            Two::Min => (1.0, 0.0),
            Two::Max if a > b => (1.0, 0.0),
            Two::Max => (0.0, 1.0),
            Two::Power | Two::PowerAbs | Two::PowerLt | Two::PowerHs | Two::PowerSigned => {
                if y == 0.0 && a != 0.0 {
                    return (0.0, 0.0);
                }
                let base = if a == 0.0 {
                    // The slope at zero: finite for exponents of one and more.
                    if b > 1.0 {
                        0.0
                    } else if b == 1.0 {
                        1.0
                    } else {
                        b * TINY.powf(b - 1.0)
                    }
                } else {
                    b * y / a
                };
                let exponent = if a == 0.0 { 0.0 } else { y * a.abs().ln() };
                (base, exponent)
            }
            Two::Remainder => (1.0, 0.0),
            Two::DivideWhole | Two::Less | Two::LessEqual | Two::Equal | Two::And | Two::Or => {
                (0.0, 0.0)
            }
        }
    }
}

impl Table {
    /// The value and the slope at `x`.
    pub fn at(&self, x: f64) -> (f64, f64) {
        let points = &self.points;
        let line = |i: usize| {
            let ((x0, y0), (x1, y1)) = (points[i], points[i + 1]);
            (y1 - y0) / (x1 - x0)
        };
        let last = points.len() - 1;
        if last == 0 {
            return (points[0].1, 0.0);
        }
        // Slopes of the lines before the first and after the last point.
        let (before, after) = match self.ends {
            Ends::Hold => (0.0, 0.0),
            Ends::Extend => (line(0), line(last - 1)),
        };
        let next = points.partition_point(|point| point.0 <= x);
        // The nearest corner, if it is close enough to be bent.
        if self.smooth > 0.0 {
            let near = match next {
                0 => 0,
                _ if next > last => last,
                _ if x - points[next - 1].0 < points[next].0 - x => next - 1,
                _ => next,
            };
            let (left, lower) = match near {
                0 => (points[1].0 - points[0].0, before),
                _ => (points[near].0 - points[near - 1].0, line(near - 1)),
            };
            let (right, upper) = match near {
                _ if near == last => (left, after),
                _ => (points[near + 1].0 - points[near].0, line(near)),
            };
            let reach = self.smooth * left.min(right);
            let (cx, cy) = points[near];
            if (x - cx).abs() < reach {
                let bend = (upper - lower) / (4.0 * reach);
                let from = x - (cx - reach);
                let y = cy - lower * reach + lower * from + bend * from * from;
                return (y, lower + 2.0 * bend * from);
            }
        }
        let (point, slope) = match next {
            0 => (points[0], before),
            _ if next > last => (points[last], after),
            _ => (points[next - 1], line(next - 1)),
        };
        (point.1 + slope * (x - point.0), slope)
    }
}

impl Formula {
    /// A formula with a fixed value.
    pub fn constant(value: f64) -> Formula {
        Formula { ops: vec![Op::Constant(value.into())], ..Formula::default() }
    }

    /// The value, if it is always the same.
    pub fn fixed(&self) -> Option<f64> {
        match self.ops.last() {
            Some(Op::Constant(value)) => Some(f64::from_bits(value.0)),
            _ => None,
        }
    }

    /// Whether the value depends on time.
    pub fn uses_time(&self) -> bool {
        self.ops.contains(&Op::Time)
    }

    /// Whether the value depends on frequency.
    pub fn uses_frequency(&self) -> bool {
        self.ops.contains(&Op::Frequency)
    }

    /// Calculates the value. `inputs` go with [`Formula::inputs`].
    pub fn value(&self, inputs: &[f64], moment: &Moment, work: &mut Work) -> f64 {
        let values = &mut work.values;
        values.clear();
        for op in &self.ops {
            let v = |i: u32| values[i as usize];
            let value = match *op {
                Op::Constant(value) => f64::from_bits(value.0),
                Op::Input(input) => inputs[input as usize],
                Op::Time => moment.time,
                Op::Frequency => moment.frequency,
                Op::One(f, a) => f.value(v(a)),
                Op::Two(f, a, b) => f.value(v(a), v(b)),
                Op::Choice(c, a, b) => v(if v(c) != 0.0 { a } else { b }),
                Op::Table(table, a) => self.tables[table as usize].at(v(a)).0,
                Op::Rate(slot, a) => match moment.offsets.get(slot as usize) {
                    Some(offset) => moment.slope * v(a) + offset,
                    None => 0.0,
                },
            };
            values.push(value);
        }
        values.last().copied().unwrap_or(0.0)
    }

    /// The values whose rates the formula uses. To be called right after [`Formula::value`].
    pub fn rate_values(&self, work: &Work, out: &mut [f64]) {
        for op in &self.ops {
            if let Op::Rate(slot, a) = *op {
                out[slot as usize] = work.values[a as usize];
            }
        }
    }

    /// The derivatives by the inputs. To be called right after [`Formula::value`] with the same
    /// moment. Only the parts that decide the value count, so a branch that was not taken cannot
    /// spoil the result.
    pub fn derivatives(&self, moment: &Moment, work: &mut Work, out: &mut [f64]) {
        let Work { values, weights } = work;
        weights.clear();
        weights.resize(self.ops.len(), 0.0);
        out.fill(0.0);
        if let Some(last) = weights.last_mut() {
            *last = 1.0;
        }
        for (i, op) in self.ops.iter().enumerate().rev() {
            let weight = weights[i];
            if weight == 0.0 {
                continue;
            }
            let v = |i: u32| values[i as usize];
            let mut add = |i: u32, slope: f64| {
                // No slope means no effect, however large the weight.
                if slope != 0.0 {
                    weights[i as usize] += weight * slope;
                }
            };
            match *op {
                Op::Constant(_) | Op::Time | Op::Frequency => {}
                Op::Input(input) => out[input as usize] += weight,
                Op::One(f, a) => add(a, f.slope(v(a), values[i])),
                Op::Two(f, a, b) => {
                    let (by_a, by_b) = f.slopes(v(a), v(b), values[i]);
                    add(a, by_a);
                    add(b, by_b);
                }
                Op::Choice(c, a, b) => add(if v(c) != 0.0 { a } else { b }, 1.0),
                Op::Table(table, a) => add(a, self.tables[table as usize].at(v(a)).1),
                Op::Rate(_, a) => {
                    if !moment.offsets.is_empty() {
                        add(a, moment.slope);
                    }
                }
            }
        }
    }
}

/// Puts a formula together. Parts that do not depend on the circuit are calculated at once.
#[derive(Default)]
pub(crate) struct Builder {
    formula: Formula,
    known: HashMap<Op, u32>,
}

impl Builder {
    pub fn constant(&mut self, value: f64) -> u32 {
        self.add(Op::Constant(value.into()))
    }

    pub fn fixed(&self, at: u32) -> Option<f64> {
        match self.formula.ops[at as usize] {
            Op::Constant(value) => Some(f64::from_bits(value.0)),
            _ => None,
        }
    }

    pub fn input(&mut self, input: Input) -> u32 {
        let inputs = &mut self.formula.inputs;
        let at = inputs.iter().position(|other| *other == input).unwrap_or_else(|| {
            inputs.push(input);
            inputs.len() - 1
        });
        self.add(Op::Input(at as u32))
    }

    pub fn table(&mut self, table: Table, x: u32) -> u32 {
        if let Some(x) = self.fixed(x) {
            return self.constant(table.at(x).0);
        }
        let tables = &mut self.formula.tables;
        let at = tables.iter().position(|other| **other == table).unwrap_or_else(|| {
            tables.push(Arc::new(table));
            tables.len() - 1
        });
        self.add(Op::Table(at as u32, x))
    }

    pub fn rate(&mut self, a: u32) -> u32 {
        let known = |op: &Op| matches!(op, Op::Rate(_, other) if *other == a);
        if let Some(at) = self.formula.ops.iter().position(known) {
            return at as u32;
        }
        self.formula.rates += 1;
        self.add(Op::Rate(self.formula.rates as u32 - 1, a))
    }

    pub fn add(&mut self, op: Op) -> u32 {
        let fixed = match op {
            Op::One(f, a) => self.fixed(a).map(|a| f.value(a)),
            Op::Two(f, a, b) => match (self.fixed(a), self.fixed(b)) {
                (Some(a), Some(b)) => Some(f.value(a, b)),
                (Some(1.0), None) if f == Two::Multiply => return b,
                (None, Some(1.0)) if f == Two::Multiply => return a,
                (Some(0.0), None) if f == Two::Add => return b,
                (None, Some(0.0)) if matches!(f, Two::Add | Two::Subtract) => return a,
                _ => None,
            },
            Op::Choice(c, a, b) => match self.fixed(c) {
                Some(c) => return if c != 0.0 { a } else { b },
                None if a == b => return a,
                None => None,
            },
            _ => None,
        };
        let op = fixed.map_or(op, |value| Op::Constant(value.into()));
        let ops = &mut self.formula.ops;
        *self.known.entry(op).or_insert_with(|| {
            ops.push(op);
            ops.len() as u32 - 1
        })
    }

    /// The finished formula with the value at `root`. Steps that it does not need are left out.
    pub fn finish(self, root: u32) -> Formula {
        let Formula { ops, tables, inputs, .. } = self.formula;
        let mut needed = vec![false; ops.len()];
        needed[root as usize] = true;
        for i in (0..ops.len()).rev().filter(|&i| i <= root as usize) {
            if needed[i] {
                ops[i].map(|a| {
                    needed[a as usize] = true;
                    a
                });
            }
        }
        let mut result = Formula { tables, ..Formula::default() };
        let mut places = vec![0; ops.len()];
        for (i, op) in ops.into_iter().enumerate().filter(|(i, _)| needed[*i]) {
            let mut op = op.map(|a| places[a as usize]);
            match &mut op {
                Op::Input(input) => {
                    result.inputs.push(inputs[*input as usize]);
                    *input = result.inputs.len() as u32 - 1;
                }
                Op::Rate(slot, _) => {
                    *slot = result.rates as u32;
                    result.rates += 1;
                }
                _ => {}
            }
            places[i] = result.ops.len() as u32;
            result.ops.push(op);
        }
        result
    }
}

impl Op {
    /// The same step with other places for the steps it uses.
    fn map(self, mut place: impl FnMut(u32) -> u32) -> Op {
        match self {
            Op::One(f, a) => Op::One(f, place(a)),
            Op::Two(f, a, b) => Op::Two(f, place(a), place(b)),
            Op::Choice(c, a, b) => Op::Choice(place(c), place(a), place(b)),
            Op::Table(table, a) => Op::Table(table, place(a)),
            Op::Rate(slot, a) => Op::Rate(slot, place(a)),
            Op::Constant(_) | Op::Input(_) | Op::Time | Op::Frequency => self,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ONE: [One; 26] = [
        One::Negate,
        One::Abs,
        One::Exp,
        One::ExpCapped,
        One::ExpLinear,
        One::Ln,
        One::Log10,
        One::Sqrt,
        One::Sin,
        One::Cos,
        One::Tan,
        One::Asin,
        One::Acos,
        One::Atan,
        One::Sinh,
        One::Cosh,
        One::Tanh,
        One::Asinh,
        One::Acosh,
        One::Atanh,
        One::Ceil,
        One::Floor,
        One::Round,
        One::Truncate,
        One::Step,
        One::Ramp,
    ];

    /// Compares derivatives with differences.
    #[test]
    fn slopes() {
        let h = 1e-6;
        for f in ONE {
            for x in [-0.7, 0.3, 0.9, 1.7, 15.2] {
                let (slope, y) = (f.slope(x, f.value(x)), f.value(x));
                let rough = (f.value(x + h) - f.value(x - h)) / (2.0 * h);
                if rough.is_finite() && y.is_finite() {
                    assert!((slope - rough).abs() <= 1e-5 * (1.0 + slope.abs()), "{f:?} at {x}");
                }
            }
        }
        for f in [
            Two::Add,
            Two::Subtract,
            Two::Multiply,
            Two::Divide,
            Two::DivideSafe,
            Two::Min,
            Two::Max,
            Two::PowerAbs,
            Two::PowerSigned,
            Two::PowerLt,
        ] {
            for (a, b) in [(2.0, 3.0), (0.3, -1.5), (-2.0, 2.0), (-1.1, 0.4)] {
                let (by_a, by_b) = f.slopes(a, b, f.value(a, b));
                let rough = (f.value(a + h, b) - f.value(a - h, b)) / (2.0 * h);
                assert!((by_a - rough).abs() < 1e-5 * (1.0 + by_a.abs()), "{f:?} of {a}, {b}");
                if f != Two::PowerLt || a > 0.0 {
                    let rough = (f.value(a, b + h) - f.value(a, b - h)) / (2.0 * h);
                    assert!((by_b - rough).abs() < 1e-5 * (1.0 + by_b.abs()), "{f:?} of {a}, {b}");
                }
            }
        }
    }

    #[test]
    fn tables() {
        let points = vec![(0.0, 0.0), (1.0, 2.0), (3.0, 0.0)];
        let mut table = Table { points, ends: Ends::Hold, smooth: 0.0 };
        assert_eq!(table.at(-1.0), (0.0, 0.0));
        assert_eq!(table.at(0.5), (1.0, 2.0));
        assert_eq!(table.at(2.0), (1.0, -1.0));
        assert_eq!(table.at(4.0), (0.0, 0.0));
        table.ends = Ends::Extend;
        assert_eq!(table.at(-1.0), (-2.0, 2.0));
        table.smooth = 0.1;
        // The curve joins the lines and passes below the corner.
        let (y, slope) = table.at(1.0);
        assert!(y < 2.0 && y > 1.9 && (slope - 0.5).abs() < 1e-12);
        for x in [0.9, 1.1, 0.1, 2.9] {
            let ((y0, s0), (y1, s1)) = (table.at(x - 1e-9), table.at(x + 1e-9));
            assert!((y0 - y1).abs() < 1e-7 && (s0 - s1).abs() < 1e-6, "at {x}");
        }
    }
}
