//! Expressions, as written in braces, after `.param` or in behavioural sources.
//!
//! The text is expected in lower case; see [`crate::Reader`].

use crate::number::number;

/// A parsed expression. Names are not looked up yet.
#[derive(Clone, PartialEq, Debug)]
pub enum Expr {
    Number(f64),
    Name(String),
    Text(String),
    Negate(Box<Expr>),
    Not(Box<Expr>),
    Binary(Binary, Box<Expr>, Box<Expr>),
    /// `condition ? then : otherwise`
    Choice(Box<[Expr; 3]>),
    Call(String, Vec<Expr>),
    /// `v(a)` or `v(a, b)`
    Voltage(String, Option<String>),
    /// `i(element)`
    Current(String),
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Binary {
    Or,
    And,
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    Add,
    Subtract,
    Multiply,
    Divide,
    /// `%`
    Remainder,
    /// `\`, which drops the fraction
    DivideWhole,
    Power,
}

impl Expr {
    /// Parses a whole text, with or without braces around it.
    pub fn parse(text: &str) -> Result<Expr, String> {
        let (expr, end) = Expr::prefix(text)?;
        match text[end..].trim() {
            "" => Ok(expr),
            rest => Err(format!("expected an operator before `{rest}`")),
        }
    }

    /// Parses the expression at the start of `text` and says where it ends. It ends where no
    /// operator follows, as before `b` in `a=1 b=2`.
    pub fn prefix(text: &str) -> Result<(Expr, usize), String> {
        let mut parser = Parser { text, at: 0, depth: 0 };
        let expr = parser.choice()?;
        Ok((expr, parser.at))
    }
}

/// Deep enough for real models, and low enough to keep the stack safe.
const MAX_DEPTH: usize = 200;

struct Parser<'a> {
    text: &'a str,
    at: usize,
    depth: usize,
}

/// Operators by how tightly they hold their operands, loosest first. Longer spellings come first.
const LEVELS: [&[(&str, Binary)]; 6] = [
    &[("||", Binary::Or), ("|", Binary::Or)],
    &[("&&", Binary::And), ("&", Binary::And)],
    &[
        ("==", Binary::Equal),
        ("!=", Binary::NotEqual),
        ("<>", Binary::NotEqual),
        ("=", Binary::Equal),
    ],
    &[
        ("<=", Binary::LessEqual),
        (">=", Binary::GreaterEqual),
        ("<", Binary::Less),
        (">", Binary::Greater),
    ],
    &[("+", Binary::Add), ("-", Binary::Subtract)],
    &[
        ("*", Binary::Multiply),
        ("/", Binary::Divide),
        ("%", Binary::Remainder),
        ("\\", Binary::DivideWhole),
    ],
];

impl<'a> Parser<'a> {
    fn rest(&self) -> &'a str {
        &self.text[self.at..]
    }

    fn space(&mut self) {
        let rest = self.rest();
        self.at += rest.len() - rest.trim_start().len();
    }

    /// Takes `token` if it comes next, after any space.
    fn take(&mut self, token: &str) -> bool {
        let rest = self.rest();
        let trimmed = rest.trim_start();
        let found = trimmed.starts_with(token);
        if found {
            self.at += rest.len() - trimmed.len() + token.len();
        }
        found
    }

    fn expect(&mut self, token: &str) -> Result<(), String> {
        if self.take(token) { Ok(()) } else { Err(self.unexpected(&format!("`{token}`"))) }
    }

    fn unexpected(&self, wanted: &str) -> String {
        match self.rest().trim_start().split_whitespace().next() {
            Some(found) => format!("expected {wanted}, found `{found}`"),
            None => format!("expected {wanted} at the end of the expression"),
        }
    }

    fn choice(&mut self) -> Result<Expr, String> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err("the expression is nested too deeply".into());
        }
        let mut expr = self.level(0)?;
        if self.take("?") {
            let then = self.choice()?;
            self.expect(":")?;
            expr = Expr::Choice(Box::new([expr, then, self.choice()?]));
        }
        self.depth -= 1;
        Ok(expr)
    }

    fn level(&mut self, level: usize) -> Result<Expr, String> {
        let Some(operators) = LEVELS.get(level) else { return self.unary() };
        let mut left = self.level(level + 1)?;
        while let Some(op) = self.operator(operators) {
            let right = self.level(level + 1)?;
            left = Expr::Binary(op, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn operator(&mut self, operators: &[(&str, Binary)]) -> Option<Binary> {
        let next = self.rest().trim_start();
        // `**` is a power, which `unary` has taken already if it had both operands.
        if next.starts_with("**") {
            return None;
        }
        let (token, op) = operators.iter().find(|(token, _)| next.starts_with(token))?;
        self.take(token);
        Some(*op)
    }

    /// Signs hold looser than powers: `-2^2` is `-4`.
    fn unary(&mut self) -> Result<Expr, String> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err("the expression is nested too deeply".into());
        }
        let expr = if self.take("-") {
            match self.unary()? {
                Expr::Number(value) => Expr::Number(-value),
                expr => Expr::Negate(Box::new(expr)),
            }
        } else if self.take("+") {
            self.unary()?
        } else if self.take("!") || self.take("~") {
            Expr::Not(Box::new(self.unary()?))
        } else {
            self.power()?
        };
        self.depth -= 1;
        Ok(expr)
    }

    /// Powers group from the left, as in ngspice: `2^3^2` is `64`.
    fn power(&mut self) -> Result<Expr, String> {
        let mut base = self.atom()?;
        while self.take("**") || self.take("^") {
            let signed = matches!(self.rest().trim_start().chars().next(), Some('-' | '+'));
            let exponent = if signed { self.unary()? } else { self.atom()? };
            base = Expr::Binary(Binary::Power, Box::new(base), Box::new(exponent));
        }
        Ok(base)
    }

    fn atom(&mut self) -> Result<Expr, String> {
        self.space();
        let rest = self.rest();
        let Some(first) = rest.chars().next() else { return Err(self.unexpected("a value")) };
        for (open, close) in [("(", ")"), ("{", "}"), ("'", "'")] {
            if self.take(open) {
                let expr = self.choice()?;
                self.expect(close)?;
                return Ok(expr);
            }
        }
        if first == '"' {
            let end = rest[1..].find('"').ok_or("a quote is not closed")?;
            self.at += end + 2;
            return Ok(Expr::Text(rest[1..=end].to_string()));
        }
        if let Some((value, len)) = number(rest).filter(|_| first != '+' && first != '-') {
            self.at += len;
            return Ok(Expr::Number(value));
        }
        let len = rest.find(|c: char| !is_name(c)).unwrap_or(rest.len());
        if len == 0 {
            return Err(self.unexpected("a value"));
        }
        let name = &rest[..len];
        self.at += len;
        if !self.take("(") {
            return Ok(Expr::Name(name.to_string()));
        }
        match name {
            "v" => {
                let node = self.node()?;
                let other = if self.closes() { None } else { Some(self.node()?) };
                self.expect(")")?;
                Ok(Expr::Voltage(node, other))
            }
            "i" => {
                let element = self.node()?;
                self.expect(")")?;
                Ok(Expr::Current(element))
            }
            _ => {
                let mut args = Vec::new();
                while !self.closes() {
                    args.push(self.choice()?);
                    if !self.take(",") && !self.closes() {
                        return Err(self.unexpected("`,` or `)`"));
                    }
                }
                self.expect(")")?;
                Ok(Expr::Call(name.to_string(), args))
            }
        }
    }

    fn closes(&self) -> bool {
        self.rest().trim_start().starts_with(')')
    }

    /// Node names may hold characters that are operators elsewhere, such as `net+`.
    fn node(&mut self) -> Result<String, String> {
        let from = |c: char| c.is_whitespace() || c == ',';
        let rest = self.rest().trim_start_matches(from);
        let end = rest.find(|c: char| from(c) || c == '(' || c == ')').unwrap_or(rest.len());
        if end == 0 {
            return Err(self.unexpected("a name"));
        }
        self.at = self.text.len() - rest[end..].trim_start_matches(from).len();
        Ok(rest[..end].to_string())
    }
}

/// Whether a character can be part of a name in an expression.
pub(crate) fn is_name(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '.' | '#' | '$' | '@')
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes an expression with parentheses around every group.
    fn show(expr: &Expr) -> String {
        match expr {
            Expr::Number(value) => value.to_string(),
            Expr::Name(name) => name.clone(),
            Expr::Text(text) => format!("{text:?}"),
            Expr::Negate(a) => format!("-{}", show(a)),
            Expr::Not(a) => format!("!{}", show(a)),
            Expr::Binary(op, a, b) => {
                let sign = LEVELS.iter().flat_map(|level| level.iter()).find(|o| o.1 == *op);
                format!("({}{}{})", show(a), sign.map_or("^", |o| o.0), show(b))
            }
            Expr::Choice(c) => format!("({}?{}:{})", show(&c[0]), show(&c[1]), show(&c[2])),
            Expr::Call(name, args) => {
                format!("{name}({})", args.iter().map(show).collect::<Vec<_>>().join(","))
            }
            Expr::Voltage(a, None) => format!("v[{a}]"),
            Expr::Voltage(a, Some(b)) => format!("v[{a},{b}]"),
            Expr::Current(name) => format!("i[{name}]"),
        }
    }

    #[test]
    fn grouping() {
        for (text, groups) in [
            ("1+2*3", "(1+(2*3))"),
            ("a-b-c", "((a-b)-c)"),
            ("-2^2", "-(2^2)"),
            ("2^-1*x", "((2^-1)*x)"),
            ("2**3^2", "((2^3)^2)"),
            ("a>b & c<=d | !e", "(((a>b)&&(c<=d))||!e)"),
            ("a ? b : c ? d : e", "(a?b:(c?d:e))"),
            ("{a*{b+1}}", "(a*(b+1))"),
            ("'a/2k'", "(a/2000)"),
            ("limit(v(in+, 0) , -1, i(v.x1.v1)*2)", "limit(v[in+,0],-1,(i[v.x1.v1]*2))"),
            ("table(time,0,0,1ms,5)", "table(time,0,0,0.001,5)"),
            ("if(a=1, \"x.txt\", 2)", "if((a==1),\"x.txt\",2)"),
        ] {
            assert_eq!(Expr::parse(text).map(|e| show(&e)).as_deref(), Ok(groups), "{text}");
        }
    }

    #[test]
    fn ends_where_no_operator_follows() {
        let text = "v(a) * 2 tc1=5";
        let (expr, end) = Expr::prefix(text).unwrap();
        assert_eq!((show(&expr).as_str(), &text[end..]), ("(v[a]*2)", " tc1=5"));
        assert_eq!(Expr::prefix("1, 2").unwrap().1, 1);
    }

    #[test]
    fn says_what_is_wrong() {
        for (text, error) in [
            ("1+", "expected a value at the end of the expression"),
            ("(1", "expected `)` at the end of the expression"),
            ("1 2", "expected an operator before `2`"),
            ("a*)", "expected a value, found `)`"),
        ] {
            assert_eq!(Expr::parse(text), Err(error.to_string()));
        }
        assert!(Expr::parse(&"(".repeat(100_000)).is_err());
        assert!(Expr::parse(&"-".repeat(100_000)).is_err());
    }
}
