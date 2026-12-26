//! What the window tells the app, free of any window library.

use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Button {
    Left,
    Middle,
    Right,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Key {
    /// In lower case.
    Letter(char),
    Escape,
    Enter,
    Tab,
    Space,
    Backspace,
    Delete,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    /// F1 to F12.
    F(u8),
}

impl Key {
    pub const F1: Key = Key::F(1);
    pub const F5: Key = Key::F(5);
    pub const F6: Key = Key::F(6);
    pub const F8: Key = Key::F(8);
    pub const F9: Key = Key::F(9);
}

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct Mods {
    /// Control, or Command on a Mac.
    pub command: bool,
    pub shift: bool,
    pub alt: bool,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Event {
    /// In pixels.
    Pointer([f64; 2]),
    PointerLeft,
    Press(Button),
    Release(Button),
    /// Notches of a mouse wheel, up is positive.
    Wheel(f64),
    /// Two fingers on a touchpad, in pixels.
    Scroll([f64; 2]),
    /// Fingers moving apart, as a factor.
    Pinch(f64),
    Key(Key),
    KeyUp(Key),
    Text(String),
    /// What is on the clipboard, after the app asked for it.
    Paste(String),
    Mods(Mods),
    Resize([u32; 2]),
    Scale(f64),
    /// A file is held over the window, or no longer.
    FileOver(bool),
    File(PathBuf),
    /// A new project was asked for, at `folder/name`.
    Create(PathBuf),
    /// The script gets this file.
    SaveScript(PathBuf),
    /// Where the pack of parts goes.
    SavePack(PathBuf),
    /// The graphics cards of this computer.
    Cards(Vec<crate::prefs::Card>),
    LostFocus,
}

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Cursor {
    #[default]
    Arrow,
    Hand,
    Grabbing,
    Cross,
    Text,
}
