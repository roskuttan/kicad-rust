//! One search for everything: parts, nets, layers and commands.

use crate::app::Command;
use crate::document::{Document, Target};
use ecad_board::NetId;
use ecad_scene::Surface;

const MOST: usize = 60;

#[derive(Clone, PartialEq, Debug)]
pub enum Action {
    Run(Command),
    Select(Target),
    Layer(Surface),
}

#[derive(Clone, PartialEq, Debug)]
pub struct Entry {
    pub kind: &'static str,
    pub title: String,
    pub note: String,
    pub action: Action,
}

/// The entries that fit `query`, the best first.
pub fn find(doc: Option<&Document>, query: &str) -> Vec<Entry> {
    let query = query.trim().to_lowercase();
    let mut found: Vec<(i32, Entry)> = Vec::new();
    for &c in Command::ALL {
        if doc.is_none() && c.needs_board() {
            continue;
        }
        let score = if query.is_empty() {
            Some(0)
        } else {
            score(&query, c.name())
        };
        if let Some(score) = score {
            let note = c.keys().to_owned();
            let title = c.name().to_owned();
            found.push((
                score,
                Entry {
                    kind: "Command",
                    title,
                    note,
                    action: Action::Run(c),
                },
            ));
        }
    }
    if let Some(doc) = doc.filter(|_| !query.is_empty()) {
        for (i, f) in doc.board.footprints.iter().enumerate() {
            let own = score(&query, f.reference());
            let value = score(&query, f.value()).map(|s| s - 400);
            let name = score(&query, &f.lib_id).map(|s| s - 600);
            if let Some(score) = own
                .max(value)
                .max(name)
                .filter(|_| !f.reference().is_empty())
            {
                let entry = Entry {
                    kind: "Part",
                    title: f.reference().to_owned(),
                    note: f.value().to_owned(),
                    action: Action::Select(Target::Footprint(i as u32)),
                };
                found.push((score, entry));
            }
        }
        for i in 1..doc.board.nets.len() as u32 {
            let net = NetId(i);
            let name = doc.net_name(net);
            // The last part of a net's path is what people call it.
            let short = name.rsplit('/').next().unwrap_or(name);
            let best = score(&query, short).max(score(&query, name).map(|s| s - 50));
            if let Some(score) = best.filter(|_| !doc.net_items(net).is_empty()) {
                let pads = doc
                    .net_items(net)
                    .iter()
                    .filter(|&&i| matches!(doc.item(i).source, ecad_scene::Source::Pad { .. }));
                let entry = Entry {
                    kind: "Net",
                    title: name.to_owned(),
                    note: match pads.count() {
                        1 => "1 pad".to_owned(),
                        n => format!("{n} pads"),
                    },
                    action: Action::Select(Target::Net(net)),
                };
                found.push((score, entry));
            }
        }
        for r in &doc.layers {
            if let Some(score) = score(&query, &r.name) {
                let (title, action) = (r.name.clone(), Action::Layer(r.surface));
                found.push((
                    score,
                    Entry {
                        kind: "Layer",
                        title,
                        note: String::new(),
                        action,
                    },
                ));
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

/// How well `text` fits a query in lower case. Higher is better.
fn score(query: &str, text: &str) -> Option<i32> {
    let text = text.to_lowercase();
    let at = text.find(query)?;
    let rest = (text.len() - query.len()).min(90) as i32;
    let starts_word = text[..at]
        .chars()
        .next_back()
        .is_none_or(|c| !c.is_alphanumeric());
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
