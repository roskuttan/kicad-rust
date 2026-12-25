//! One search for everything: parts, nets, layers and commands.

use crate::app::{App, Command};
use crate::document::{Document, Goal, Target};
use crate::origin::{Origin, Word};
use crate::pages::Pages;
use ecad_board::NetId;
use ecad_guide::lessons;
use ecad_scene::Surface;
use ecad_schematic::{Item, unescape};

const MOST: usize = 60;

#[derive(Clone, PartialEq, Debug)]
pub enum Action {
    Run(Command),
    Select(Goal),
    Layer(Surface),
    /// For the other half of the project: goes there first.
    There(Command),
    /// Opens a lesson.
    Read(&'static str),
}

#[derive(Clone, PartialEq, Debug)]
pub struct Entry {
    pub kind: &'static str,
    pub title: String,
    /// What another tool calls it, if that was searched for.
    pub also: String,
    pub note: String,
    pub action: Action,
}

/// How the commands are called and which keys they have for the one who searches.
pub struct Names {
    pub origin: Origin,
    pub keys: Vec<(Command, &'static str)>,
}

impl Names {
    /// Fills in the keys of commands, which stand in a text as `{Wire}`.
    pub fn with_keys(&self, said: &str) -> String {
        let of = |name: &str| {
            let all = self.keys.iter();
            all.filter(|(c, _)| format!("{c:?}") == name).map(|k| k.1).find(|k| !k.is_empty())
        };
        let mut whole = String::new();
        let mut rest = said;
        while let Some((before, after)) = rest.split_once('{') {
            let Some((name, after)) = after.split_once('}') else { break };
            whole += before;
            // Everything can be found by its name.
            whole += of(name).or(of("Search")).unwrap_or_default();
            rest = after;
        }
        whole + rest
    }
}

impl App {
    pub fn names(&self) -> Names {
        let keys = Command::ALL.iter().map(|&c| (c, self.keys_for(c))).collect();
        Names { origin: self.origin(), keys }
    }
}

/// The entries that fit `query`, the best first.
pub fn find(doc: Option<&Document>, names: &Names, query: &str) -> Vec<Entry> {
    let query = query.trim().to_lowercase();
    let mut found: Vec<(i32, Entry)> = Vec::new();
    for &(c, keys) in &names.keys {
        let is_here = c.fits(doc);
        let place = match doc.map(Document::is_schematic) {
            _ if is_here => "",
            Some(true) if c.is_for_board() => "On the board",
            Some(false) if c.is_for_schematic() => "In the schematic",
            _ => continue,
        };
        if !is_here && query.is_empty() {
            continue;
        }
        let title = c.title(doc).to_owned();
        let own = if query.is_empty() { Some(0) } else { score(&query, &title) };
        let word = other_word(&query, c, names.origin).filter(|(s, _)| own.is_none_or(|o| o < *s));
        let score = word.as_ref().map(|w| w.0).or(own);
        if let Some(score) = score {
            let word = word.map_or(String::new(), |w| w.1);
            let also = [word.as_str(), place].join("  ").trim().to_owned();
            let action = if is_here { Action::Run(c) } else { Action::There(c) };
            let score = if is_here { score } else { score - 200 };
            let note = keys.to_owned();
            found.push((score, Entry { kind: "Command", title, also, note, action }));
        }
    }
    for lesson in lessons().iter().filter(|_| doc.is_some() && !query.is_empty()) {
        if let Some(score) = score(&query, &lesson.title).max(score(&query, lesson.id)) {
            found.push((
                score - 150,
                Entry {
                    kind: "Learn",
                    title: lesson.title.clone(),
                    also: String::new(),
                    note: String::new(),
                    action: Action::Read(lesson.id),
                },
            ));
        }
    }
    if let Some(doc) = doc.filter(|_| !query.is_empty()) {
        if let Some(pages) = &doc.pages {
            on_pages(doc, pages, &query, &mut found);
        }
        for (i, f) in doc.board.footprints.iter().enumerate() {
            let own = score(&query, f.reference());
            let value = score(&query, f.value()).map(|s| s - 400);
            let name = score(&query, &f.lib_id).map(|s| s - 600);
            if let Some(score) = own.max(value).max(name).filter(|_| !f.reference().is_empty()) {
                let entry = Entry {
                    kind: "Part",
                    title: f.reference().to_owned(),
                    also: String::new(),
                    note: f.value().to_owned(),
                    action: Action::Select(Goal::Here(Target::Part(i as u32))),
                };
                found.push((score, entry));
            }
        }
        for i in 1..doc.board.nets.len() as u32 {
            let net = NetId(i);
            let name = doc.net_name(net);
            if let Some(score) = net_score(&query, name).filter(|_| !doc.net_items(net).is_empty())
            {
                let pads = doc
                    .net_items(net)
                    .iter()
                    .filter(|&&i| matches!(doc.item(i).source, ecad_scene::Source::Pad { .. }));
                let entry = Entry {
                    kind: "Net",
                    title: name.to_owned(),
                    also: String::new(),
                    note: match pads.count() {
                        1 => "1 pad".to_owned(),
                        n => format!("{n} pads"),
                    },
                    action: Action::Select(Goal::Here(Target::Net(net))),
                };
                found.push((score, entry));
            }
        }
        for r in &doc.layers {
            if let Some(score) = score(&query, &r.name) {
                let (title, action) = (r.name.clone(), Action::Layer(r.surface));
                let (also, note) = (String::new(), String::new());
                found.push((score, Entry { kind: "Layer", title, also, note, action }));
            }
        }
    }
    if !query.is_empty() {
        found.sort_by(|(a, x), (b, y)| {
            b.cmp(a)
                .then_with(|| x.title.len().cmp(&y.title.len()))
                .then_with(|| x.title.cmp(&y.title))
        });
    }
    found.truncate(MOST);
    found.into_iter().map(|(_, e)| e).collect()
}

/// What people or another tool call a command, if it fits the query. The words of the tool that
/// one comes from count more.
fn other_word(query: &str, command: Command, origin: Origin) -> Option<(i32, String)> {
    if query.is_empty() {
        return None;
    }
    let words = Word::all().filter(|w| w.command == command);
    let scored = words.filter_map(|w| {
        let less = match w.is_from(origin) {
            true => 20,
            false if w.is_common() => 60,
            false => 250,
        };
        Some((score(query, w.word)? - less, w))
    });
    scored.max_by_key(|s| s.0).map(|(score, w)| (score, w.told(origin)))
}

/// Parts, nets and sheets of a whole schematic.
fn on_pages(doc: &Document, pages: &Pages, query: &str, found: &mut Vec<(i32, Entry)>) {
    let design = &pages.design;
    let several = design.sheets.len() > 1;
    let sheet = |i: usize| if several { pages.sheet_name(i) } else { "" };
    for p in &design.parts {
        // Power symbols have a reference that nobody sees.
        if p.reference.starts_with('#') {
            continue;
        }
        let symbol = design.symbol(p);
        let title = design.reference_with_unit(p);
        let value = unescape(&p.value);
        let other = score(query, &value).map(|s| s - 400);
        let name = score(query, &symbol.lib_id).map(|s| s - 600);
        if let Some(score) = score(query, &title).max(other).max(name) {
            let note = format!("{value}  {}", sheet(p.sheet)).trim().to_owned();
            let action = Action::Select(pages.part_goal(p));
            let also = String::new();
            found.push((score, Entry { kind: "Part", title, also, note, action }));
        }
    }
    for (i, net) in (1..).zip(&pages.nets.all) {
        let name = doc.net_name(NetId(i));
        if name.starts_with("unconnected-(") {
            continue;
        }
        if let Some(score) = net_score(query, name) {
            let pins = net.items.iter().filter(|(_, i)| {
                matches!(*i, Item::Pin { part, .. }
                    if !design.parts[part as usize].reference.starts_with('#'))
            });
            let entry = Entry {
                kind: if net.members.is_empty() { "Net" } else { "Bus" },
                title: name.to_owned(),
                also: String::new(),
                note: match (pins.count(), net.members.len()) {
                    (_, n) if n > 0 => format!("{n} nets"),
                    (1, _) => "1 pin".to_owned(),
                    (n, _) => format!("{n} pins"),
                },
                action: Action::Select(Goal::Here(Target::Net(NetId(i)))),
            };
            found.push((score, entry));
        }
    }
    for (i, s) in design.sheets.iter().enumerate().filter(|_| several) {
        if let Some(score) = score(query, &s.own_name) {
            let entry = Entry {
                kind: "Sheet",
                title: s.own_name.clone(),
                also: String::new(),
                note: format!("page {}", s.number),
                action: Action::Select(Goal::Sheet(i)),
            };
            found.push((score, entry));
        }
    }
}

/// The last part of a net's path is what people call it.
fn net_score(query: &str, name: &str) -> Option<i32> {
    let short = name.rsplit('/').next().unwrap_or(name);
    let score = score(query, short).max(score(query, name).map(|s| s - 50));
    // Names that nobody gave come after all others.
    score.map(|s| if short.starts_with("Net-(") { s - 600 } else { s })
}

/// How well `text` fits a query in lower case. Higher is better.
fn score(query: &str, text: &str) -> Option<i32> {
    let text = text.to_lowercase();
    let at = text.find(query)?;
    let rest = (text.len() - query.len()).min(90) as i32;
    let starts_word = text[..at].chars().next_back().is_none_or(|c| !c.is_alphanumeric());
    Some(match (at, rest) {
        (0, 0) => 1000,
        (0, _) => 800 - rest,
        _ if starts_word => 600 - rest,
        _ => 300 - rest,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn better_matches_score_higher() {
        let s = |t| score("r1", t);
        assert!(s("R1") > s("R10") && s("R10") > s("R100"));
        assert!(s("R100") > s("NET R1") && s("NET R1") > s("AR1"));
        assert_eq!(s("C1"), None);
    }
}
