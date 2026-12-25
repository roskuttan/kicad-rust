use std::fmt;

/// How much a note matters.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum Level {
    /// Good to know. Nothing needs to be done.
    Info,
    /// It came over in another form than it had.
    Changed,
    /// It is missing here, or may be wrong.
    Lost,
}

/// What the user has to know about one kind of thing.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Note {
    pub level: Level,
    pub text: String,
    /// What it is about, such as references of parts.
    pub items: Vec<String>,
}

impl Note {
    /// The note with what it is about, in one line. Long lists are cut short.
    pub fn line(&self) -> String {
        const SHOWN: usize = 12;
        let mut items: Vec<&str> = Vec::new();
        for i in &self.items {
            if !items.contains(&i.as_str()) && items.len() <= SHOWN {
                items.push(i);
            }
        }
        let more = items.len() > SHOWN;
        items.truncate(SHOWN);
        match (items.is_empty(), more) {
            (true, _) => self.text.clone(),
            (_, false) => format!("{}: {}", self.text, items.join(", ")),
            _ => {
                let n = self.items.len();
                format!("{}: {} and more ({n} in all)", self.text, items.join(", "))
            }
        }
    }
}

/// What did not come over as it was.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Report {
    pub notes: Vec<Note>,
}

impl Report {
    pub fn add(&mut self, level: Level, text: impl Into<String>) {
        self.item(level, text, "");
    }

    /// Notes with the same text become one that lists all its items.
    pub fn item(&mut self, level: Level, text: impl Into<String>, item: impl Into<String>) {
        let (text, item) = (text.into(), item.into());
        let at = self.notes.iter().position(|n| n.level == level && n.text == text);
        let at = at.unwrap_or_else(|| {
            self.notes.push(Note { level, text, items: Vec::new() });
            self.notes.len() - 1
        });
        if !item.is_empty() {
            self.notes[at].items.push(item);
        }
    }

    pub fn has_losses(&self) -> bool {
        self.notes.iter().any(|n| n.level == Level::Lost)
    }

    /// What people read above the notes of a level, from the most important on.
    pub const TITLES: [(Level, &str); 3] =
        [(Level::Lost, "Missing"), (Level::Changed, "Changed"), (Level::Info, "Good to know")];

    pub fn append(&mut self, other: Report) {
        for n in other.notes {
            if n.items.is_empty() {
                self.add(n.level, n.text);
            } else {
                n.items.into_iter().for_each(|i| self.item(n.level, n.text.as_str(), i));
            }
        }
    }
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (level, title) in Report::TITLES {
            let mut notes = self.notes.iter().filter(|n| n.level == level).peekable();
            if notes.peek().is_some() {
                writeln!(f, "{title}:")?;
            }
            for n in notes {
                writeln!(f, "  {}", n.line())?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_notes_are_joined() {
        let mut r = Report::default();
        r.item(Level::Changed, "Square holes became round", "J1");
        r.item(Level::Changed, "Square holes became round", "J2");
        r.add(Level::Lost, "Splines");
        assert_eq!(r.notes.len(), 2);
        assert_eq!(
            r.to_string(),
            "Missing:\n  Splines\nChanged:\n  Square holes became round: J1, J2\n"
        );
    }
}
