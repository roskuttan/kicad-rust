//! Scripts that a person has: the one being written, those in files, and those that were put
//! aside without a file. All of it lasts when the app closes.

use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// Files in the list.
const FILES: usize = 12;
/// Scripts without a file. More than anyone looks through, so that none is missed.
const ASIDE: usize = 50;

/// The scripts of one kind, for boards or for schematics.
#[derive(Clone, PartialEq, Default, Debug)]
pub(crate) struct Book {
    /// What is being written.
    pub text: String,
    /// Its file, if it has one.
    pub file: Option<PathBuf>,
    /// The text that would not be lost: as in the file, or an example.
    pub saved: String,
    /// Files that were used, the last one first.
    pub files: Vec<PathBuf>,
    /// Scripts that others were put in place of, the last one first.
    pub aside: Vec<String>,
}

/// Text as it is in a script: one kind of line end, and no tabs.
pub(crate) fn plain(text: &str) -> String {
    text.trim_start_matches('\u{feff}').replace("\r\n", "\n").replace('\t', "    ")
}

pub(crate) fn read(file: &Path) -> std::io::Result<String> {
    std::fs::read_to_string(file).map(|t| plain(&t))
}

impl Book {
    pub fn is_unsaved(&self) -> bool {
        self.text != self.saved && !self.text.trim().is_empty()
    }

    /// Goes on with another script. One that is in no file is put aside.
    pub fn replace(&mut self, text: String, file: Option<PathBuf>, is_saved: bool) {
        if self.is_unsaved() {
            let old = std::mem::take(&mut self.text);
            self.put_aside(old);
        }
        self.aside.retain(|a| *a != text);
        self.saved = if is_saved { text.clone() } else { String::new() };
        self.text = text;
        if let Some(file) = &file {
            self.used(file);
        }
        self.file = file;
    }

    pub fn put_aside(&mut self, text: String) {
        if text.trim().is_empty() {
            return;
        }
        self.aside.retain(|a| *a != text);
        self.aside.insert(0, text);
        self.aside.truncate(ASIDE);
    }

    fn used(&mut self, file: &Path) {
        self.files.retain(|f| f != file);
        self.files.insert(0, file.to_owned());
        self.files.truncate(FILES);
    }

    /// Writes the script to a file. Gives `true` if another program had written to it since; its
    /// text is put aside then.
    pub fn save(&mut self, file: PathBuf) -> std::io::Result<bool> {
        let there = read(&file).ok().filter(|t| *t != self.text && *t != self.saved);
        let there = there.filter(|_| self.file.as_ref() == Some(&file));
        let place = std::fs::canonicalize(&file).unwrap_or_else(|_| file.clone());
        crate::change::write(&place, self.text.as_bytes())?;
        let is_other = there.is_some();
        there.into_iter().for_each(|t| self.put_aside(t));
        self.saved = self.text.clone();
        self.used(&file);
        self.file = Some(file);
        Ok(is_other)
    }

    fn to_json(&self) -> Value {
        let path = |p: &PathBuf| p.to_str().map(str::to_owned);
        json!({
            "text": self.text,
            "file": self.file.as_ref().and_then(path),
            "files": self.files.iter().filter_map(path).collect::<Vec<_>>(),
            "aside": self.aside,
        })
    }

    fn from_json(v: &Value) -> Book {
        let texts = |v: &Value| -> Vec<String> {
            let all = v.as_array().into_iter().flatten().filter_map(Value::as_str);
            all.map(str::to_owned).collect()
        };
        let file = v["file"].as_str().map(PathBuf::from);
        Book {
            text: v["text"].as_str().unwrap_or("").to_owned(),
            saved: file.as_ref().and_then(|f| read(f).ok()).unwrap_or_default(),
            file,
            files: texts(&v["files"]).into_iter().map(PathBuf::from).collect(),
            aside: texts(&v["aside"]),
        }
    }

    /// Takes over what another window of the app has kept, without losing its script.
    fn join(&mut self, other: Book) {
        if other.is_unsaved() && other.text != self.text {
            self.put_aside(other.text);
        }
        for text in other.aside {
            if text != self.text && !self.aside.contains(&text) {
                self.aside.push(text);
            }
        }
        for file in other.files {
            if !self.files.contains(&file) {
                self.files.push(file);
            }
        }
        self.aside.truncate(ASIDE);
        self.files.truncate(FILES);
    }
}

/// Where the scripts are kept, and what is there.
#[derive(Default)]
pub(crate) struct Store {
    /// Without one, scripts last until the app closes.
    file: Option<PathBuf>,
    there: String,
}

fn parse(text: &str) -> Option<[Book; 2]> {
    let all: Value = serde_json::from_str(text).ok()?;
    Some(["board", "schematic"].map(|kind| Book::from_json(&all[kind])))
}

impl Store {
    pub fn open(file: PathBuf) -> (Store, [Book; 2]) {
        let there = std::fs::read_to_string(&file).unwrap_or_default();
        let books = parse(&there);
        if books.is_none() && !there.is_empty() {
            // Not understood, but it may hold someone's work.
            let _ = std::fs::rename(&file, file.with_extension("old"));
        }
        (Store { file: Some(file), there }, books.unwrap_or_default())
    }

    /// Writes the books down, together with what another window has written since.
    pub fn keep(&mut self, books: &mut [Book; 2], gone: &[String]) {
        let Some(file) = &self.file else { return };
        let there = std::fs::read_to_string(file).unwrap_or_default();
        if there != self.there
            && let Some(others) = parse(&there)
        {
            for (own, mut other) in books.iter_mut().zip(others) {
                other.aside.retain(|a| !gone.contains(a));
                own.join(other);
            }
        }
        let all = json!({ "board": books[0].to_json(), "schematic": books[1].to_json() });
        let text = format!("{all:#}\n");
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        // Not being able to is no reason to bother anyone.
        if crate::change::write(file, text.as_bytes()).is_ok() {
            self.there = text;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ecad-book-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn nothing_is_lost_when_another_script_is_taken() {
        let mut b = Book { text: "mine".into(), ..Book::default() };
        b.replace("example".into(), None, true);
        assert_eq!((b.text.as_str(), b.aside.as_slice()), ("example", &["mine".to_owned()][..]));
        // An example is no loss.
        b.replace("mine".into(), None, false);
        assert!(b.aside.is_empty() && b.is_unsaved());
        b.replace(String::new(), None, true);
        b.replace("other".into(), None, false);
        assert_eq!(b.aside, ["mine"]);
    }

    #[test]
    fn a_file_that_changed_elsewhere_is_put_aside() {
        let dir = folder("file");
        let file = dir.join("a.kern");
        let mut b = Book { text: "one".into(), ..Book::default() };
        assert!(!b.save(file.clone()).unwrap());
        assert!(!b.is_unsaved());
        std::fs::write(&file, "two\r\n\tx").unwrap();
        b.text = "three".into();
        assert!(b.save(file.clone()).unwrap());
        assert_eq!(b.aside, ["two\n    x"]);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "three");
        assert_eq!(b.files, [file]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn two_windows_keep_the_scripts_of_both() {
        let dir = folder("windows");
        let file = dir.join("deep/scripts.json");
        let (mut a, mut mine) = Store::open(file.clone());
        let (mut b, mut other) = Store::open(file.clone());
        mine[0].text = "from a".into();
        other[0].text = "from b".into();
        other[1].text = "on sheets".into();
        a.keep(&mut mine, &[]);
        b.keep(&mut other, &[]);
        a.keep(&mut mine, &[]);
        let (_, all) = Store::open(file.clone());
        assert_eq!(
            (all[0].text.as_str(), all[0].aside.as_slice()),
            ("from a", &["from b".into()][..])
        );
        assert_eq!(all[1].aside, ["on sheets"]);

        std::fs::write(&file, "{ broken").unwrap();
        assert_eq!(Store::open(file.clone()).1, <[Book; 2]>::default());
        assert_eq!(std::fs::read_to_string(file.with_extension("old")).unwrap(), "{ broken");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
