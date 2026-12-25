//! What a design rule is about. Altium says it as a query, such as
//! `InNetClass('Power') and not IsVia`.

use std::collections::HashMap;
use std::fmt;

/// A query, taken apart.
#[derive(Clone, PartialEq, Debug)]
pub enum Scope {
    All,
    Nothing,
    And(Box<Scope>, Box<Scope>),
    Or(Box<Scope>, Box<Scope>),
    Not(Box<Scope>),
    /// A function in lower case with its first argument.
    Is(String, String),
    /// Name, sign and value, such as `padisplated = 'False'`.
    Compare(String, String, String),
    Unknown(String),
}

#[derive(Clone, PartialEq, Debug)]
enum Token {
    Word(String),
    Text(String),
    Sign(String),
}

fn tokens(s: &str) -> Vec<Token> {
    let c: Vec<char> = s.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < c.len() {
        match c[i] {
            q @ ('\'' | '"') => {
                let mut text = String::new();
                i += 1;
                while i < c.len() {
                    if c[i] == q {
                        // Two of them stand for one inside the text.
                        if c.get(i + 1) != Some(&q) {
                            break;
                        }
                        i += 1;
                    }
                    text.push(c[i]);
                    i += 1;
                }
                i += 1;
                out.push(Token::Text(text));
            }
            w if w.is_alphanumeric() || matches!(w, '_' | '.' | '*' | '?' | '-') => {
                let start = i;
                while i < c.len()
                    && (c[i].is_alphanumeric() || matches!(c[i], '_' | '.' | '*' | '?' | '-'))
                {
                    i += 1;
                }
                out.push(Token::Word(c[start..i].iter().collect()));
            }
            ' ' | '\t' | '\r' | '\n' => i += 1,
            _ => {
                let two: String = c[i..(i + 2).min(c.len())].iter().collect();
                let sign = if ["<>", "<=", ">=", "&&", "||"].contains(&two.as_str()) {
                    two
                } else {
                    c[i].to_string()
                };
                i += sign.chars().count();
                out.push(Token::Sign(sign));
            }
        }
    }
    out
}

struct Parser {
    tokens: Vec<Token>,
    at: usize,
    depth: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at)
    }

    fn word(&mut self, words: &[&str]) -> bool {
        let yes = match self.peek() {
            Some(Token::Word(w) | Token::Sign(w)) => {
                words.iter().any(|x| x.eq_ignore_ascii_case(w))
            }
            _ => false,
        };
        self.at += usize::from(yes);
        yes
    }

    fn any_of(&mut self) -> Option<Scope> {
        let mut a = self.all_of()?;
        while self.word(&["or", "||"]) {
            a = Scope::Or(Box::new(a), Box::new(self.all_of()?));
        }
        Some(a)
    }

    fn all_of(&mut self) -> Option<Scope> {
        let mut a = self.one()?;
        while self.word(&["and", "&&"]) {
            a = Scope::And(Box::new(a), Box::new(self.one()?));
        }
        Some(a)
    }

    fn one(&mut self) -> Option<Scope> {
        // Nobody writes deeper ones by hand.
        if self.depth > 200 {
            return None;
        }
        self.depth += 1;
        let out = self.one_inside();
        self.depth -= 1;
        out
    }

    fn one_inside(&mut self) -> Option<Scope> {
        if self.word(&["not", "!"]) {
            return Some(Scope::Not(Box::new(self.one()?)));
        }
        if self.word(&["("]) {
            let inside = self.any_of()?;
            return self.word(&[")"]).then_some(inside);
        }
        let Some(Token::Word(name)) = self.peek().cloned() else { return None };
        self.at += 1;
        let name = name.to_lowercase();
        let mut argument = String::new();
        if self.word(&["("]) {
            while !self.word(&[")"]) {
                match self.peek()? {
                    Token::Text(t) | Token::Word(t) if argument.is_empty() => {
                        argument.clone_from(t)
                    }
                    _ => {}
                }
                self.at += 1;
            }
        }
        if let Some(Token::Sign(s)) = self.peek().cloned()
            && ["=", "<>", "<", ">", "<=", ">="].contains(&s.as_str())
        {
            self.at += 1;
            let (Token::Text(value) | Token::Word(value) | Token::Sign(value)) =
                self.peek()?.clone();
            self.at += 1;
            return Some(Scope::Compare(name, s, value));
        }
        Some(match name.as_str() {
            "all" | "true" => Scope::All,
            "false" | "none" => Scope::Nothing,
            _ => Scope::Is(name, argument),
        })
    }
}

/// The kind of a thing a query can be asked about.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum What {
    #[default]
    Pad,
    Via,
    Polygon,
}

/// A thing a query can be asked about.
#[derive(Clone, Debug, Default)]
pub struct Subject<'a> {
    pub what: What,
    pub net: &'a str,
    /// The part it belongs to. Empty if there is none.
    pub component: &'a str,
    pub footprint: &'a str,
    pub pins: usize,
    /// The name of a polygon, or that of a pad.
    pub name: &'a str,
    pub top: bool,
    pub bottom: bool,
    pub inner: bool,
    pub hole: bool,
    pub plated: bool,
}

/// Members of the classes of a board, by the name of the class in lower case.
#[derive(Clone, Debug, Default)]
pub struct Classes {
    pub nets: HashMap<String, Vec<String>>,
    pub components: HashMap<String, Vec<String>>,
    pub polygons: HashMap<String, Vec<String>>,
    pub pads: HashMap<String, Vec<String>>,
    /// Names of differential pairs.
    pub pairs: HashMap<String, Vec<String>>,
    /// Name, positive and negative net of each pair.
    pub pair_nets: Vec<(String, String, String)>,
    /// Names of the classes as they were written, by the same in lower case.
    pub written: HashMap<String, String>,
}

impl Classes {
    pub fn written<'a>(&'a self, name: &'a str) -> &'a str {
        self.written.get(&name.to_lowercase()).map_or(name, String::as_str)
    }
}

/// Compares names as Altium does: without case, and with `*` and `?`.
pub fn matches(pattern: &str, name: &str) -> bool {
    fn go(p: &[char], n: &[char]) -> bool {
        match p.split_first() {
            None => n.is_empty(),
            Some(('*', rest)) => (0..=n.len()).any(|i| go(rest, &n[i..])),
            Some((c, rest)) => {
                n.split_first().is_some_and(|(d, n)| (*c == '?' || c == d) && go(rest, n))
            }
        }
    }
    let lower = |s: &str| s.to_lowercase().chars().collect::<Vec<char>>();
    if !pattern.contains(['*', '?']) {
        return pattern.to_lowercase() == name.to_lowercase();
    }
    go(&lower(pattern), &lower(name))
}

fn in_class(classes: &HashMap<String, Vec<String>>, class: &str, name: &str) -> bool {
    let has = |m: &Vec<String>| m.iter().any(|m| m.eq_ignore_ascii_case(name));
    !name.is_empty() && classes.iter().any(|(k, members)| matches(class, k) && has(members))
}

impl Scope {
    pub fn parse(s: &str) -> Scope {
        let mut p = Parser { tokens: tokens(s), at: 0, depth: 0 };
        if p.tokens.is_empty() {
            return Scope::All;
        }
        match p.any_of() {
            Some(scope) if p.at == p.tokens.len() => scope,
            _ => Scope::Unknown(s.to_owned()),
        }
    }

    pub fn is_all(&self) -> bool {
        *self == Scope::All
    }

    /// Whether `s` is meant. `None` if that cannot be told.
    pub fn holds(&self, s: &Subject, c: &Classes) -> Option<bool> {
        Some(match self {
            Scope::All => true,
            Scope::Nothing => false,
            Scope::Not(a) => !a.holds(s, c)?,
            Scope::And(a, b) => match (a.holds(s, c), b.holds(s, c)) {
                (Some(false), _) | (_, Some(false)) => false,
                (Some(true), Some(true)) => true,
                _ => return None,
            },
            Scope::Or(a, b) => match (a.holds(s, c), b.holds(s, c)) {
                (Some(true), _) | (_, Some(true)) => true,
                (Some(false), Some(false)) => false,
                _ => return None,
            },
            Scope::Is(name, arg) => return is(name, arg, s, c),
            Scope::Compare(name, sign, value) => {
                let equal = match name.as_str() {
                    "padisplated" => {
                        s.what == What::Pad && s.plated == value.eq_ignore_ascii_case("true")
                    }
                    "net" => matches(value, s.net),
                    "component" => matches(value, s.component),
                    "name" => matches(value, s.name),
                    "comppincount" => {
                        let n: usize = value.parse().ok()?;
                        return Some(match sign.as_str() {
                            "=" => s.pins == n,
                            "<>" => s.pins != n,
                            "<" => s.pins < n,
                            ">" => s.pins > n,
                            "<=" => s.pins <= n,
                            _ => s.pins >= n,
                        });
                    }
                    _ => return None,
                };
                match sign.as_str() {
                    "=" => equal,
                    "<>" => !equal,
                    _ => return None,
                }
            }
            Scope::Unknown(_) => return None,
        })
    }
}

fn is(name: &str, arg: &str, s: &Subject, c: &Classes) -> Option<bool> {
    let mine = |p: &&(String, String, String)| {
        p.1.eq_ignore_ascii_case(s.net) || p.2.eq_ignore_ascii_case(s.net)
    };
    let mut pairs = c.pair_nets.iter().filter(mine);
    let copper = s.top || s.bottom || s.inner;
    Some(match name {
        "innet" => matches(arg, s.net),
        "inanynet" => !s.net.is_empty(),
        "innetclass" => {
            // This class has all nets, and is not in the file.
            matches(arg, "all nets") && !s.net.is_empty() || in_class(&c.nets, arg, s.net)
        }
        "incomponent" | "incmp" => matches(arg, s.component),
        "inanycomponent" => !s.component.is_empty(),
        "incomponentclass" => {
            matches(arg, "all components") && !s.component.is_empty()
                || in_class(&c.components, arg, s.component)
        }
        "hasfootprint" => !s.component.is_empty() && matches(arg, s.footprint),
        "indifferentialpair" => pairs.any(|p| matches(arg, &p.0)),
        "inanydifferentialpair" => pairs.next().is_some(),
        "indifferentialpairclass" => {
            let all = matches(arg, "all differential pairs");
            pairs.any(|p| all || in_class(&c.pairs, arg, &p.0))
        }
        "inpoly" | "inpolygon" | "ispoly" | "ispolygon" => s.what == What::Polygon,
        "innamedpolygon" => s.what == What::Polygon && matches(arg, s.name),
        "inpolygonclass" => s.what == What::Polygon && in_class(&c.polygons, arg, s.name),
        "inpadclass" => {
            s.what == What::Pad && in_class(&c.pads, arg, &format!("{}-{}", s.component, s.name))
        }
        "ispad" => s.what == What::Pad,
        "isvia" => s.what == What::Via,
        "istrack" | "isarc" | "isfill" | "isregion" | "istext" | "isdesignator" | "iscomment"
        | "isteardrop" | "iskeepout" | "iscomponent" => false,
        "issmtpad" | "issmtpin" => s.what == What::Pad && !s.hole,
        "isthrupad" | "isthrupin" => s.what == What::Pad && s.hole,
        "hole" => s.hole,
        "ontop" | "ontoplayer" => s.top && !(s.what == What::Pad && s.hole),
        "onbottom" | "onbottomlayer" => s.bottom && !(s.what == What::Pad && s.hole),
        "onmid" | "onmidlayer" => s.inner && !s.top && !s.bottom,
        "onoutside" => s.top != s.bottom,
        "onmultilayer" => s.what != What::Polygon && s.hole,
        "oncopper" => copper,
        "ontopsilkscreen" | "onbottomsilkscreen" | "onsilkscreen" | "onmechanical" => false,
        _ => return None,
    })
}

/// The name KiCad gives to the areas that are teardrops.
pub const TEARDROP: &str = "$teardrop_padvia$";

/// Says it as KiCad's rule language does.
pub struct Condition<'a> {
    /// `A` or `B`.
    pub object: char,
    /// How a net is called here.
    pub net: &'a dyn Fn(&str) -> String,
    /// Our name of a layer.
    pub layer: &'a dyn Fn(&str) -> Option<String>,
    pub classes: &'a Classes,
    /// Footprints that became several: the name in the file and ours.
    pub variants: &'a [(String, String)],
}

/// What a query needs that KiCad's rules cannot say.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Untold(pub String);

impl fmt::Display for Untold {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.0)
    }
}

fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "\\'"))
}

impl Condition<'_> {
    /// Empty for everything.
    pub fn of(&self, s: &Scope) -> Result<String, Untold> {
        let o = self.object;
        Ok(match s {
            Scope::All => String::new(),
            Scope::Nothing => "0 == 1".to_owned(),
            Scope::And(a, b) => match (self.of(a)?, self.of(b)?) {
                (a, b) if a.is_empty() => b,
                (a, b) if b.is_empty() => a,
                (a, b) => format!("({a} && {b})"),
            },
            Scope::Or(a, b) => match (self.of(a)?, self.of(b)?) {
                (a, b) if a.is_empty() || b.is_empty() => String::new(),
                (a, b) => format!("({a} || {b})"),
            },
            Scope::Not(a) => match self.of(a)? {
                a if a.is_empty() => "0 == 1".to_owned(),
                a => format!("!({a})"),
            },
            Scope::Is(name, arg) => self.is(name, arg)?,
            Scope::Compare(name, sign, value) if sign == "=" || sign == "<>" => {
                let yes = match name.as_str() {
                    "padisplated" => {
                        let op = if value.eq_ignore_ascii_case("true") { "!=" } else { "==" };
                        format!("({o}.Type == 'Pad' && {o}.Pad_Type {op} 'NPTH, mechanical')")
                    }
                    "net" => self.is("innet", value)?,
                    "component" => self.is("incomponent", value)?,
                    _ => return Err(Untold(name.clone())),
                };
                if sign == "=" { yes } else { format!("!({yes})") }
            }
            Scope::Compare(name, ..) => return Err(Untold(name.clone())),
            Scope::Unknown(text) => return Err(Untold(text.clone())),
        })
    }

    fn is(&self, name: &str, arg: &str) -> Result<String, Untold> {
        let o = self.object;
        let kind = |k: &str| format!("{o}.Type == '{k}'");
        let on = |l: &str| format!("{o}.existsOnLayer('{l}')");
        let any = |all: Vec<String>| match all.len() {
            0 => "0 == 1".to_owned(),
            1 => all[0].clone(),
            _ => format!("({})", all.join(" || ")),
        };
        Ok(match name {
            "innet" if arg.is_empty() => format!("{o}.NetName == ''"),
            "innet" => format!("{o}.NetName == {}", quote(&(self.net)(arg))),
            "inanynet" => format!("{o}.NetName != ''"),
            "innetclass" if matches(arg, "all nets") => format!("{o}.NetName != ''"),
            "innetclass" => format!("{o}.hasNetclass({})", quote(self.classes.written(arg))),
            "incomponent" | "incmp" if arg.is_empty() => format!("!{o}.memberOfFootprint('*')"),
            "incomponent" | "incmp" => format!("{o}.memberOfFootprint({})", quote(arg)),
            "inanycomponent" => format!("{o}.memberOfFootprint('*')"),
            "incomponentclass" if matches(arg, "all components") => {
                format!("{o}.memberOfFootprint('*')")
            }
            "incomponentclass" => {
                format!("{o}.hasComponentClass({})", quote(self.classes.written(arg)))
            }
            "hasfootprint" => {
                let own = self
                    .variants
                    .iter()
                    .filter(|(name, _)| matches(arg, name))
                    .map(|(_, new)| new.as_str());
                let names = std::iter::once(arg).chain(own.filter(|new| !matches(arg, new)));
                any(names
                    .map(|n| format!("{o}.memberOfFootprint({})", quote(&format!("*:{n}"))))
                    .collect())
            }
            "indifferentialpair" => {
                let pairs = self.classes.pair_nets.iter().filter(|p| matches(arg, &p.0));
                let nets = pairs.flat_map(|p| [&p.1, &p.2]);
                any(nets.map(|n| format!("{o}.NetName == {}", quote(&(self.net)(n)))).collect())
            }
            "inanydifferentialpair" => format!("{o}.inDiffPair('*')"),
            "indifferentialpairclass" if matches(arg, "all differential pairs") => {
                format!("{o}.inDiffPair('*')")
            }
            "indifferentialpairclass" => {
                let c = self.classes;
                let pairs = c.pair_nets.iter().filter(|p| in_class(&c.pairs, arg, &p.0));
                let nets = pairs.flat_map(|p| [&p.1, &p.2]);
                any(nets.map(|n| format!("{o}.NetName == {}", quote(&(self.net)(n)))).collect())
            }
            "inpoly" | "inpolygon" | "ispoly" | "ispolygon" => kind("Zone"),
            "innamedpolygon" => format!("({} && {o}.Name == {})", kind("Zone"), quote(arg)),
            "inpolygonclass" => {
                let members = self.classes.polygons.iter().filter(|(k, _)| matches(arg, k));
                let names = members.flat_map(|(_, m)| m);
                let names = any(names.map(|n| format!("{o}.Name == {}", quote(n))).collect());
                format!("({} && {names})", kind("Zone"))
            }
            // Poured copper is made of regions.
            "isregion" => format!("({} || {})", kind("Zone"), kind("Graphic")),
            "isfill" => kind("Graphic"),
            "isteardrop" => format!("({} && {o}.Name == '{TEARDROP}')", kind("Zone")),
            "ispad" => kind("Pad"),
            "isvia" => kind("Via"),
            "istrack" | "isarc" => kind("Track"),
            "istext" | "isdesignator" | "iscomment" => {
                format!("({} || {})", kind("Text"), kind("Field"))
            }
            "issmtpad" | "issmtpin" => format!("({} && {o}.Pad_Type == 'SMD')", kind("Pad")),
            "isthrupad" | "isthrupin" => format!("({} && {o}.Pad_Type != 'SMD')", kind("Pad")),
            "hole" => format!("({} || ({} && {o}.Pad_Type != 'SMD'))", kind("Via"), kind("Pad")),
            "ontop" | "ontoplayer" => on("F.Cu"),
            "onbottom" | "onbottomlayer" => on("B.Cu"),
            "onoutside" => format!("({} || {})", on("F.Cu"), on("B.Cu")),
            "onmid" | "onmidlayer" => format!("(!{} && !{})", on("F.Cu"), on("B.Cu")),
            "onmultilayer" => format!("({} && {})", on("F.Cu"), on("B.Cu")),
            "ontopsilkscreen" => on("F.SilkS"),
            "onbottomsilkscreen" => on("B.SilkS"),
            "onsilkscreen" => format!("({} || {})", on("F.SilkS"), on("B.SilkS")),
            "onlayer" => match (self.layer)(arg) {
                Some(l) => on(&l),
                None => return Err(Untold(format!("OnLayer('{arg}')"))),
            },
            "istouchingroom" | "touchesroom" => format!("{o}.intersectsArea({})", quote(arg)),
            "withinroom" => format!("{o}.enclosedByArea({})", quote(arg)),
            _ => return Err(Untold(name.to_owned())),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn classes() -> Classes {
        Classes {
            nets: [("power".to_owned(), vec!["VCC".to_owned(), "GND".to_owned()])].into(),
            pair_nets: vec![("USB".to_owned(), "USB_P".to_owned(), "USB_N".to_owned())],
            ..Classes::default()
        }
    }

    fn said(s: &str) -> Result<String, Untold> {
        let c = classes();
        let condition = Condition {
            object: 'A',
            net: &|n| n.to_owned(),
            layer: &|l| (l == "Signal").then(|| "In1.Cu".to_owned()),
            classes: &c,
            variants: &[("SOT23".to_owned(), "SOT23_v2".to_owned())],
        };
        condition.of(&Scope::parse(s))
    }

    #[test]
    fn queries_are_understood() {
        let c = classes();
        let pad = Subject { net: "gnd", component: "U1", top: true, ..Subject::default() };
        let holds = |q: &str| Scope::parse(q).holds(&pad, &c);
        assert_eq!(holds("All"), Some(true));
        assert_eq!(holds("InNetClass('POWER') and not IsVia"), Some(true));
        assert_eq!(holds("InNet('G*') And (InComponent('U2') OR IsVia)"), Some(false));
        assert_eq!(holds("Weird('x')"), None);
        assert_eq!(holds("Weird('x') and IsVia"), Some(false));
        assert_eq!(holds("(((IsPad"), None);
        assert_eq!(holds("(CompPinCount < 5)"), Some(true));
        assert_eq!(holds("PadIsPlated = 'False'"), Some(true));
    }

    #[test]
    fn queries_become_conditions() {
        assert_eq!(said("All").unwrap(), "");
        assert_eq!(said("InNetClass('A') and All").unwrap(), "A.hasNetclass('A')");
        assert_eq!(
            said("InNet('it''s') or not IsVia").unwrap(),
            r"(A.NetName == 'it\'s' || !(A.Type == 'Via'))"
        );
        assert_eq!(
            said("InDifferentialPair('usb')").unwrap(),
            "(A.NetName == 'USB_P' || A.NetName == 'USB_N')"
        );
        assert_eq!(said("OnLayer('Signal')").unwrap(), "A.existsOnLayer('In1.Cu')");
        assert_eq!(
            said("HasFootprint('SOT23')").unwrap(),
            "(A.memberOfFootprint('*:SOT23') || A.memberOfFootprint('*:SOT23_v2'))"
        );
        assert_eq!(said("InxSignalClass('USB')"), Err(Untold("inxsignalclass".to_owned())));
    }

    #[test]
    fn deep_queries_do_not_crash() {
        let deep = "(".repeat(100_000) + "IsPad";
        assert!(matches!(Scope::parse(&deep), Scope::Unknown(_)));
    }
}
