//! For people who know another tool: its keys, and the names it has for things.
//!
//! Keys that are not listed for a tool do what they do in this app. So a list only holds what
//! differs, and only what the app can do already.

use crate::app::{App, Command};
use crate::document::Document;
use crate::input::{Key, Mods};
use crate::theme;
use crate::ui::{Area, Side, id, text};
use Origin::*;
use When::*;

/// The tool whose keys are used.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Origin {
    Here,
    KiCad,
    Altium,
    Eagle,
    EasyEda,
    OrCad,
    Pads,
}

/// Where a key counts.
#[derive(Clone, Copy, PartialEq, Debug)]
enum When {
    Always,
    OnPages,
    OnBoards,
    /// While something is moved, placed or drawn.
    Held,
    /// The same, or while something is selected.
    Picked,
}

/// Keys as they are written for people: `Ctrl Shift Z`, or `P W` for one after the other.
type Keys = &'static [(When, &'static str, Command)];

const KICAD: Keys = &[
    (OnPages, "Q", Command::Unused),
    (OnPages, "X", Command::Swap),
    (OnPages, "Y", Command::Flip),
    (OnPages, "F", Command::Footprint),
    (OnPages, "U", Command::Edit),
    (OnPages, "G", Command::Move),
    (OnBoards, "D", Command::Move),
    (OnBoards, "X", Command::Track),
    (OnBoards, "6", Command::Pair),
    (OnBoards, "7", Command::Lengths),
    (OnBoards, "8", Command::Lengths),
    (OnBoards, "9", Command::Lengths),
    (OnBoards, "L", Command::Lock),
    (OnBoards, "Ctrl Shift Z", Command::Zone),
    (OnBoards, "Ctrl Shift L", Command::Line),
    (OnBoards, "Ctrl Shift A", Command::Arc),
    (OnBoards, "Ctrl Shift C", Command::Circle),
    (OnBoards, "Ctrl Shift P", Command::Polygon),
    (OnBoards, "Shift O", Command::NextLoose),
    (OnBoards, "U", Command::SelectNet),
    (Always, "`", Command::SelectNet),
    (Always, "Ctrl U", Command::Units),
];

const ALTIUM: Keys = &[
    (Held, "Space", Command::Turn),
    (Held, "Shift Space", Command::TurnBack),
    (Held, "X", Command::Swap),
    (Held, "Y", Command::Flip),
    (Held, "L", Command::Swap),
    (OnPages, "P P", Command::Part),
    (OnPages, "P W", Command::Wire),
    (OnPages, "P B", Command::Bus),
    (OnPages, "P N", Command::Label),
    (OnPages, "P O", Command::Power),
    (OnPages, "P V N", Command::Unused),
    (OnPages, "P T", Command::Text),
    (OnPages, "D U", Command::Update),
    (OnPages, "Ctrl W", Command::Wire),
    (OnBoards, "P T", Command::Track),
    (OnBoards, "P I", Command::Pair),
    (OnBoards, "U R", Command::Lengths),
    (OnBoards, "U P", Command::Lengths),
    (OnBoards, "Ctrl W", Command::Track),
    (OnBoards, "P G", Command::Zone),
    (OnBoards, "P L", Command::Line),
    (OnBoards, "P A", Command::Arc),
    (OnBoards, "P R", Command::Polygon),
    (OnBoards, "P S", Command::BoardText),
    (OnBoards, "D I", Command::Update),
    (OnBoards, "N", Command::Loose),
    (OnBoards, "L", Command::Panels),
    (OnBoards, "Ctrl F", Command::Flip),
    (OnBoards, "3", Command::Space),
    (Always, "M M", Command::Move),
    (Always, "S N", Command::SelectNet),
    (Always, "Ctrl H", Command::SelectNet),
    (Always, "J C", Command::Search),
    (Always, "E D", Command::Delete),
    (Always, "V F", Command::Fit),
    (Always, "V D", Command::Fit),
    (Always, "Ctrl Page Down", Command::Fit),
    (Always, "Page Up", Command::Closer),
    (Always, "Page Down", Command::Further),
    (Always, "T P", Command::Preferences),
    (Always, "Q", Command::Units),
    (Always, "F11", Command::Panels),
];

const EAGLE: Keys = &[
    (Always, "F3", Command::Closer),
    (Always, "F4", Command::Further),
    (Always, "Alt F2", Command::Fit),
    (Always, "F7", Command::Move),
    (Always, "F9", Command::Undo),
    (Always, "F10", Command::Redo),
    (Always, "Alt Backspace", Command::Undo),
    (Always, "Shift Alt Backspace", Command::Redo),
    // From Fusion.
    (Always, "Ctrl 2", Command::Switch),
];

const EASYEDA: Keys = &[
    (Picked, "Space", Command::Turn),
    (Picked, "X", Command::Swap),
    (OnPages, "Y", Command::Flip),
    (OnPages, "Shift F", Command::Part),
    (OnPages, "N", Command::Label),
    (OnBoards, "F", Command::Flip),
    (OnBoards, "Alt W", Command::Track),
    (OnBoards, "E", Command::Zone),
    (OnBoards, "Alt A", Command::Arc),
    (OnBoards, "Alt C", Command::Circle),
    (OnBoards, "T", Command::OnFront),
    (OnBoards, "B", Command::OnBack),
    (OnBoards, "Ctrl R", Command::Loose),
    (Always, "H", Command::SelectNet),
    (Always, "K", Command::Fit),
    (Always, "Q", Command::Units),
];

const ORCAD: Keys = &[
    (OnPages, "P", Command::Part),
    (OnPages, "F", Command::Power),
    (OnPages, "G", Command::Power),
    (OnPages, "N", Command::Label),
    (OnPages, "H", Command::Swap),
    (OnPages, "V", Command::Flip),
    (OnPages, "I", Command::Closer),
    (OnPages, "O", Command::Further),
    (OnPages, "Ctrl E", Command::Edit),
    (OnPages, "Shift A", Command::SheetAbove),
    (OnPages, "Shift D", Command::OpenSheet),
    (OnPages, "Ctrl Shift W", Command::SelectNet),
    // From Allegro.
    (OnBoards, "F3", Command::Track),
    (OnBoards, "F2", Command::Fit),
    (OnBoards, "Shift F5", Command::Duplicate),
    (OnBoards, "Shift F6", Command::Move),
    (OnBoards, "F8", Command::Undo),
    (OnBoards, "F11", Command::Closer),
    (OnBoards, "F12", Command::Further),
    (OnBoards, "Ctrl D", Command::Delete),
];

const PADS: Keys = &[
    (Held, "Tab", Command::Turn),
    (OnPages, "F2", Command::Wire),
    (OnBoards, "F2", Command::Track),
    (OnPages, "Ctrl Shift F", Command::Flip),
    (Always, "Ctrl E", Command::Move),
    (Always, "Ctrl R", Command::Turn),
    (Always, "Ctrl F", Command::Swap),
    (Always, "Ctrl Q", Command::Edit),
    (Always, "Ctrl B", Command::Fit),
    (Always, "Ctrl Alt E", Command::Fit),
    (Always, "Alt Z", Command::ZoomToSelection),
    (Always, "Page Up", Command::Closer),
    (Always, "Page Down", Command::Further),
    (Always, "S", Command::Search),
];

/// What other tools, and people, call things. The tools are left out where a word is common.
const WORDS: &[(Command, &[Origin], &[&str])] = &[
    (Command::Part, &[], &["Component", "Symbol", "Chip"]),
    (Command::Part, &[KiCad], &["Place Symbols"]),
    (Command::Part, &[Altium, OrCad], &["Place Part"]),
    (Command::Part, &[Eagle, Pads], &["Add"]),
    (Command::Part, &[EasyEda], &["Place Device"]),
    (Command::Power, &[], &["Ground", "GND", "VCC", "+5V", "+3V3", "Supply"]),
    (Command::Power, &[KiCad], &["Place Power Symbols"]),
    (Command::Power, &[Altium], &["Power Port"]),
    (Command::Power, &[EasyEda], &["Net Flag"]),
    (Command::Power, &[OrCad], &["Place Power", "Place Ground"]),
    (Command::Wire, &[], &["Connect", "Connection"]),
    (Command::Wire, &[KiCad], &["Draw Wires"]),
    (Command::Wire, &[Altium, OrCad], &["Place Wire"]),
    (Command::Wire, &[Eagle], &["Net"]),
    (Command::Bus, &[Altium, OrCad], &["Place Bus"]),
    (Command::Track, &[], &["Route", "Trace"]),
    (Command::Track, &[KiCad], &["Route Single Track"]),
    (Command::Track, &[Altium], &["Interactive Routing"]),
    (Command::Track, &[EasyEda], &["Single Routing"]),
    (Command::Track, &[OrCad], &["Add Connect"]),
    (Command::Track, &[Pads], &["Add Route"]),
    (Command::Lengths, &[], &["Length tuning", "Delay", "Skew", "Meander", "Serpentine"]),
    (
        Command::Lengths,
        &[KiCad],
        &["Tune Length of a Single Track", "Tune Length of a Differential Pair", "Tune Skew"],
    ),
    (Command::Lengths, &[Altium], &["Interactive Length Tuning"]),
    (Command::Lengths, &[EasyEda], &["Track Length Tuning"]),
    (Command::Lengths, &[OrCad], &["Delay Tune", "Auto-interactive Delay Tune"]),
    (Command::Fanout, &[], &["Fanout", "BGA escape", "Escape routing", "Dog bone", "Breakout"]),
    (Command::Fanout, &[Altium], &["Fanout Component"]),
    (Command::Fanout, &[OrCad], &["Create Fanout"]),
    (Command::Label, &[KiCad, Altium, EasyEda], &["Net Label"]),
    (Command::Label, &[OrCad], &["Net Alias"]),
    (Command::Label, &[Eagle], &["Name"]),
    (Command::Unused, &[KiCad, EasyEda], &["No Connect Flag"]),
    (Command::Unused, &[Altium], &["No ERC"]),
    (Command::Unused, &[OrCad], &["No Connect"]),
    (Command::Text, &[Altium], &["Text String"]),
    (Command::BoardText, &[Altium], &["String"]),
    (Command::BoardText, &[], &["Silkscreen text"]),
    (Command::Outline, &[], &["Board size", "Board edge", "Height limit"]),
    (Command::Outline, &[KiCad], &["Edge.Cuts"]),
    (Command::Outline, &[Altium], &["Board Shape", "Keepout outline"]),
    (Command::Outline, &[Eagle], &["Dimension"]),
    (Command::Outline, &[EasyEda, Pads], &["Board Outline"]),
    (Command::Outline, &[OrCad], &["Design Outline"]),
    (Command::Zone, &[], &["Ground plane", "Copper fill"]),
    (Command::Zone, &[KiCad], &["Filled Zone"]),
    (Command::Zone, &[Altium], &["Polygon Pour"]),
    (Command::Zone, &[Eagle], &["Polygon"]),
    (Command::Zone, &[EasyEda], &["Copper Area"]),
    (Command::Zone, &[OrCad], &["Shape Add", "Dynamic Copper"]),
    (Command::Zone, &[Pads], &["Copper Pour", "Flood"]),
    (Command::Polygon, &[Altium, EasyEda], &["Solid Region"]),
    (Command::Circle, &[Altium], &["Full Circle"]),
    (Command::Rectangle, &[Eagle], &["Rect"]),
    (Command::Move, &[KiCad], &["Drag"]),
    (Command::Turn, &[OrCad], &["Spin"]),
    (Command::Swap, &[KiCad], &["Flip", "Change Side"]),
    (Command::Swap, &[Eagle, OrCad], &["Mirror"]),
    (Command::Swap, &[Pads], &["Flip Side"]),
    (Command::Window, &[], &["New window", "Second project"]),
    (Command::Undo, &[OrCad], &["Oops"]),
    (Command::Lock, &[OrCad], &["Fix"]),
    (Command::Lock, &[Pads], &["Glue"]),
    (Command::Fields, &[KiCad], &["Autoplace Fields"]),
    (Command::Fields, &[Eagle], &["Smash"]),
    (Command::Number, &[KiCad, Altium, EasyEda, OrCad], &["Annotate"]),
    (Command::Number, &[Eagle, Pads], &["Renumber"]),
    (Command::Check, &[], &["Electrical rules", "ERC", "Errors", "Problems"]),
    (Command::Check, &[KiCad], &["Electrical Rules Checker"]),
    (Command::Check, &[Altium], &["Validate Project", "Compile"]),
    (Command::Check, &[OrCad], &["Design Rules Check"]),
    (
        Command::Simulate,
        &[],
        &["Simulation", "Thermal", "Temperature", "Voltage drop", "Power supply", "Heat map"],
    ),
    (Command::Simulate, &[KiCad], &["Simulator"]),
    (Command::Simulate, &[Altium], &["Power Analyzer", "PDN"]),
    (Command::Simulate, &[OrCad], &["PSpice", "IR Drop"]),
    (
        Command::Live,
        &[],
        &["Run", "Oscilloscope", "Scope", "Probe", "Simulation", "Press a button", "Light an LED"],
    ),
    (Command::Live, &[KiCad, OrCad], &["Transient"]),
    (Command::Live, &[Altium], &["Mixed Simulation"]),
    (
        Command::Signals,
        &[],
        &[
            "EMC",
            "EMI",
            "FCC",
            "CE",
            "CISPR",
            "Eye diagram",
            "Ringing",
            "Overshoot",
            "Termination",
            "Signal integrity",
        ],
    ),
    (Command::Signals, &[Altium], &["Signal Integrity"]),
    (
        Command::Returns,
        &[],
        &["Return path", "Return current", "Ground loop", "Loop area", "Current", "Way back"],
    ),
    (Command::Returns, &[Altium], &["Return Path"]),
    (
        Command::Analyzer,
        &[],
        &[
            "VNA",
            "Smith chart",
            "S-parameters",
            "S11",
            "S21",
            "Antenna",
            "Matching",
            "RF",
            "Impedance",
        ],
    ),
    (
        Command::Wanted,
        &[],
        &[
            "Autorouter settings",
            "Routing strategy",
            "Net order",
            "Layer directions",
            "Route some nets",
            "Via cost",
        ],
    ),
    (Command::Around, &[], &["Decoupling", "Pull-up", "Connect chips", "Missing parts"]),
    (
        Command::Blocks,
        &[],
        &["Design block", "Hierarchical sheet", "USB-C", "Power supply", "Snippet"],
    ),
    (Command::Variants, &[KiCad], &["Design variants", "Do not populate", "DNP"]),
    (Command::Variants, &[Altium], &["Project variants", "Not fitted"]),
    (Command::Variants, &[], &["Assembly", "Version", "Bill of materials", "Not mounted"]),
    (Command::Signal, &[], &["Trace", "Path", "Where does it go", "Net"]),
    (Command::Tidy, &[], &["Clean up", "Neat", "Arrange", "Beautify"]),
    (Command::Arrange, &[], &["Autoplace", "Auto placement"]),
    (Command::Arrange, &[Altium], &["Arrange Within Room"]),
    (Command::Route, &[], &["Autorouter", "Auto route"]),
    (Command::Route, &[Altium], &["Situs"]),
    (Command::Route, &[OrCad], &["Automatic Router"]),
    (Command::Fill, &[], &["Pour copper", "Refill"]),
    (Command::Fill, &[KiCad], &["Fill All Zones"]),
    (Command::Fill, &[Altium], &["Repour All"]),
    (Command::Fill, &[EasyEda], &["Rebuild Copper Area"]),
    (Command::Fill, &[OrCad], &["Update Shapes"]),
    (Command::Fill, &[Pads], &["Flood All"]),
    (Command::Footprint, &[], &["Package", "Housing"]),
    (Command::Usual, &[], &["Assign footprints"]),
    (Command::Footprint, &[Altium], &["Footprint Manager"]),
    (Command::Footprint, &[Eagle], &["Change Package"]),
    (Command::Footprint, &[Pads], &["Decal"]),
    (Command::Edit, &[], &["Properties", "Reference", "Designator"]),
    (Command::Fit, &[KiCad], &["Zoom to Fit"]),
    (Command::Fit, &[Altium], &["Fit Board", "Fit Document"]),
    (Command::Fit, &[Eagle], &["Window Fit"]),
    (Command::Fit, &[OrCad], &["Zoom Fit"]),
    (Command::Fit, &[Pads], &["Zoom Board", "Extents"]),
    (Command::Flip, &[KiCad], &["Flip Board View"]),
    (Command::Flip, &[Altium, EasyEda], &["Flip Board"]),
    (Command::Flip, &[OrCad], &["Flip Design"]),
    (Command::SelectNet, &[KiCad, EasyEda], &["Highlight Net"]),
    (Command::SelectNet, &[Eagle], &["Show"]),
    (Command::OpenSheet, &[KiCad], &["Enter Sheet"]),
    (Command::OpenSheet, &[OrCad], &["Descend Hierarchy"]),
    (Command::OpenSheet, &[Pads], &["Push Hierarchy"]),
    (Command::SheetAbove, &[KiCad], &["Leave Sheet"]),
    (Command::SheetAbove, &[OrCad], &["Ascend Hierarchy"]),
    (Command::SheetAbove, &[Pads], &["Pop Hierarchy"]),
    (Command::Units, &[], &["Millimetres", "Inches", "Mils"]),
    (Command::Units, &[Altium], &["Toggle Units"]),
    (Command::Switch, &[KiCad], &["PCB Editor", "Schematic Editor"]),
    (Command::Switch, &[Eagle], &["Switch to board"]),
    (Command::Whole, &[], &["One click board", "Place and route", "Autoplace and autoroute"]),
    (
        Command::Compare,
        &[],
        &["Smallest board", "Cheapest board", "Shrink the board", "Side by side"],
    ),
    (Command::Update, &[], &["Convert schematic to PCB", "Send to board"]),
    (Command::Update, &[KiCad], &["Update PCB from Schematic"]),
    (Command::Update, &[Altium], &["Update PCB Document", "Import Changes", "ECO"]),
    (Command::Update, &[EasyEda], &["Import Changes"]),
    (Command::Update, &[OrCad], &["Netrev", "Create Netlist"]),
    (Command::Update, &[Pads], &["Send Netlist", "ECO"]),
    (Command::Loose, &[KiCad], &["Ratsnest"]),
    (Command::Loose, &[Altium], &["Show Connections"]),
    (Command::Loose, &[Eagle], &["Ratsnest", "Airwires"]),
    (Command::Loose, &[EasyEda], &["Ratline"]),
    (Command::Loose, &[OrCad], &["Show Rats"]),
    (Command::Loose, &[Pads], &["Unroutes"]),
    (Command::Guide, &[], &["Help", "What now?"]),
    (Command::Print, &[], &["PDF", "SVG", "Save as picture", "Plot the schematic", "Paper"]),
    (Command::Print, &[Altium], &["Smart PDF"]),
    (Command::Make, &[], &["Gerber files", "Drill files", "Fabrication", "Order the board"]),
    (Command::Make, &[KiCad], &["Plot"]),
    (Command::Make, &[Altium], &["Fabrication Outputs", "Output Job"]),
    (Command::Make, &[Eagle], &["CAM Processor"]),
    (Command::Make, &[OrCad], &["Artwork", "NC Drill"]),
    (Command::Make, &[Pads], &["CAM"]),
    (Command::Space, &[], &["3D view", "Preview"]),
    (Command::Space, &[KiCad], &["3D Viewer"]),
    (Command::Space, &[Altium], &["3D Layout Mode"]),
    (Command::Preferences, &[], &["Options", "Settings"]),
    (Command::About, &[], &["Version", "License", "Credits"]),
    (Command::Packs, &[], &["My parts", "Share my parts", "Work offline", "Component library"]),
    (Command::Packs, &[KiCad], &["Plugin and Content Manager", "Manage Symbol Libraries"]),
    (Command::Colors, &[], &["Theme", "Dark mode", "Light mode", "Appearance"]),
    (Command::Panels, &[Altium], &["View Configuration"]),
];

/// Another word for a command, and the tools that use it.
pub struct Word {
    pub command: Command,
    pub word: &'static str,
    from: &'static [Origin],
}

impl Word {
    pub fn all() -> impl Iterator<Item = Word> {
        let each = |&(command, from, words): &'static (Command, &'static [Origin], _)| {
            let words: &'static [&'static str] = words;
            words.iter().map(move |&word| Word { command, word, from })
        };
        WORDS.iter().flat_map(each)
    }

    /// Whether someone who comes from there says it.
    pub fn is_from(&self, origin: Origin) -> bool {
        self.from.contains(&origin)
    }

    /// Whether it belongs to no tool.
    pub fn is_common(&self) -> bool {
        self.from.is_empty()
    }

    /// The word, and where it is said. Names the tool that one knows, if it is one of several.
    pub fn told(&self, origin: Origin) -> String {
        let from = self.from.iter().find(|o| **o == origin).or(self.from.first());
        from.map_or(self.word.to_owned(), |o| format!("{} in {}", self.word, o.name()))
    }
}

impl Origin {
    pub const ALL: [Origin; 7] = [Here, KiCad, Altium, Eagle, EasyEda, OrCad, Pads];

    pub fn name(self) -> &'static str {
        match self {
            Here => crate::NAME,
            KiCad => "KiCad",
            Altium => "Altium",
            Eagle => "EAGLE",
            EasyEda => "EasyEDA",
            OrCad => "OrCAD",
            Pads => "PADS",
        }
    }

    /// In the file of preferences.
    pub fn code(self) -> String {
        self.name().to_lowercase().replace(' ', "-")
    }

    fn keys(self) -> Keys {
        match self {
            Here => &[],
            KiCad => KICAD,
            Altium => ALTIUM,
            Eagle => EAGLE,
            EasyEda => EASYEDA,
            OrCad => ORCAD,
            Pads => PADS,
        }
    }
}

/// One press, with the keys held down during it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Stroke(Key, Mods);

impl Stroke {
    fn new(key: Key, mods: Mods) -> Stroke {
        // Shift only helps to type a sign.
        let is_sign = matches!(key, Key::Letter(c) if !c.is_alphanumeric());
        Stroke(key, Mods { shift: mods.shift && !is_sign, ..mods })
    }
}

/// Reads keys as they are written for people.
fn strokes(keys: &str) -> Vec<Stroke> {
    let (mut all, mut mods, mut page) = (Vec::new(), Mods::default(), false);
    for word in keys.split(' ').filter(|w| !w.is_empty()) {
        let key = match word {
            "Ctrl" => {
                mods.command = true;
                continue;
            }
            "Shift" => {
                mods.shift = true;
                continue;
            }
            "Alt" => {
                mods.alt = true;
                continue;
            }
            "Page" => {
                page = true;
                continue;
            }
            "Up" if page => Key::PageUp,
            "Down" if page => Key::PageDown,
            "Up" => Key::Up,
            "Down" => Key::Down,
            "Esc" => Key::Escape,
            "Enter" => Key::Enter,
            "Tab" => Key::Tab,
            "Space" => Key::Space,
            "Backspace" => Key::Backspace,
            "Del" => Key::Delete,
            "Home" => Key::Home,
            _ => match (word.strip_prefix('F').and_then(|n| n.parse().ok()), word.chars().next()) {
                (Some(n), _) => Key::F(n),
                (None, Some(c)) => Key::Letter(c.to_ascii_lowercase()),
                (None, None) => continue,
            },
        };
        all.push(Stroke(key, mods));
        (mods, page) = (Mods::default(), false);
    }
    all
}

/// What a key means to someone who comes from another tool.
pub(crate) enum Heard {
    Run(Command),
    /// It begins a row of keys, or ends one that means nothing.
    Taken,
    Nothing,
}

impl App {
    pub fn origin(&self) -> Origin {
        self.prefs.origin.unwrap_or(Here)
    }

    fn counts(&self, when: When, doc: Option<&Document>) -> bool {
        let on_page = doc.is_some_and(Document::is_schematic);
        let held = || self.moving.is_some() || self.drawing.is_some();
        match when {
            Always => true,
            OnPages => on_page,
            OnBoards => doc.is_some() && !on_page,
            Held => held(),
            Picked => held() || self.has_selection(),
        }
    }

    /// The keys of the chosen tool that count now.
    fn known(&self) -> impl Iterator<Item = (&'static str, Command)> {
        let doc = self.doc.as_ref();
        let counts =
            move |&&(when, _, c): &&(When, _, Command)| self.counts(when, doc) && c.fits(doc);
        self.origin().keys().iter().filter(counts).map(|&(_, keys, c)| (keys, c))
    }

    /// Looks a key up among those of the chosen tool.
    pub(crate) fn hear(&mut self, key: Key) -> Heard {
        let mut pressed = std::mem::take(&mut self.pressed);
        let goes_on = !pressed.is_empty();
        if goes_on && key == Key::Escape {
            return Heard::Taken;
        }
        pressed.push(Stroke::new(key, self.ui.input.mods));
        let mut begins = false;
        for (keys, command) in self.known() {
            let strokes = strokes(keys);
            if strokes == pressed {
                return Heard::Run(command);
            }
            begins |= strokes.starts_with(&pressed);
        }
        if begins {
            self.pressed = pressed;
        }
        if begins || goes_on { Heard::Taken } else { Heard::Nothing }
    }

    /// The keys for a command, as they are written for people. Empty if there are none.
    pub fn keys_for(&self, command: Command) -> &'static str {
        if let Some((keys, _)) = self.known().find(|(_, c)| *c == command) {
            return keys;
        }
        let own = command.keys();
        let first = strokes(own).first().copied();
        // Not if the other tool has something else there.
        let taken = self.known().any(|(keys, _)| strokes(keys).first().copied() == first);
        if taken { "" } else { own }
    }

    /// What can follow the keys pressed so far.
    pub(crate) fn show_pressed(&mut self, window: Area) {
        if self.pressed.is_empty() {
            return;
        }
        let begun = self.pressed.len();
        let mut rows: Vec<(String, &'static str)> = Vec::new();
        for (keys, command) in self.known() {
            if strokes(keys).starts_with(&self.pressed) {
                // Only single letters follow each other.
                let rest: Vec<&str> = keys.split(' ').skip(begun).collect();
                rows.push((rest.join(" "), command.title(self.doc.as_ref())));
            }
        }
        let style = text(theme::BODY, theme::TEXT);
        let widest = rows.iter().map(|r| self.ui.width(r.1, style)).fold(0.0, f32::max);
        let h = rows.len() as f32 * 26.0 + 16.0;
        let shown = self.ui.appear(id("pressed keys"));
        let room = self.rooms(window).design;
        let y = room.bottom() - self.scripts.height() - h - 10.0 + (1.0 - shown) * 6.0;
        let place = Area::new(room.x + 10.0, y, widest + 76.0, h);
        self.ui.panel(place);
        let mut rest = place.inset(14.0, 8.0);
        for (keys, title) in rows {
            let mut row = rest.cut_top(26.0);
            let key = text(theme::BODY, self.ui.light).semibold();
            self.ui.text(row.cut_left(48.0), Side::Left, &keys, key);
            self.ui.text(row, Side::Left, title, style);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_read_as_they_are_written() {
        let one = |key, command, shift, alt| Stroke(key, Mods { command, shift, alt });
        let z = one(Key::Letter('z'), true, true, false);
        assert_eq!(strokes("Ctrl Shift Z"), [z]);
        assert_eq!(strokes("Alt F2"), [one(Key::F(2), false, false, true)]);
        assert_eq!(strokes("Ctrl Page Down"), [one(Key::PageDown, true, false, false)]);
        assert_eq!(strokes("P V N").len(), 3);
        assert_eq!(strokes("F"), [one(Key::Letter('f'), false, false, false)]);
        assert_eq!(strokes("Ctrl ,"), [one(Key::Letter(','), true, false, false)]);
    }

    #[test]
    fn no_key_means_two_things() {
        let apart = |a: When, b: When| matches!((a, b), (OnPages, OnBoards) | (OnBoards, OnPages));
        for origin in Origin::ALL {
            let keys = origin.keys();
            for (i, a) in keys.iter().enumerate() {
                for b in keys[i + 1..].iter().filter(|b| !apart(a.0, b.0)) {
                    let (x, y) = (strokes(a.1), strokes(b.1));
                    // While something is held, its keys come first.
                    let first = matches!(a.0, Held | Picked) && !matches!(b.0, Held | Picked);
                    let clash = x.starts_with(&y) || y.starts_with(&x);
                    assert!(!clash || first, "{origin:?}: {} and {}", a.1, b.1);
                }
            }
        }
    }
}
