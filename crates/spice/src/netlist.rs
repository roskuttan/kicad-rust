//! The statements of a netlist, sorted into subcircuits, models, parameters and elements.

use crate::expr::Expr;
use crate::reader::{Files, Place, Reader, Statement, split};
use crate::scan::{Item, Value, scan};
use crate::{Dialect, Error};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

/// A netlist as written: subcircuits are not expanded and parameters have no values yet.
///
/// ```
/// use ecad_spice::{Dialect, Netlist};
/// let text = "divider
/// V1 in 0 10
/// R1 in out {r}
/// R2 out 0 1k
/// .param r=3k";
/// let circuit = Netlist::parse(text, Dialect::NGSPICE)?.circuit(27.0)?;
/// assert_eq!(circuit.elements.len(), 3);
/// # Ok::<(), ecad_spice::Error>(())
/// ```
#[derive(Debug, Default)]
pub struct Netlist {
    pub title: String,
    pub dialect: Dialect,
    pub(crate) body: Body,
    pub(crate) globals: Vec<String>,
    pub(crate) options: Vec<Item>,
    pub(crate) commands: Vec<Statement>,
}

/// What a subcircuit, the netlist itself or a branch of an `.if` contains.
#[derive(Debug, Default)]
pub(crate) struct Body {
    pub cards: Vec<Card>,
    pub params: HashMap<String, Expr>,
    pub functions: HashMap<String, Arc<Function>>,
    pub models: HashMap<String, Model>,
    pub subcircuits: HashMap<String, Subcircuit>,
    pub starts: Vec<Start>,
    pub choices: Vec<Vec<Branch>>,
}

/// An element.
#[derive(Debug)]
pub(crate) struct Card {
    pub name: String,
    pub items: Vec<Item>,
    /// The line after the name, kept for elements that need more than words.
    pub text: String,
    pub place: Place,
}

#[derive(Debug)]
pub(crate) struct Function {
    pub args: Vec<String>,
    pub body: Expr,
}

#[derive(Debug)]
pub(crate) struct Model {
    pub name: String,
    pub kind: String,
    /// The model that this one changes, written `ako:name`.
    pub base: Option<String>,
    pub items: Vec<Item>,
    pub place: Place,
}

#[derive(Debug)]
pub(crate) struct Subcircuit {
    pub ports: Vec<String>,
    /// Ports that may be left out, with the nodes they are connected to then.
    pub optional: Vec<(String, String)>,
    pub params: Vec<(String, Value)>,
    pub body: Body,
}

/// A voltage at which a solution starts (`.ic`) or is searched first (`.nodeset`).
#[derive(Debug)]
pub(crate) struct Start {
    pub holds: bool,
    pub node: String,
    pub value: Expr,
    pub place: Place,
}

/// One case of an `.if`. The last one may come without a condition.
#[derive(Debug)]
pub(crate) struct Branch {
    pub condition: Option<Expr>,
    pub body: Body,
    pub place: Place,
}

impl Netlist {
    /// Reads a netlist file and all files it includes.
    pub fn open(path: &Path, dialect: Dialect) -> Result<Netlist, Error> {
        let place = Place { file: path.to_string_lossy().into(), line: 0 };
        let bytes = std::fs::read(path)
            .map_err(|error| Error { place, message: format!("cannot read the file: {error}") })?;
        let folder = path.parent().unwrap_or(Path::new(""));
        let text = crate::reader::decode(bytes);
        Netlist::parse_with(&path.to_string_lossy(), &text, folder, dialect, &|p| std::fs::read(p))
    }

    /// Reads a netlist from text. Paths of included files are taken from the current folder.
    pub fn parse(text: &str, dialect: Dialect) -> Result<Netlist, Error> {
        Netlist::parse_with("netlist", text, Path::new(""), dialect, &|path| std::fs::read(path))
    }

    /// Reads a netlist from text, with included files from `files`. `name` stands for the text in
    /// messages; paths start from `folder`.
    pub fn parse_with(
        name: &str,
        text: &str,
        folder: &Path,
        dialect: Dialect,
        files: &Files,
    ) -> Result<Netlist, Error> {
        let mut reader = Reader { files, dialect, statements: Vec::new() };
        let title = reader.main(name, text, folder)?;
        let mut netlist = Netlist { title, dialect, ..Netlist::default() };
        let mut statements = reader.statements.into_iter();
        netlist.body = netlist.read(&mut statements, End::File, &Place::default())?.0;
        Ok(netlist)
    }

    /// Reads statements up to the one that ends a body. Returns that one too.
    fn read(
        &mut self,
        statements: &mut impl Iterator<Item = Statement>,
        end: End,
        start: &Place,
    ) -> Result<(Body, Option<Statement>), Error> {
        let mut body = Body::default();
        while let Some(statement) = statements.next() {
            let Statement { text, place } = &statement;
            let fail = |message: String| Error { place: place.clone(), message };
            let (command, rest) = split(text);
            match command.as_str() {
                ".subckt" | ".macro" => {
                    let (name, mut subcircuit) = Subcircuit::header(rest).map_err(fail)?;
                    subcircuit.body = self.read(statements, End::Subcircuit, place)?.0;
                    body.subcircuits.insert(name, subcircuit);
                }
                ".ends" | ".eom" if end == End::Subcircuit => return Ok((body, None)),
                ".ends" | ".eom" => {}
                ".if" => {
                    let mut branches = Vec::new();
                    let mut next = Some(statement);
                    while let Some(Statement { text, place }) = next {
                        let (command, rest) = split(&text);
                        let fail = |message: String| Error { place: place.clone(), message };
                        let condition = match command.as_str() {
                            ".endif" => break,
                            ".else" => None,
                            _ => Some(Expr::parse(rest).map_err(fail)?),
                        };
                        let (body, end) = self.read(statements, End::Branch, &place)?;
                        branches.push(Branch { condition, body, place });
                        next = end;
                    }
                    body.choices.push(branches);
                }
                ".elseif" | ".else" | ".endif" if end == End::Branch => {
                    return Ok((body, Some(statement)));
                }
                ".param" | ".params" | ".csparam" => body.params(rest).map_err(fail)?,
                ".func" => {
                    let (name, function) = Function::read(rest).map_err(fail)?;
                    body.functions.insert(name, function);
                }
                ".model" => {
                    let model = Model::read(rest, place).map_err(fail)?;
                    body.models.entry(model.name.clone()).or_insert(model);
                }
                ".ic" | ".nodeset" => {
                    for item in scan_starts(rest).map_err(fail)? {
                        let (node, value) = item;
                        let holds = command == ".ic";
                        body.starts.push(Start { holds, node, value, place: place.clone() });
                    }
                }
                ".global" => self.globals.extend(scan(rest).into_iter().map(|w| w.value.text)),
                ".option" | ".options" | ".opt" => self.options.extend(scan(rest)),
                _ if command.starts_with('.') => self.commands.push(statement),
                _ if command.starts_with(|c: char| c.is_ascii_alphabetic()) => {
                    body.cards.push(Card {
                        items: scan(rest),
                        text: rest.to_string(),
                        place: place.clone(),
                        name: command,
                    });
                }
                _ => return Err(fail(format!("`{command}` is neither an element nor a command"))),
            }
        }
        match end {
            End::File => Ok((body, None)),
            End::Subcircuit => Err(Error {
                place: start.clone(),
                message: "the subcircuit has no `.ends`".to_string(),
            }),
            End::Branch => Err(Error {
                place: start.clone(),
                message: "the condition has no `.endif`".to_string(),
            }),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum End {
    File,
    Subcircuit,
    Branch,
}

impl Body {
    /// Reads `a=1 b={a*2}`. A parameter with arguments is a function.
    fn params(&mut self, mut rest: &str) -> Result<(), String> {
        loop {
            rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == ',');
            if rest.is_empty() {
                return Ok(());
            }
            let equals = rest.find('=').ok_or_else(|| format!("`{rest}` has no value"))?;
            let name = rest[..equals].trim();
            rest = rest[equals + 1..].trim_start();
            let (value, end) = Expr::prefix(rest).map_err(|error| format!("`{name}`: {error}"))?;
            rest = &rest[end..];
            // Leaves out what follows a number, as in `10uF_X7R`.
            if matches!(value, Expr::Number(_)) {
                rest = &rest[rest.find([' ', '\t', ',']).unwrap_or(rest.len())..];
            }
            match name.split_once('(') {
                Some((name, args)) => {
                    let function = Function { args: arguments(args), body: value };
                    self.functions.insert(name.trim().to_string(), Arc::new(function));
                }
                None => {
                    self.params.insert(name.to_string(), value);
                }
            }
        }
    }
}

fn arguments(text: &str) -> Vec<String> {
    let names = text.trim_end_matches([')', ' ']).split([',', ' ']);
    names.filter(|name| !name.is_empty()).map(str::to_string).collect()
}

impl Function {
    /// Reads `f(x, y) {x*y}`.
    fn read(text: &str) -> Result<(String, Arc<Function>), String> {
        let wrong = || format!("expected `name(arguments) {{expression}}`, found `{text}`");
        let (name, rest) = text.split_once('(').ok_or_else(wrong)?;
        let (args, body) = rest.split_once(')').ok_or_else(wrong)?;
        let body = body.trim_start().trim_start_matches('=');
        let function = Function { args: arguments(args), body: Expr::parse(body)? };
        Ok((name.trim().to_string(), Arc::new(function)))
    }
}

impl Model {
    fn read(text: &str, place: &Place) -> Result<Model, String> {
        let mut items = scan(text);
        let mut words = Vec::new();
        while words.len() < 2 && items.first().is_some_and(|item| item.name.is_none()) {
            let word = items.remove(0).value.text;
            // Some write `ako: base`.
            let half = words.last_mut().filter(|last: &&mut String| last.as_str() == "ako:");
            match half {
                Some(half) => half.push_str(&word),
                None => words.push(word),
            }
        }
        let mut words = words.into_iter();
        let name = words.next().ok_or("the model has no name")?;
        let mut kind = words.next().ok_or_else(|| format!("the model `{name}` has no type"))?;
        let base = kind.strip_prefix("ako:").map(str::to_string);
        if base.is_some() {
            kind = match items.first() {
                Some(item) if item.name.is_none() => items.remove(0).value.text,
                _ => String::new(),
            };
        }
        Ok(Model { name, kind, base, items, place: place.clone() })
    }
}

impl Subcircuit {
    /// Reads `name port port params: a=1`.
    fn header(text: &str) -> Result<(String, Subcircuit), String> {
        let mut sub = Subcircuit {
            ports: Vec::new(),
            optional: Vec::new(),
            params: Vec::new(),
            body: Body::default(),
        };
        let mut items = scan(text).into_iter();
        let name = items.next().ok_or("the subcircuit has no name")?.value.text;
        let mut optional = false;
        for Item { name, value } in items {
            match name {
                Some(name) if optional => sub.optional.push((name, value.text)),
                Some(name) => sub.params.push((name, value)),
                None if value.text == "optional:" => optional = true,
                None if value.text == "params:" => optional = false,
                None => sub.ports.push(value.text),
            }
        }
        Ok((name, sub))
    }
}

/// Reads `v(a)=1 v(b)={x}`.
fn scan_starts(text: &str) -> Result<Vec<(String, Expr)>, String> {
    let mut starts = Vec::new();
    let mut rest = text.trim();
    while !rest.is_empty() {
        let wrong = || format!("expected `v(node)=value`, found `{rest}`");
        let (left, right) = rest.split_once('=').ok_or_else(wrong)?;
        let node = left.trim().strip_prefix('v').ok_or_else(wrong)?.trim_start();
        let node = node.strip_prefix('(').and_then(|n| n.strip_suffix(')')).ok_or_else(wrong)?;
        let (value, end) = Expr::prefix(right)?;
        starts.push((node.trim().to_string(), value));
        rest = right[end..].trim_start_matches([' ', '\t', ',']);
    }
    Ok(starts)
}
