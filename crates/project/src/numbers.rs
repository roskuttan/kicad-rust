use serde_json::Value;
use std::collections::HashSet;

/// How the parts of a schematic get their numbers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NumberRules {
    pub order: NumberOrder,
    pub range: NumberRange,
    /// Numbers begin after this one. Only for [`NumberRange::Whole`].
    pub after: i32,
    /// References that parts have or once had, if those may not be given again.
    pub used: Option<HashSet<String>>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum NumberOrder {
    /// By columns, each from the top.
    #[default]
    LeftToRight,
    /// By rows, each from the left.
    TopToBottom,
}

/// Which numbers the parts of a sheet get.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum NumberRange {
    /// The first free one in the whole design.
    #[default]
    Whole,
    /// From 201 on sheet 2.
    Hundreds,
    /// From 2001 on sheet 2.
    Thousands,
}

impl NumberRules {
    pub(crate) fn read(schematic: &Value) -> NumberRules {
        let choice = |name: &str| schematic["annotation"][name].as_i64();
        let reuse = schematic["reuse_designators"].as_bool().unwrap_or(true);
        NumberRules {
            order: match choice("sort_order") {
                Some(1) => NumberOrder::TopToBottom,
                _ => NumberOrder::LeftToRight,
            },
            range: match choice("method") {
                Some(1) => NumberRange::Hundreds,
                Some(2) => NumberRange::Thousands,
                _ => NumberRange::Whole,
            },
            after: schematic["annotate_start_num"].as_i64().unwrap_or(0).clamp(0, 1 << 30) as i32,
            used: (!reuse).then(|| used(schematic["used_designators"].as_str().unwrap_or(""))),
        }
    }
}

/// Reads `C1-12,R7`, where a backslash is before characters that are part of a name.
fn used(list: &str) -> HashSet<String> {
    let mut parts = vec![String::new()];
    let mut chars = list.chars();
    while let Some(c) = chars.next() {
        match c {
            ',' => parts.push(String::new()),
            '\\' => parts.last_mut().unwrap().extend(chars.next()),
            _ => parts.last_mut().unwrap().push(c),
        }
    }
    let mut all = HashSet::new();
    for part in parts.into_iter().filter(|p| !p.is_empty()) {
        let split = |s: &str| {
            let prefix = s.trim_end_matches(|c: char| c.is_ascii_digit()).len();
            Some((s[..prefix].to_owned(), s[prefix..].parse::<u32>().ok()?))
        };
        let range = part.rsplit_once('-').and_then(|(from, to)| {
            let (prefix, from) = split(from).filter(|(p, _)| !p.is_empty())?;
            let to = to.parse::<u32>().ok().filter(|to| to - from.min(*to) < 1_000_000)?;
            Some((prefix, from, to))
        });
        match range {
            Some((prefix, from, to)) => all.extend((from..=to).map(|n| format!("{prefix}{n}"))),
            None => _ = all.insert(part),
        }
    }
    all
}

#[test]
fn reads_the_rules_of_a_project() {
    let json = serde_json::json!({
        "annotation": { "method": 2, "sort_order": 1 },
        "annotate_start_num": 10,
        "reuse_designators": false,
        "used_designators": "C1-3,A\\-B7,U",
    });
    let rules = NumberRules::read(&json);
    let names = ["C1", "C2", "C3", "A-B7", "U"].map(str::to_owned);
    assert_eq!((rules.order, rules.range), (NumberOrder::TopToBottom, NumberRange::Thousands));
    assert_eq!((rules.after, rules.used), (10, Some(HashSet::from(names))));
    assert_eq!(NumberRules::read(&Value::Null), NumberRules::default());
}
