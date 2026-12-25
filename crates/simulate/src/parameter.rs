//! What the parameters of the models are called and what they mean.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::{Arc, LazyLock};

/// The sort of a parameter, to list similar ones together.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Group {
    Main,
    Geometry,
    Ac,
    Dc,
    Capacitance,
    Temperature,
    Noise,
    Limits,
    Port,
    Advanced,
    /// It is either there or not.
    Flag,
    /// Another name for a parameter with the same id.
    Alias,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Parameter {
    /// Ends with `_` if a parameter of the part has the same name.
    pub name: Cow<'static, str>,
    pub id: u32,
    pub group: Group,
    /// Stands on the line of the part, not on that of its model.
    pub on_part: bool,
    pub unit: Cow<'static, str>,
    pub default: Cow<'static, str>,
    pub about: &'static str,
    /// The name in SPICE if it is another one.
    spice_name: &'static str,
    /// The only values there are, if they are few.
    pub choices: Vec<&'static str>,
}

impl Parameter {
    /// One that a subcircuit has.
    pub(crate) fn of_subcircuit(name: String, default: String) -> Parameter {
        Parameter {
            name: name.into(),
            id: 0,
            group: Group::Main,
            on_part: true,
            unit: "".into(),
            default: default.into(),
            about: "",
            spice_name: "",
            choices: Vec::new(),
        }
    }

    /// What it is called in a netlist.
    pub fn spice_name(&self) -> &str {
        match self.spice_name {
            "" => self.name.strip_suffix('_').unwrap_or(&self.name),
            name => name,
        }
    }

    /// `y` is a source's voltage or current.
    fn read(line: &'static str, y: &'static str) -> Option<Parameter> {
        let mut columns = line.split('\t');
        let name = columns.next()?;
        let id = columns.next()?.parse().ok()?;
        let marks = columns.next()?;
        let mut next = || columns.next().unwrap_or("");
        let (unit, default, about, spice_name) = (next(), next(), next(), next());
        let group = match marks.chars().next()? {
            'p' => Group::Main,
            'g' => Group::Geometry,
            'a' => Group::Ac,
            'd' => Group::Dc,
            'c' => Group::Capacitance,
            't' => Group::Temperature,
            'n' => Group::Noise,
            'l' => Group::Limits,
            's' => Group::Port,
            'v' => Group::Advanced,
            'f' => Group::Flag,
            'x' => Group::Alias,
            _ => return None,
        };
        Some(Parameter {
            name: name.into(),
            id,
            group,
            on_part: marks.ends_with('i'),
            unit: match unit.contains('$') {
                true => unit.replace('$', y).into(),
                false => unit.into(),
            },
            default: default.into(),
            about,
            spice_name,
            choices: next().split_whitespace().collect(),
        })
    }
}

/// The pins and parameters of a kind of model.
#[derive(Clone, Debug, Default)]
pub struct Table {
    /// Names in `<...>` are pins that a part can do without.
    pub pins: Vec<&'static str>,
    pub parameters: Arc<[Parameter]>,
}

/// The lines of all tables. One starts with its name, its pins and what it is about.
type Sections = HashMap<&'static str, (&'static str, Vec<&'static str>)>;

fn sections() -> Sections {
    let mut all = Sections::new();
    // The second one lists the parameters that ngspice's models have.
    for text in [include_str!("basic.txt"), include_str!("ngspice.txt")] {
        let mut name = "";
        for line in text.lines() {
            if let Some(head) = line.strip_prefix("= ") {
                let mut columns = head.split('\t');
                name = columns.next().unwrap_or("");
                all.insert(name, (columns.next().unwrap_or(""), Vec::new()));
            } else if let Some((_, lines)) = all.get_mut(name) {
                lines.push(line);
            }
        }
    }
    all
}

/// Reads a table, once for all models. `device` tells a voltage from a current source.
pub(crate) fn table(section: &'static str, device: &'static str) -> Table {
    static SECTIONS: LazyLock<Sections> = LazyLock::new(sections);
    static READ: LazyLock<std::sync::Mutex<HashMap<(&str, &str), Table>>> =
        LazyLock::new(Default::default);
    let mut read = READ.lock().unwrap_or_else(|e| e.into_inner());
    let table = read.entry((section, device)).or_insert_with(|| {
        let y = if device == "I" { "A" } else { "V" };
        let lines = |name: &str| SECTIONS.get(name).map_or(&[][..], |(_, lines)| lines);
        let mut all = lines(section).to_vec();
        if let "V" | "I" = device
            && !section.ends_with('=')
        {
            all.extend(lines("AC"));
            all.extend(if device == "V" { lines("PORT") } else { &[] });
        }
        Table {
            pins: SECTIONS.get(section).map_or(Vec::new(), |s| s.0.split_whitespace().collect()),
            parameters: all.iter().filter_map(|line| Parameter::read(line, y)).collect(),
        }
    });
    table.clone()
}
