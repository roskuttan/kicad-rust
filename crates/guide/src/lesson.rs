//! Short explanations. Each is a text file, so that anyone can write or translate one.
//!
//! The first line is the title after `# `. Then come `short:`, which says it all in one or two
//! sentences, paragraphs, figures between lines of three backquotes, `rule:` for rules of thumb,
//! `try:` for something to do right now, and `see:` with the ids of other lessons.

use crate::figure::Figure;
use std::sync::LazyLock;

#[derive(Clone, PartialEq, Debug)]
pub enum Block {
    Text(String),
    Rule(String),
    Try(String),
    Figure(Figure),
}

#[derive(Clone, PartialEq, Debug)]
pub struct Lesson {
    pub id: &'static str,
    pub title: String,
    pub short: String,
    pub blocks: Vec<Block>,
    pub see: Vec<String>,
}

macro_rules! texts {
    ($($id:literal)*) => {
        &[$(($id, include_str!(concat!("../lessons/en/", $id, ".md"))),)*]
    };
}

/// In the order in which one would read them.
const TEXTS: &[(&str, &str)] = texts! {
    "schematic" "net" "open-pin" "reference" "value" "led" "power" "ground" "outputs"
    "footprint" "update" "edge" "layers" "placement" "courtyard"
    "tracks" "current" "via" "ground-plane" "heat" "decoupling" "crystal" "return-path" "impedance" "pairs" "fly-by" "noise"
    "mask" "silkscreen" "checks" "files"
};

static LESSONS: LazyLock<Vec<Lesson>> = LazyLock::new(|| {
    // A test reads them all, so none is left out here.
    TEXTS.iter().filter_map(|(id, text)| parse(id, text).ok()).collect()
});

pub fn lessons() -> &'static [Lesson] {
    &LESSONS
}

pub fn lesson(id: &str) -> Option<&'static Lesson> {
    LESSONS.iter().find(|l| l.id == id)
}

fn parse(id: &'static str, text: &str) -> Result<Lesson, String> {
    let mut lines = text.lines();
    let title = lines.next().and_then(|l| l.strip_prefix("# ")).ok_or("no title")?;
    let mut lesson = Lesson {
        id,
        title: title.trim().to_owned(),
        short: String::new(),
        blocks: Vec::new(),
        see: Vec::new(),
    };
    let mut paragraph = String::new();
    loop {
        let line = lines.next();
        if let Some(size) = line.and_then(|l| l.strip_prefix("```figure ")) {
            finish(&mut paragraph, &mut lesson);
            let drawn = lines.by_ref().take_while(|l| !l.starts_with("```"));
            lesson.blocks.push(Block::Figure(Figure::parse(size.trim(), drawn)?));
            continue;
        }
        match line.map(str::trim) {
            None => {
                finish(&mut paragraph, &mut lesson);
                break;
            }
            Some("") => finish(&mut paragraph, &mut lesson),
            Some(l) => {
                if !paragraph.is_empty() {
                    paragraph.push(' ');
                }
                paragraph.push_str(l);
            }
        }
    }
    if lesson.short.is_empty() { Err("no short: line".to_owned()) } else { Ok(lesson) }
}

fn finish(paragraph: &mut String, lesson: &mut Lesson) {
    let text = std::mem::take(paragraph);
    let after = |mark: &str| text.strip_prefix(mark).map(|t| t.trim().to_owned());
    if let Some(short) = after("short:") {
        lesson.short = short;
    } else if let Some(rule) = after("rule:") {
        lesson.blocks.push(Block::Rule(rule));
    } else if let Some(t) = after("try:") {
        lesson.blocks.push(Block::Try(t));
    } else if let Some(see) = after("see:") {
        lesson.see = see.split(',').map(|s| s.trim().to_owned()).collect();
    } else if !text.is_empty() {
        lesson.blocks.push(Block::Text(text));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::figure::Mark;

    #[test]
    fn every_lesson_can_be_read() {
        for (id, text) in TEXTS {
            let l = parse(id, text).unwrap_or_else(|e| panic!("{id}: {e}"));
            assert!(l.title.chars().count() <= 48, "{id}: the title is long");
            assert!(l.short.chars().count() <= 260, "{id}: the short version is long");
            for s in &l.see {
                assert!(TEXTS.iter().any(|t| t.0 == s && s != id), "{id} sends one to {s}");
            }
            for b in &l.blocks {
                if let Block::Figure(f) = b {
                    assert!(f.size[0] <= 332.0 && f.size[1] <= 220.0, "{id}: {:?}", f.size);
                    inside(id, f);
                }
            }
        }
    }

    fn inside(id: &str, f: &Figure) {
        let ok =
            |p: &[f32; 2]| p[0] >= 0.0 && p[1] >= 0.0 && p[0] <= f.size[0] && p[1] <= f.size[1];
        for m in &f.marks {
            let points = match m {
                Mark::Line { points, .. } | Mark::Flow { points, .. } => points.clone(),
                Mark::Box { at, size, .. } | Mark::Frame { at, size, .. } => {
                    vec![*at, [at[0] + size[0], at[1] + size[1]]]
                }
                Mark::Dot { at, .. } | Mark::Text { at, .. } => vec![*at],
            };
            assert!(points.iter().all(ok), "{id}: {m:?} is outside");
        }
    }
}
