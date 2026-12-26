//! Touchstone files (`.s1p`, `.s2p`, ...): what network analyzers save, and what makers of parts
//! give. Versions 1 and 2.

use crate::dense::{ONE, Square};
use ecad_sim::Complex;

/// S-parameters at a number of frequencies.
#[derive(Clone, PartialEq, Debug)]
pub struct Touchstone {
    /// In hertz, rising.
    pub hertz: Vec<f64>,
    pub values: Vec<Square>,
    /// The impedance that each port was measured with.
    pub ohms: Vec<f64>,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Fault {
    /// No line that begins with `#`, and no version either.
    NoOptions,
    /// This word of the options is not known.
    Option(String),
    /// The line with this number has something that is no number.
    Number(usize),
    /// The number of values does not fit the number of ports.
    Count { ports: usize },
    /// Frequencies have to rise.
    Order,
    /// Only S, Y and Z are read.
    Kind(String),
}

impl std::fmt::Display for Fault {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Fault::NoOptions => write!(f, "this is no Touchstone file: the line with # is missing"),
            Fault::Option(word) => write!(f, "`{word}` in the line with # is not known"),
            Fault::Number(line) => write!(f, "line {line} has something that is no number"),
            Fault::Count { ports } => write!(f, "the number of values does not fit {ports} ports"),
            Fault::Order => write!(f, "the frequencies do not rise"),
            Fault::Kind(kind) => write!(f, "{kind}-parameters are not supported"),
        }
    }
}

impl std::error::Error for Fault {}

#[derive(Clone, Copy, PartialEq)]
enum Format {
    RealImaginary,
    MagnitudeAngle,
    DecibelAngle,
}

/// How the values of a matrix follow each other.
#[derive(Clone, Copy, PartialEq)]
enum Layout {
    Full,
    Lower,
    Upper,
}

/// The number of ports by the name of a file, such as 2 for `filter.s2p`.
pub fn ports_by_name(name: &str) -> Option<usize> {
    let end = name.rsplit('.').next()?.to_ascii_lowercase();
    end.strip_prefix('s')?.strip_suffix('p')?.parse().ok().filter(|&n| n > 0)
}

impl Touchstone {
    pub fn ports(&self) -> usize {
        self.ohms.len()
    }

    /// `ports` is what the name of the file says. Without it, it follows from the first line.
    pub fn read(text: &str, ports: Option<usize>) -> Result<Touchstone, Fault> {
        let mut ports = ports;
        let (mut scale, mut kind, mut format, mut ohms) = (1e9, "S".to_owned(), Format::MagnitudeAngle, 50.0);
        let mut each: Option<Vec<f64>> = None;
        let (mut has_options, mut is_new, mut is_turned) = (false, false, false);
        let mut layout = Layout::Full;
        // Values with the number of values in the first line, by which old files show their ports.
        let mut numbers: Vec<f64> = Vec::new();
        let mut first = None;
        let mut wants_reference = false;
        let mut in_data = true;
        for (at, line) in text.lines().enumerate() {
            let line = line.split('!').next().unwrap_or_default().trim();
            if line.is_empty() {
                continue;
            }
            if let Some(options) = line.strip_prefix('#') {
                if has_options {
                    continue;
                }
                has_options = true;
                let mut words = options.split_whitespace();
                while let Some(word) = words.next() {
                    match word.to_ascii_uppercase().as_str() {
                        "HZ" => scale = 1.0,
                        "KHZ" => scale = 1e3,
                        "MHZ" => scale = 1e6,
                        "GHZ" => scale = 1e9,
                        "RI" => format = Format::RealImaginary,
                        "MA" => format = Format::MagnitudeAngle,
                        "DB" => format = Format::DecibelAngle,
                        "R" => {
                            let all = words.by_ref().map(str::parse).collect::<Result<Vec<f64>, _>>();
                            let all = all.map_err(|_| Fault::Number(at + 1))?;
                            ohms = *all.first().ok_or(Fault::Number(at + 1))?;
                            each = (all.len() > 1).then_some(all);
                        }
                        k @ ("S" | "Y" | "Z" | "H" | "G") => kind = k.to_owned(),
                        _ => return Err(Fault::Option(word.to_owned())),
                    }
                }
                continue;
            }
            let mut rest = line;
            if line.starts_with('[') {
                let (word, after) = line[1..].split_once(']').unwrap_or((&line[1..], ""));
                let after = after.trim();
                wants_reference = false;
                rest = "";
                match word.trim().to_ascii_lowercase().as_str() {
                    "version" => {
                        is_new = true;
                        in_data = false;
                    }
                    "number of ports" => ports = Some(after.parse().map_err(|_| Fault::Number(at + 1))?),
                    "two-port data order" => is_turned = after.starts_with("21"),
                    "matrix format" => {
                        layout = match after.to_ascii_lowercase().as_str() {
                            "lower" => Layout::Lower,
                            "upper" => Layout::Upper,
                            _ => Layout::Full,
                        };
                    }
                    "reference" => {
                        wants_reference = true;
                        each = Some(Vec::new());
                        rest = after;
                    }
                    "network data" => in_data = true,
                    "noise data" | "end" | "begin information" => in_data = false,
                    _ => {}
                }
            }
            let words = rest.split_whitespace().map(str::parse::<f64>);
            if wants_reference {
                let found = words.collect::<Result<Vec<_>, _>>().map_err(|_| Fault::Number(at + 1))?;
                each.get_or_insert_default().extend(found);
            } else if in_data && !rest.is_empty() {
                let before = numbers.len();
                for word in words {
                    numbers.push(word.map_err(|_| Fault::Number(at + 1))?);
                }
                first.get_or_insert(numbers.len() - before);
            }
        }
        if !has_options && !is_new {
            return Err(Fault::NoOptions);
        }
        let ports = ports.unwrap_or(match first {
            Some(3) => 1,
            Some(9) => 2,
            Some(7) => 3,
            _ => 4,
        });
        let count = match layout {
            Layout::Full => ports * ports,
            _ => ports * (ports + 1) / 2,
        };
        let mut out = Touchstone { hertz: Vec::new(), values: Vec::new(), ohms: each.unwrap_or_else(|| vec![ohms; ports]) };
        out.ohms.resize(ports, ohms);
        for row in numbers.chunks(1 + 2 * count) {
            let hertz = row[0] * scale;
            if out.hertz.last().is_some_and(|&last| hertz <= last) {
                // Old files with two ports may go on with noise, which begins at a low frequency.
                if ports == 2 && !is_new {
                    break;
                }
                return Err(Fault::Order);
            }
            if row.len() < 1 + 2 * count {
                return Err(Fault::Count { ports });
            }
            let read: Vec<Complex> = row[1..].chunks(2).map(|v| format.read(v[0], v[1])).collect();
            let at = |i: usize, j: usize| match layout {
                Layout::Full => i * ports + j,
                Layout::Lower => i.max(j) * (i.max(j) + 1) / 2 + i.min(j),
                Layout::Upper => {
                    let (a, b) = (i.min(j), i.max(j));
                    a * ports - a * (a + 1) / 2 + b
                }
            };
            // Two ports are written column by column, all others row by row.
            let turn = ports == 2 && layout == Layout::Full && (!is_new || is_turned);
            let value = Square::from_fn(ports, |i, j| read[if turn { at(j, i) } else { at(i, j) }]);
            out.hertz.push(hertz);
            out.values.push(value);
        }
        match kind.as_str() {
            "S" => Ok(out),
            "Y" | "Z" => {
                // Old files give them as parts of the impedance they are measured with.
                let by = if is_new { 1.0 } else { ohms };
                out.values = out.values.iter().map(|v| from_circuit(v, &kind, by, &out.ohms)).collect::<Option<_>>().ok_or(Fault::Count { ports })?;
                Ok(out)
            }
            _ => Err(Fault::Kind(kind)),
        }
    }

    /// As a file of version 1, with real and imaginary parts.
    pub fn write(&self, remarks: &[&str]) -> String {
        let n = self.ports();
        let mut out: String = remarks.iter().map(|r| format!("! {r}\n")).collect();
        let is_same = self.ohms.iter().all(|&r| r == self.ohms[0]);
        let ohms: Vec<String> = self.ohms.iter().take(if is_same { 1 } else { n }).map(f64::to_string).collect();
        out += &format!("# HZ S RI R {}\n", ohms.join(" "));
        for (hertz, value) in self.hertz.iter().zip(&self.values) {
            out += &format!("{hertz:.0}");
            for i in 0..n {
                if n > 2 && i > 0 {
                    out += "\n ";
                }
                for j in 0..n {
                    if n > 2 && j > 0 && j % 4 == 0 {
                        out += "\n ";
                    }
                    let v = if n == 2 { value.at(j, i) } else { value.at(i, j) };
                    out += &format!(" {:.9e} {:.9e}", v.re, v.im);
                }
            }
            out.push('\n');
        }
        out
    }

    /// The values at any frequency. Between two that are known, size and angle go over evenly.
    /// Outside, the nearest one is taken.
    pub fn at(&self, hertz: f64) -> Option<Square> {
        let next = self.hertz.partition_point(|&f| f < hertz);
        if next == 0 || next == self.hertz.len() {
            return self.values.get(next.min(self.hertz.len().checked_sub(1)?)).cloned();
        }
        let (low, high) = (&self.values[next - 1], &self.values[next]);
        let part = (hertz - self.hertz[next - 1]) / (self.hertz[next] - self.hertz[next - 1]);
        Some(Square::from_fn(low.size, |i, j| {
            let (a, b) = (low.at(i, j), high.at(i, j));
            let turn = (b.phase() - a.phase() + 540.0).rem_euclid(360.0) - 180.0;
            let size = a.magnitude() + part * (b.magnitude() - a.magnitude());
            // Near zero the angle says nothing.
            if turn.abs() > 120.0 {
                return a + (b - a) * Complex::from(part);
            }
            Complex::polar(size, a.phase() + part * turn)
        }))
    }

    /// What currents follow from the voltages at its ports. The last row and column are its ground.
    pub fn admittance(&self, hertz: f64) -> Option<Square> {
        let n = self.ports();
        let s = self.at(hertz)?;
        let one = Square::one(n);
        // Y = root(G) (1 - S) (1 + S)^-1 root(G), with a little loss where 1 + S has no inverse.
        let sum = one.plus(&s.scaled(Complex::from(0.999_999)));
        let y = one.minus(&s).times(&sum.inverse()?);
        let root = |i: usize| Complex::from(1.0 / self.ohms[i].sqrt());
        let y = Square::from_fn(n, |i, j| y.at(i, j) * root(i) * root(j));
        let minus = |values: &mut dyn Iterator<Item = Complex>| {
            values.fold(crate::dense::ZERO, |sum, v| sum - v)
        };
        Some(Square::from_fn(n + 1, |i, j| match (i < n, j < n) {
            (true, true) => y.at(i, j),
            (true, false) => minus(&mut (0..n).map(|k| y.at(i, k))),
            (false, true) => minus(&mut (0..n).map(|k| y.at(k, j))),
            (false, false) => -minus(&mut y.values.iter().copied()),
        }))
    }
}

impl Format {
    fn read(self, a: f64, b: f64) -> Complex {
        match self {
            Format::RealImaginary => Complex::new(a, b),
            Format::MagnitudeAngle => Complex::polar(a, b),
            Format::DecibelAngle => Complex::polar(10f64.powf(a / 20.0), b),
        }
    }
}

fn from_circuit(v: &Square, kind: &str, by: f64, ohms: &[f64]) -> Option<Square> {
    let n = v.size;
    let one = Square::one(n);
    let root = |i: usize| ohms[i].sqrt();
    if kind == "Z" {
        let z = Square::from_fn(n, |i, j| v.at(i, j) * Complex::from(by / (root(i) * root(j))));
        return Some(z.minus(&one).times(&z.plus(&one).inverse()?));
    }
    let y = Square::from_fn(n, |i, j| v.at(i, j) * Complex::from(root(i) * root(j) / by));
    Some(one.minus(&y).times(&one.plus(&y).inverse()?))
}

/// The ratio of the wave that comes back to the one that goes in, for an impedance.
pub fn reflection(impedance: Complex, ohms: f64) -> Complex {
    let ohms = Complex::from(ohms);
    (impedance - ohms) / (impedance + ohms)
}

/// The impedance that throws back this part of a wave.
pub fn impedance(reflection: Complex, ohms: f64) -> Complex {
    (ONE + reflection) / (ONE - reflection) * Complex::from(ohms)
}
