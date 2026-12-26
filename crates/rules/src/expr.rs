//! The language of rule conditions, such as `A.NetClass == 'HV' && B.Type != 'Zone'`.
//!
//! Follows KiCad's `LIBEVAL`, oddities included: `||` binds tighter than `&&`, and `!a == b` means
//! `(!a) == b` while `!a + b` means `!(a + b)`.

use crate::function::Function;
use crate::property::Property;
use std::fmt;

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ExprError {
    /// Where in the text, in characters.
    pub position: usize,
    pub message: String,
}

impl fmt::Display for ExprError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} at character {}", self.message, self.position + 1)
    }
}

impl std::error::Error for ExprError {}

/// How bare numbers are read.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Units {
    /// A size needs a unit. Times are counted in attoseconds.
    Wanted,
    /// A bare number is an angle in degrees.
    Degrees,
    /// Units are an error.
    None,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Subject {
    A,
    B,
    /// `AB`: both items at once.
    Pair,
}

/// An item that the expression names: `A`, or `A.Parent` with one step up.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Place {
    pub subject: Subject,
    pub up: u8,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Field {
    NetClass,
    ComponentClass,
    NetName,
    Type,
    Property(Property),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Op {
    Add,
    Sub,
    Mul,
    Div,
    Less,
    Greater,
    LessEqual,
    GreaterEqual,
    Equal,
    NotEqual,
    And,
    Or,
}

impl Op {
    /// The result for two numbers. Truth is 1.
    pub(crate) fn apply(self, a: f64, b: f64) -> f64 {
        let truth = match self {
            Op::Add => return a + b,
            Op::Sub => return a - b,
            Op::Mul => return a * b,
            Op::Div => return a / b,
            Op::Less => a < b,
            Op::Greater => a > b,
            Op::LessEqual => a <= b,
            Op::GreaterEqual => a >= b,
            Op::Equal => a == b,
            Op::NotEqual => a != b,
            Op::And => a != 0.0 && b != 0.0,
            Op::Or => a != 0.0 || b != 0.0,
        };
        f64::from(u8::from(truth))
    }

    fn keeps_unit(self) -> bool {
        matches!(self, Op::Add | Op::Sub | Op::Mul | Op::Div)
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum Expr {
    Number(f64, Option<Unit>),
    Text { text: String, pattern: bool },
    Null,
    /// The layer under test: `L`.
    Layer,
    /// An item on its own has no value.
    Item(Place),
    Field(Place, Field),
    Call(Place, Function, Vec<Expr>),
    Not(Box<Expr>),
    Binary(Op, Box<(Expr, Expr)>),
}

impl Expr {
    /// Reads an expression. An empty one is true.
    pub fn parse(text: &str, units: Units) -> Result<Expr, ExprError> {
        let tokens = Lexer { chars: text.chars().collect(), at: 0, units }.run()?;
        let mut parser = Parser { tokens, at: 0, depth: 0 };
        if parser.tokens.len() == 1 {
            return Ok(Expr::Number(1.0, None));
        }
        let tree = parser.expression(0)?;
        if parser.peek() != &Token::End {
            return Err(parser.unexpected());
        }
        let mut resolver = Resolver { units, numbers: 0, unitless: None };
        let expr = resolver.resolve(tree)?;
        match resolver.unitless {
            // With several numbers one of them may well be a plain factor.
            Some((position, number)) if resolver.numbers == 1 => Err(ExprError {
                position,
                message: format!("Missing units for '{number}' (must be mm, in, mil, deg, fs, or ps)"),
            }),
            _ => Ok(expr),
        }
    }

    /// The value and the unit of an expression that names no items.
    pub(crate) fn constant(&self) -> (f64, Option<Unit>) {
        match self {
            Expr::Number(v, unit) => (*v, *unit),
            Expr::Not(x) => {
                let (v, unit) = x.constant();
                (f64::from(u8::from(v == 0.0)), unit)
            }
            Expr::Binary(op, sides) => {
                let ((a, first), (b, second)) = (sides.0.constant(), sides.1.constant());
                (op.apply(a, b), second.or(first).filter(|_| op.keeps_unit()))
            }
            _ => (0.0, None),
        }
    }

    pub fn walk(&self, f: &mut impl FnMut(&Expr)) {
        f(self);
        match self {
            Expr::Call(_, _, args) => args.iter().for_each(|a| a.walk(f)),
            Expr::Not(x) => x.walk(f),
            Expr::Binary(_, sides) => {
                sides.0.walk(f);
                sides.1.walk(f);
            }
            _ => {}
        }
    }

    fn any(&self, mut test: impl FnMut(&Expr) -> bool) -> bool {
        let mut found = false;
        self.walk(&mut |e| found |= test(e));
        found
    }

    /// Whether it only makes sense for two items.
    pub fn needs_pair(&self) -> bool {
        self.any(|e| e.place().is_some_and(|p| p.subject != Subject::A))
    }

    pub fn names_b(&self) -> bool {
        self.any(|e| e.place().is_some_and(|p| p.subject == Subject::B))
    }

    /// Whether it asks where things are.
    pub fn needs_shapes(&self) -> bool {
        self.any(|e| matches!(e, Expr::Call(_, f, _) if f.needs_shapes()))
    }

    /// The pads that it asks for a way between.
    pub(crate) fn ways(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        self.walk(&mut |e| {
            if let Expr::Call(_, Function::FromTo, args) = e
                && let [Expr::Text { text: from, .. }, Expr::Text { text: to, .. }] = &args[..]
            {
                out.push((from.clone(), to.clone()));
            }
        });
        out
    }

    /// Whether the answer can change when an item only moves.
    pub fn needs_place(&self) -> bool {
        use Property::*;
        let is_place = |p: &Property| {
            matches!(p, PositionX | PositionY | StartX | StartY | EndX | EndY | CenterX | CenterY | Angle)
        };
        self.needs_shapes() || self.any(|e| matches!(e, Expr::Field(_, Field::Property(p)) if is_place(p)))
    }

    /// Whether it asks for more than the nets of the items.
    pub fn needs_items(&self) -> bool {
        self.any(|e| match e {
            Expr::Field(_, Field::NetClass | Field::NetName) | Expr::Item(_) => false,
            Expr::Field(..) => true,
            Expr::Call(_, f, _) => !f.is_about_nets(),
            _ => false,
        }) || self.any(|e| e.place().is_some_and(|p| p.up > 0 || p.subject == Subject::Pair))
    }

    /// Whether it asks for nothing but what a [`crate::sort::Sort`] holds, and the layer.
    pub(crate) fn is_about_sorts(&self) -> bool {
        use Function::*;
        match self {
            Expr::Number(..) | Expr::Text { .. } | Expr::Null | Expr::Layer | Expr::Item(_) => true,
            Expr::Field(place, field) => {
                let is_known = matches!(field, Field::Type | Field::NetClass | Field::Property(Property::PadType));
                place.up == 0 && is_known
            }
            Expr::Call(place, f, args) => {
                let is_known = match f {
                    IsMicroVia | IsBlindVia | IsBuriedVia | IsBlindBuriedVia => true,
                    HasNetclass | HasExactNetclass => args.iter().all(Expr::is_about_sorts),
                    _ => false,
                };
                place.up == 0 && is_known
            }
            Expr::Not(x) => x.is_about_sorts(),
            Expr::Binary(_, sides) => sides.0.is_about_sorts() && sides.1.is_about_sorts(),
        }
    }

    /// Moves the cheap sides of `&&` and `||` to the front, which decide most cases. That can't
    /// change an answer. Gives what the expression costs at most.
    pub(crate) fn cheap_first(&mut self) -> u32 {
        match self {
            Expr::Number(..) | Expr::Text { .. } | Expr::Null | Expr::Layer | Expr::Item(_) => 0,
            Expr::Field(..) => 1,
            Expr::Call(_, f, args) => {
                let own = if f.needs_shapes() { 100 } else { 3 };
                own + args.iter_mut().map(Expr::cheap_first).sum::<u32>()
            }
            Expr::Not(x) => x.cheap_first(),
            Expr::Binary(op, sides) => {
                let (left, right) = &mut **sides;
                let (l, r) = (left.cheap_first(), right.cheap_first());
                if matches!(op, Op::And | Op::Or) && r < l {
                    std::mem::swap(left, right);
                }
                l.max(r)
            }
        }
    }

    pub fn place(&self) -> Option<Place> {
        match self {
            Expr::Item(p) | Expr::Field(p, _) | Expr::Call(p, _, _) => Some(*p),
            _ => None,
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
enum Token {
    Number { text: String, unit: Option<Unit> },
    Unit,
    Text(String),
    Name(String),
    Op(Op),
    Not,
    Open,
    Close,
    Comma,
    Dot,
    End,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Unit {
    Mil,
    Mm,
    Inch,
    Degree,
    Femtosecond,
    Picosecond,
}

const UNITS: [(&str, Unit); 6] = [
    ("mil", Unit::Mil),
    ("mm", Unit::Mm),
    ("in", Unit::Inch),
    ("deg", Unit::Degree),
    ("fs", Unit::Femtosecond),
    ("ps", Unit::Picosecond),
];

impl Unit {
    fn apply(self, v: f64) -> f64 {
        match self {
            Unit::Mil => (v * 25_400.0).round(),
            Unit::Mm => (v * 1e6).round(),
            Unit::Inch => (v * 25.4e6).round(),
            Unit::Degree => v,
            Unit::Femtosecond => (v / 1000.0 * 1e6).round(),
            Unit::Picosecond => (v * 1e6).round(),
        }
    }
}

struct Lexer {
    chars: Vec<char>,
    at: usize,
    units: Units,
}

impl Lexer {
    fn char(&self, ahead: usize) -> char {
        self.chars.get(self.at + ahead).copied().unwrap_or('\0')
    }

    /// Every token with where it ends, which is what KiCad reports.
    fn run(mut self) -> Result<Vec<(Token, usize)>, ExprError> {
        let mut tokens: Vec<(Token, usize)> = Vec::new();
        loop {
            while self.char(0) == ' ' {
                self.at += 1;
            }
            let token = self.next()?;
            if let (Token::Unit, Some((Token::Number { unit, .. }, _))) = (&token, tokens.last_mut())
                && unit.is_none()
            {
                *unit = self.unit_before();
                continue;
            }
            let done = token == Token::End;
            tokens.push((token, self.at));
            if done {
                return Ok(tokens);
            }
        }
    }

    fn unit_ahead(&self) -> Option<(&'static str, Unit)> {
        if self.units == Units::None {
            return None;
        }
        UNITS.into_iter().find(|(name, _)| {
            let n = name.len();
            name.chars().enumerate().all(|(i, c)| self.char(i) == c)
                && !self.char(n).is_ascii_alphanumeric()
        })
    }

    fn unit_before(&self) -> Option<Unit> {
        let ends = |name: &str| {
            let start = self.at.checked_sub(name.len());
            start.is_some_and(|s| self.chars[s..self.at].iter().copied().eq(name.chars()))
        };
        UNITS.into_iter().find(|(name, _)| ends(name)).map(|(_, u)| u)
    }

    fn next(&mut self) -> Result<Token, ExprError> {
        let c = self.char(0);
        if self.at >= self.chars.len() || c == '\0' {
            return Ok(Token::End);
        }
        if c.is_ascii_digit() {
            let text = self.number();
            return Ok(Token::Number { text, unit: None });
        }
        if let Some((name, _)) = self.unit_ahead() {
            self.at += name.len();
            return Ok(Token::Unit);
        }
        if c == '\'' {
            self.at += 1;
            return Ok(Token::Text(self.string()));
        }
        if c.is_ascii_alphabetic() || c == '_' {
            let start = self.at;
            while self.char(0).is_ascii_alphanumeric() || self.char(0) == '_' {
                self.at += 1;
            }
            return Ok(Token::Name(self.chars[start..self.at].iter().collect()));
        }
        const DOUBLE: [(&str, char, Op); 6] = [
            ("==", '=', Op::Equal),
            ("!=", '=', Op::NotEqual),
            ("<=", '=', Op::LessEqual),
            (">=", '=', Op::GreaterEqual),
            ("&&", '&', Op::And),
            ("||", '|', Op::Or),
        ];
        for (sign, not_after, op) in DOUBLE {
            if sign.chars().eq([c, self.char(1)]) && self.char(2) != not_after {
                self.at += 2;
                return Ok(Token::Op(op));
            }
        }
        let token = match c {
            '+' => Token::Op(Op::Add),
            '-' => Token::Op(Op::Sub),
            '*' => Token::Op(Op::Mul),
            '/' => Token::Op(Op::Div),
            '<' => Token::Op(Op::Less),
            '>' => Token::Op(Op::Greater),
            '!' => Token::Not,
            '(' => Token::Open,
            ')' => Token::Close,
            '.' => Token::Dot,
            ',' => Token::Comma,
            '$' if self.char(1) == '{' => {
                let message = "Unresolved text variable reference".to_owned();
                return Err(ExprError { position: self.at, message });
            }
            _ => {
                let message = format!("Unrecognized character '{c}'");
                return Err(ExprError { position: self.at, message });
            }
        };
        self.at += 1;
        Ok(token)
    }

    /// Digits with one separator. A letter can be the separator, so `4k7` is 4700.
    fn number(&mut self) -> String {
        let mut text = String::new();
        let mut scale = 1.0;
        let mut separated = false;
        loop {
            let c = self.char(0);
            let infix = !text.is_empty() && self.char(1).is_ascii_digit();
            let factor = match c {
                '.' | ',' => Some(1.0),
                'p' if infix => Some(1e-12),
                'n' if infix => Some(1e-9),
                'µ' | 'μ' | 'u' if infix => Some(1e-6),
                'm' | 'L' if infix => Some(1e-3),
                'R' | 'F' if infix => Some(1.0),
                'k' | 'K' if infix => Some(1e3),
                'M' if infix => Some(1e6),
                'G' if infix => Some(1e9),
                'T' if infix => Some(1e12),
                _ => None,
            };
            match factor {
                Some(f) if !separated => {
                    separated = true;
                    scale = f;
                    text.push('.');
                }
                None if c.is_ascii_digit() => text.push(c),
                _ => break,
            }
            self.at += 1;
        }
        if scale != 1.0 {
            return format!("{:.10}", text.parse::<f64>().unwrap_or(0.0) * scale);
        }
        text
    }

    fn string(&mut self) -> String {
        let mut text = String::new();
        while self.at < self.chars.len() {
            let c = self.char(0);
            self.at += 1;
            match c {
                '\'' => break,
                '\\' if self.char(0) == '\'' => {
                    text.push('\'');
                    self.at += 1;
                }
                c => text.push(c),
            }
        }
        text
    }
}

/// The tree as written, before names get a meaning. Numbers next to nodes are positions.
#[derive(Debug)]
enum Tree {
    Number(Option<String>, Option<Unit>, usize),
    Text(String),
    Name(String, usize),
    List(Box<(Tree, Tree)>, usize),
    Dot(Box<(Tree, Tree)>, usize),
    Call(String, Option<Box<Tree>>, usize),
    Not(Box<Tree>),
    Binary(Op, Box<(Tree, Tree)>),
}

struct Parser {
    tokens: Vec<(Token, usize)>,
    at: usize,
    depth: u32,
}

const MAX_DEPTH: u32 = 200;
const NOT: u8 = 5;
const SUM: u8 = 6;
const DOT: u8 = 8;

/// The higher the number, the tighter it binds.
fn binding(token: &Token) -> Option<u8> {
    Some(match token {
        Token::Comma => 1,
        Token::Op(Op::And) => 2,
        Token::Op(Op::Or) => 3,
        Token::Op(Op::Add | Op::Sub) => SUM,
        Token::Op(Op::Mul | Op::Div) => 7,
        Token::Op(_) => 4,
        Token::Dot => DOT,
        _ => return None,
    })
}

impl Parser {
    fn peek(&self) -> &Token {
        &self.tokens[self.at].0
    }

    fn position(&self) -> usize {
        self.tokens[self.at].1
    }

    fn take(&mut self) -> (Token, usize) {
        let token = self.tokens[self.at].clone();
        self.at = (self.at + 1).min(self.tokens.len() - 1);
        token
    }

    fn unexpected(&self) -> ExprError {
        ExprError { position: self.position(), message: "Syntax error".to_owned() }
    }

    fn expression(&mut self, at_least: u8) -> Result<Tree, ExprError> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(ExprError { position: self.position(), message: "Too deeply nested".to_owned() });
        }
        let mut left = self.operand()?;
        while let Some(level) = binding(self.peek()).filter(|&b| b >= at_least) {
            let (token, position) = self.take();
            let sides = Box::new((left, self.expression(level + 1)?));
            left = match token {
                Token::Comma => Tree::List(sides, position),
                Token::Dot => Tree::Dot(sides, position),
                Token::Op(op) => Tree::Binary(op, sides),
                _ => unreachable!("only operators have a binding"),
            };
        }
        self.depth -= 1;
        Ok(left)
    }

    fn operand(&mut self) -> Result<Tree, ExprError> {
        let error = self.unexpected();
        let (token, position) = self.take();
        Ok(match token {
            Token::Number { text, unit } => Tree::Number(Some(text), unit, position),
            Token::Text(text) => Tree::Text(text),
            Token::Name(name) if self.peek() == &Token::Open => {
                self.take();
                let mut args = None;
                if self.peek() != &Token::Close {
                    args = Some(Box::new(self.expression(0)?));
                }
                self.close()?;
                Tree::Call(name, args, position)
            }
            Token::Name(name) => Tree::Name(name, position),
            Token::Open => {
                let inside = self.expression(0)?;
                self.close()?;
                inside
            }
            Token::Not => Tree::Not(Box::new(self.expression(NOT + 1)?)),
            Token::Op(Op::Add) => self.expression(SUM + 1)?,
            Token::Op(Op::Sub) => {
                let zero = Tree::Number(None, None, position);
                Tree::Binary(Op::Sub, Box::new((zero, self.expression(SUM + 1)?)))
            }
            _ => return Err(error),
        })
    }

    fn close(&mut self) -> Result<(), ExprError> {
        if self.peek() != &Token::Close {
            return Err(self.unexpected());
        }
        self.take();
        Ok(())
    }
}

struct Resolver {
    units: Units,
    numbers: u32,
    /// The last number that has no unit but should.
    unitless: Option<(usize, String)>,
}

impl Resolver {
    fn resolve(&mut self, tree: Tree) -> Result<Expr, ExprError> {
        Ok(match tree {
            Tree::Number(None, ..) => {
                self.numbers += 1;
                Expr::Number(0.0, None)
            }
            Tree::Number(Some(text), unit, position) => {
                self.numbers += 1;
                let value = text.parse().unwrap_or(0.0);
                if unit.is_none() && self.units == Units::Wanted {
                    self.unitless = Some((position, text));
                }
                Expr::Number(unit.map_or(value, |u| u.apply(value)), unit)
            }
            Tree::Text(text) => Expr::Text { pattern: crate::pattern::is_pattern(&text), text },
            Tree::Name(name, position) => match name.as_str() {
                n if n.eq_ignore_ascii_case("null") => Expr::Null,
                "L" => Expr::Layer,
                _ => Expr::Item(place(&name, position)?),
            },
            Tree::List(_, position) => {
                return Err(error(position, "Unexpected argument list outside a function call"));
            }
            Tree::Call(_, _, position) => {
                return Err(error(position, "Unknown parent of function parameters"));
            }
            Tree::Not(x) => Expr::Not(Box::new(self.resolve(*x)?)),
            Tree::Binary(op, sides) => {
                let (a, b) = *sides;
                Expr::Binary(op, Box::new((self.resolve(a)?, self.resolve(b)?)))
            }
            Tree::Dot(sides, position) => {
                let (owner, member) = *sides;
                let Some(owner) = chain(&owner) else {
                    return Err(error(position, "Unknown parent of property"));
                };
                match member {
                    Tree::Name(name, at) => field(&owner, &name, position, at)?,
                    Tree::Call(name, args, at) => self.call(&owner, &name, args, position, at)?,
                    _ => return Err(error(position, "Unrecognized property")),
                }
            }
        })
    }

    fn call(
        &mut self,
        owner: &str,
        name: &str,
        args: Option<Box<Tree>>,
        position: usize,
        at: usize,
    ) -> Result<Expr, ExprError> {
        let place = place(owner, position)?;
        let mut list = Vec::new();
        if let Some(args) = args {
            flatten(*args, &mut list);
        }
        let Some(function) = Function::from_name(name) else {
            return Err(error(at, format!("Unrecognized function '{name}'")));
        };
        let wanted = function.argument_count();
        if list.len() != wanted {
            let s = if wanted == 1 { "" } else { "s" };
            return Err(error(at, format!("Function '{name}' takes {wanted} argument{s}")));
        }
        let literal = |t: &Tree| matches!(t, Tree::Text(_) | Tree::Number(..));
        let empty = matches!(list.first(), Some(Tree::Text(t)) if t.is_empty());
        if empty && list.iter().all(literal) && function.needs_argument() {
            return Err(error(at, format!("Missing argument to '{name}'")));
        }
        let args = list.into_iter().map(|a| self.resolve(a)).collect::<Result<_, _>>()?;
        Ok(Expr::Call(place, function, args))
    }
}

fn error(position: usize, message: impl Into<String>) -> ExprError {
    ExprError { position, message: message.into() }
}

fn flatten(tree: Tree, out: &mut Vec<Tree>) {
    if let Tree::List(sides, _) = tree {
        flatten(sides.0, out);
        flatten(sides.1, out);
    } else {
        out.push(tree);
    }
}

/// `A.Parent` written back as text, if that is all there is.
fn chain(tree: &Tree) -> Option<String> {
    match tree {
        Tree::Name(name, _) => Some(name.clone()),
        Tree::Dot(sides, _) => Some(format!("{}.{}", chain(&sides.0)?, chain(&sides.1)?)),
        _ => None,
    }
}

fn place(owner: &str, position: usize) -> Result<Place, ExprError> {
    let unknown = || error(position, format!("Unrecognized item '{owner}'"));
    let mut parts = owner.split('.');
    let subject = match parts.next() {
        Some("A") => Subject::A,
        Some("B") => Subject::B,
        Some("AB") if owner == "AB" => Subject::Pair,
        _ => return Err(unknown()),
    };
    let mut up = 0u8;
    for step in parts {
        if !step.eq_ignore_ascii_case("Parent") {
            return Err(unknown());
        }
        up = up.saturating_add(1);
    }
    Ok(Place { subject, up })
}

fn field(owner: &str, name: &str, position: usize, at: usize) -> Result<Expr, ExprError> {
    if owner.eq_ignore_ascii_case("null") {
        return Ok(Expr::Null);
    }
    if owner == "L" && name.eq_ignore_ascii_case("Layer") {
        return Ok(Expr::Layer);
    }
    let place = place(owner, position)?;
    if place.subject == Subject::Pair {
        return Err(error(position, "Unrecognized item 'AB'"));
    }
    let special = [
        ("NetClass", Field::NetClass),
        ("ComponentClass", Field::ComponentClass),
        ("NetName", Field::NetName),
        ("Type", Field::Type),
    ];
    if let Some((_, f)) = special.into_iter().find(|(n, _)| n.eq_ignore_ascii_case(name)) {
        return Ok(Expr::Field(place, f));
    }
    match Property::from_name(name) {
        Some(p) => Ok(Expr::Field(place, Field::Property(p))),
        None => Err(error(at, format!("Unrecognized property '{name}'"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn number(text: &str) -> f64 {
        Expr::parse(text, Units::Degrees).unwrap().constant().0
    }

    #[test]
    fn precedence() {
        assert_eq!(number("1 + 2 * 3"), 7.0);
        assert_eq!(number("10 - 2 - 3"), 5.0);
        assert_eq!(number("-2 * 3 + 1"), -5.0);
        assert_eq!(number("0 && 0 || 1"), 0.0);
        assert_eq!(number("!1 + 1"), 0.0);
        assert_eq!(number("!1 == 0"), 1.0);
        assert_eq!(number(""), 1.0);
    }

    #[test]
    fn numbers_and_units() {
        assert_eq!(number("0.2mm"), 200_000.0);
        assert_eq!(number("10 mil"), 254_000.0);
        assert_eq!(number("0,5in"), 12_700_000.0);
        assert_eq!(number("4k7"), 4700.0);
        assert_eq!(number("90deg"), 90.0);
        assert_eq!(number("3ps"), 3e6);
        assert!(Expr::parse("0.2", Units::Wanted).is_err());
        assert!(Expr::parse("-0.2", Units::Wanted).is_ok());
        assert!(Expr::parse("2 * 0.2mm", Units::Wanted).is_ok());
        assert!(Expr::parse("2mm", Units::None).is_err());
    }

    #[test]
    fn names() {
        let ok = |t: &str| Expr::parse(t, Units::Wanted).is_ok();
        assert!(ok("A.NetClass == 'HV' && B.Parent.Type != 'Footprint'"));
        assert!(ok("AB.isCoupledDiffPair()"));
        assert!(ok("L == 'F.Cu' || L.Layer == 'B.Cu'"));
        assert!(!ok("A.Width > 0.2mm && a.x"));
        for bad in [
            "A.Nonsense == 1mm", "AB.Width > 1mm", "C.Width > 1mm", "A.memberOf()", "A.memberOf('')",
            "A.isPlated(1)", "isPlated()", "(1, 2)", "A.Width ==", "A.Width = 1mm", "A.Outline == 'x'",
            "A.Width > 1mm;", "${X} == 1mm", "A.Type\t== 'Pad'",
        ] {
            assert!(!ok(bad), "{bad}");
        }
    }
}
