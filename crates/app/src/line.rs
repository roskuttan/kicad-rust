//! Text that is being typed.

use crate::input::{Key, Mods};
use std::ops::Range;

#[derive(Clone, PartialEq, Default, Debug)]
pub struct Line {
    text: String,
    /// Byte positions in the text. What is between them is picked.
    caret: usize,
    other: usize,
    /// It can have several lines.
    pub tall: bool,
}

impl Line {
    /// Starts with all of `text` picked, so that typing replaces it.
    pub fn new(text: String) -> Line {
        Line { caret: text.len(), other: 0, text, tall: false }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn caret(&self) -> usize {
        self.caret
    }

    pub fn picked(&self) -> Range<usize> {
        self.caret.min(self.other)..self.caret.max(self.other)
    }

    /// Puts the caret somewhere. With `keep`, everything on the way there is picked.
    pub fn put(&mut self, caret: usize, keep: bool) {
        self.caret = caret.min(self.text.len());
        if !keep {
            self.other = self.caret;
        }
    }

    /// Replaces what is picked.
    pub fn insert(&mut self, new: &str) {
        let new: String = new
            .chars()
            .filter_map(|c| match c {
                '\n' if self.tall => Some(c),
                '\r' => None,
                c if c.is_control() => Some(' '),
                c => Some(c),
            })
            .collect();
        let picked = self.picked();
        self.text.replace_range(picked.clone(), &new);
        self.put(picked.start + new.len(), false);
    }

    /// Reacts to keys that move the caret, pick or delete. Gives `false` for all others.
    pub fn key(&mut self, key: Key, mods: Mods) -> bool {
        let picked = self.picked();
        // Without Shift, the first step only lets go of what is picked.
        let let_go = !mods.shift && !picked.is_empty();
        let words = mods.command || mods.alt;
        match key {
            Key::Left if let_go => self.put(picked.start, false),
            Key::Right if let_go => self.put(picked.end, false),
            Key::Left => self.put(self.step(false, words), mods.shift),
            Key::Right => self.put(self.step(true, words), mods.shift),
            Key::Home if mods.command => self.put(0, mods.shift),
            Key::End if mods.command => self.put(self.text.len(), mods.shift),
            Key::Home => self.put(self.row().start, mods.shift),
            Key::End => self.put(self.row().end, mods.shift),
            Key::Up if self.tall => self.put(self.above(), mods.shift),
            Key::Down if self.tall => self.put(self.below(), mods.shift),
            Key::Backspace | Key::Delete => {
                if picked.is_empty() {
                    self.caret = self.step(key == Key::Delete, words);
                }
                self.insert("");
            }
            Key::Letter('a') if mods.command => {
                self.other = 0;
                self.caret = self.text.len();
            }
            _ => return false,
        }
        true
    }

    /// The place one letter or word further.
    fn step(&self, forward: bool, word: bool) -> usize {
        let (before, after) = self.text.split_at(self.caret);
        let is_word = |c: char| c.is_alphanumeric();
        let far = |chars: &mut dyn Iterator<Item = char>| {
            let (mut size, mut inside) = (0, false);
            for c in chars {
                if inside && !is_word(c) {
                    break;
                }
                inside |= is_word(c);
                size += c.len_utf8();
                if !word {
                    break;
                }
            }
            size
        };
        match forward {
            true => self.caret + far(&mut after.chars()),
            false => self.caret - far(&mut before.chars().rev()),
        }
    }

    /// The line that the caret is on.
    fn row(&self) -> Range<usize> {
        let start = self.text[..self.caret].rfind('\n').map_or(0, |i| i + 1);
        let end = self.text[self.caret..].find('\n').map_or(self.text.len(), |i| self.caret + i);
        start..end
    }

    fn above(&self) -> usize {
        let row = self.row();
        if row.start == 0 {
            return 0;
        }
        let start = self.text[..row.start - 1].rfind('\n').map_or(0, |i| i + 1);
        self.same_column(row.start, start..row.start - 1)
    }

    fn below(&self) -> usize {
        let row = self.row();
        if row.end == self.text.len() {
            return row.end;
        }
        let start = row.end + 1;
        let end = self.text[start..].find('\n').map_or(self.text.len(), |i| start + i);
        self.same_column(row.start, start..end)
    }

    /// As far into `row` as the caret is into the line that starts at `from`.
    fn same_column(&self, from: usize, row: Range<usize>) -> usize {
        let column = self.text[from..self.caret].chars().count();
        let there = self.text[row.clone()].char_indices().nth(column);
        there.map_or(row.end, |(i, _)| row.start + i)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: Mods = Mods { command: false, shift: false, alt: false };
    const SHIFT: Mods = Mods { shift: true, ..NONE };
    const COMMAND: Mods = Mods { command: true, ..NONE };

    #[test]
    fn typing_replaces_what_was_there_first() {
        let mut l = Line::new("10k".into());
        l.insert("4.7");
        l.insert("k\n");
        assert_eq!((l.text(), l.caret()), ("4.7k ", 5));
    }

    #[test]
    fn keys_move_pick_and_delete() {
        let mut l = Line::new("µ 100 nF".into());
        l.key(Key::Left, NONE);
        assert_eq!(l.caret(), 0);
        l.key(Key::Right, NONE);
        assert_eq!(l.caret(), 2);
        l.key(Key::Right, COMMAND);
        assert_eq!(&l.text()[..l.caret()], "µ 100");
        l.key(Key::Left, SHIFT);
        l.key(Key::Left, SHIFT);
        assert_eq!(&l.text()[l.picked()], "00");
        l.key(Key::Delete, NONE);
        assert_eq!(l.text(), "µ 1 nF");
        l.key(Key::End, NONE);
        l.key(Key::Backspace, COMMAND);
        assert_eq!(l.text(), "µ 1 ");
        l.key(Key::Letter('a'), COMMAND);
        l.key(Key::Backspace, NONE);
        assert_eq!(l.text(), "");
        l.key(Key::Backspace, NONE);
    }

    #[test]
    fn up_and_down_keep_the_column() {
        let mut l = Line { tall: true, ..Line::new("first\nab\nthird".into()) };
        l.put(3, false);
        l.key(Key::Down, NONE);
        assert_eq!(l.caret(), 8);
        l.key(Key::Down, NONE);
        assert_eq!(l.caret(), 11);
        l.key(Key::Up, NONE);
        l.key(Key::Up, NONE);
        l.key(Key::Home, SHIFT);
        assert_eq!(&l.text()[l.picked()], "fi");
        l.key(Key::Up, NONE);
        l.key(Key::Up, NONE);
        assert_eq!(l.caret(), 0);
    }
}
