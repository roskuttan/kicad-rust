//! What the app remembers about a person, in a small text file: one thing per line, its kind
//! first.

use crate::recent::own_file;
use std::path::PathBuf;

#[derive(Clone, PartialEq, Default, Debug)]
pub struct Kept {
    /// Projects in which a course is taken: the schematic, and the id of the course.
    pub courses: Vec<(PathBuf, String)>,
    /// Lines of a newer version, which stay as they are.
    others: Vec<String>,
}

impl Kept {
    fn parse(text: &str) -> Kept {
        let mut kept = Kept::default();
        for line in text.lines().filter(|l| !l.is_empty()) {
            let course = line.strip_prefix("course ").and_then(|l| l.split_once(' '));
            match course {
                Some((id, path)) => kept.courses.push((path.into(), id.to_owned())),
                None => kept.others.push(line.to_owned()),
            }
        }
        kept
    }

    fn write(&self) -> String {
        let course = |(path, id): &(PathBuf, String)| {
            // Never two lines, whatever a folder is called.
            let path = path.to_str().filter(|p| !p.contains('\n'))?;
            Some(format!("course {id} {path}"))
        };
        let lines = self.courses.iter().filter_map(course).chain(self.others.iter().cloned());
        lines.map(|l| l + "\n").collect()
    }

    pub fn load() -> Kept {
        let text = own_file("kept", "XDG_STATE_HOME", ".local/state")
            .and_then(|f| std::fs::read_to_string(f).ok());
        Kept::parse(&text.unwrap_or_default())
    }

    /// Not being able to is no reason to bother anyone.
    pub fn save(&self) {
        let Some(file) = own_file("kept", "XDG_STATE_HOME", ".local/state") else { return };
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(file, self.write());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_kept_can_be_read_again() {
        let text = "course light /home/a b/lamp.kicad_sch\nsomething from later\n";
        let kept = Kept::parse(text);
        assert_eq!(kept.courses, [("/home/a b/lamp.kicad_sch".into(), "light".to_owned())]);
        assert_eq!(kept.write(), text);
    }
}
