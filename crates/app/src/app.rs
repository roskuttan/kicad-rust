//! The app itself, without a window: takes events, gives frames.

use crate::add_parts::{self, Adding};
use crate::advice::Advice;
use crate::analyzer::Analyzer;
use crate::around::Around;
use crate::arrival::{self, Arrival};
use crate::asked::Asked;
use crate::auto::Auto;
use crate::blocks::Blocks;
use crate::bring::Bringing;
use crate::camera::{Camera, Insets, Point, Pose};
use crate::carry::Carry;
use crate::checks::Checks;
use crate::colors::Colors;
use crate::compare::{Along, Compared};
use crate::document::{Document, Goal, Preset, Target, is_zone};
use crate::drawing::{Drawing, Habits, Tool};
use crate::facts::Unit;
use crate::film::Watched;
use crate::gpu::{Frame, Grid, Part, Sample, Stage};
use crate::guide::Guide;
use crate::input::{Button, Cursor, Event, Key, Mods};
use crate::jobs::Jobs;
use crate::keep::Noted;
use crate::kept::Kept;
use crate::lay::Layouts;
use crate::live::{DUSK, Live};
use crate::looking::Looking;
use crate::make::Making;
use crate::make_part::NewPart;
use crate::fanout::Fanout;
use crate::matching::Matching;
use crate::mini::Minis;
use crate::moving::{Moving, Step};
use crate::neat::Tidying;
use crate::noise::Signals;
use crate::returns::Returns;
use crate::number::Numbering;
use crate::origin::{Heard, Stroke};
use crate::pages::is_fill;
use crate::panels::Palette;
use crate::parts::{Chooser, Shelves};
use crate::power::Power;
use crate::prefs::{Card, Prefs};
use crate::print::{Printing, Wishes};
use crate::project::{Half, LoadingHalf, file_of};
use crate::properties::{Menu, Typing};
use crate::question::{Next, Question};
use crate::repair::Repairs;
use crate::rescue::{LostDoc, Rescue};
use crate::scripts::Scripts;
use crate::settings::Setting;
use crate::signal::Followed;
use crate::space::InSpace;
use crate::text::Letters;
use crate::theme::{self, Over};
use crate::ui::{Area, Ui};
use crate::update::Review;
use crate::variants::Variants;
use crate::wanted::Wanted;
use crate::whole::Whole;
use ecad_board::{Board, Layer, NetId};
use ecad_compute::{Choice, Compute};
use ecad_formats::Imported;
use ecad_geom::{Pt, Rect, pt, round};
use ecad_render::look::Look;
use ecad_render::{Paint, View};
use ecad_scene::Surface;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Arc, Weak};

/// How far from a shape a click still counts, in points.
pub(crate) const REACH: f64 = 4.0;
/// How far the pointer may move during a click, in points.
pub(crate) const STEADY: f64 = 4.0;
pub(crate) const DOUBLE_CLICK: f64 = 0.35;
/// Zoom of one notch of a mouse wheel.
pub(crate) const NOTCH: f64 = 1.25;
const PAGE_GRID: f64 = 1.27e6;
/// How far from the middle things can be put, in nanometres: a metre to each side. Twice as far no
/// longer fits into the numbers of the files.
const FURTHEST: f64 = 1e9;
/// What is left of the board's brightness while a net is shown.
pub(crate) const DIMMED: f32 = 0.28;

/// Gets the window to draw another frame. May be called from any thread.
pub type Wake = Arc<dyn Fn() + Send + Sync>;

/// Something only the window can do.
#[derive(Clone, PartialEq, Debug)]
pub enum Request {
    ChooseFile,
    /// Wants a name and a place for a new project, as `Event::Create`.
    NameProject,
    Title(String),
    /// A board was opened, so the list of recent ones is new.
    Recent,
    /// The preferences were changed.
    Prefs,
    /// Wants to know the graphics cards, as `Event::Cards`.
    FindCards,
    /// Opens a file, or a folder in the file manager.
    Show(PathBuf),
    Close,
    /// Opens the app again beside this window.
    Window,
    /// Wants a script to open, as `Event::File`. Starts in this folder.
    ChooseScript(Option<PathBuf>),
    /// Wants a drawing of a case, as `Event::File`. Starts in this folder.
    ChooseDrawing(Option<PathBuf>),
    /// Wants the program of a processor, as `Event::File`. Starts in this folder.
    ChooseProgram(Option<PathBuf>),
    /// A file of a network analyzer.
    ChooseMeasured(Option<PathBuf>),
    /// A file with colours of KiCad, as `Event::File`.
    ChooseColors,
    /// Wants files with parts, each as `Event::File`.
    ChooseParts,
    /// Wants a folder with designs of another program, as `Event::File`.
    ChooseFolder,
    /// Wants a file for a script, as `Event::SaveScript`. With a folder and a name to start with.
    NameScript(Option<PathBuf>, String),
    /// Wants a file for a pack of parts, as `Event::SavePack`. With a name to start with.
    NamePack(String),
    /// `App::scripts` is to be written down.
    KeepScripts,
    /// `App::kept` is another now.
    Keep,
    /// Puts text on the clipboard.
    Copy(String),
    /// Wants the text of the clipboard, as `Event::Paste`.
    Paste,
}

macro_rules! commands {
    ($($variant:ident $name:literal $keys:literal,)*) => {
        #[derive(Clone, Copy, PartialEq, Eq, Debug)]
        pub enum Command { $($variant,)* }

        impl Command {
            pub const ALL: &[Command] = &[$(Command::$variant,)*];

            pub fn name(self) -> &'static str {
                match self { $(Command::$variant => $name,)* }
            }

            pub fn keys(self) -> &'static str {
                match self { $(Command::$variant => $keys,)* }
            }
        }
    };
}

commands! {
    New "New project…" "Ctrl N",
    Open "Open…" "Ctrl O",
    Window "Open another window" "Ctrl Shift N",
    Start "Go to the start screen" "",
    Search "Search" "Ctrl K",
    Save "Save" "Ctrl S",
    Undo "Undo" "Ctrl Z",
    Redo "Redo" "Ctrl Shift Z",
    Move "Move" "M",
    Turn "Rotate" "R",
    TurnBack "Rotate the other way" "Shift R",
    Swap "Move to the other side" "F",
    Follow "Take tracks along, or leave them" "T",
    Duplicate "Duplicate" "Ctrl D",
    Copy "Copy" "Ctrl C",
    Cut "Cut" "Ctrl X",
    Paste "Paste" "Ctrl V",
    Delete "Delete" "Del",
    Lock "Lock or unlock" "Shift L",
    Keep "Keep it here, or let it go" "Shift K",
    Repair "Repair mistakes" "",
    Pointer "Select and move" "Esc",
    Part "Place a part" "A",
    AddParts "Add downloaded parts…" "",
    Packs "Your parts and packs" "",
    Bring "Bring over a folder from another program…" "",
    Print "Print or export a PDF" "Ctrl P",
    MakePart "Make a part from its datasheet…" "",
    Power "Place a power symbol" "P",
    Wire "Draw a wire" "W",
    Bus "Draw a bus" "B",
    Label "Name a net with a label" "L",
    Unused "Mark a pin as unused" "X",
    Text "Write a text" "T",
    Track "Lay a track" "W",
    Pair "Lay a differential pair" "Alt W",
    Lengths "Match the lengths of tracks" "L",
    Fanout "Lead all pads of a chip out" "X",
    Outline "Draw the board's outline" "O",
    Zone "Fill an area with copper" "P",
    Line "Draw a line" "D",
    Arc "Draw an arc" "Shift D",
    Rectangle "Draw a rectangle" "S",
    Circle "Draw a circle" "C",
    Polygon "Draw a filled shape" "G",
    BoardText "Write a text" "T",
    Fit "Show the whole board" "Home",
    ZoomToSelection "Zoom to selection" "Z",
    Closer "Zoom in" "+",
    Further "Zoom out" "-",
    Fields "Put the name and value beside the part" "O",
    Edit "Change the name or text" "E",
    Value "Change the value" "V",
    Footprint "Choose a footprint" "Shift P",
    Flip "Flip the board over" "Shift F",
    SelectNet "Select the whole net" "N",
    Signal "Follow a signal through all sheets" "S",
    OpenSheet "Open the selected sheet" "Enter",
    SheetAbove "Go to the sheet above" "Alt Up",
    NextSheet "Go to the next sheet" "Page Down",
    PreviousSheet "Go to the previous sheet" "Page Up",
    Front "Show front layers" "1",
    Back "Show back layers" "2",
    Copper "Show all copper" "3",
    OnFront "Work on the front" "Page Up",
    OnBack "Work on the back" "Page Down",
    Default "Show the default layers" "4",
    Space "Show the board in 3D, or flat again" "Alt 3",
    Units "Change units" "U",
    Switch "Go to the schematic" "Tab",
    Number "Number the parts" "Shift N",
    Check "Look for mistakes" "F7",
    Simulate "Power the board up, and see how warm it gets" "F10",
    Live "Switch the board on and try it out" "F11",
    Analyzer "Measure antennas and lines, as a network analyzer does" "F12",
    Signals "Check fast signals and radio noise" "Shift F7",
    Returns "Show where the current of a signal flows" "Shift F12",
    Usual "Choose the usual footprints for all parts" "Shift U",
    Tidy "Tidy up the page" "Shift T",
    Around "Draw what a chip needs, or join two" "Shift A",
    Blocks "Make or place a block" "Shift B",
    Variants "Choose or make a variant" "Shift V",
    Update "Update the board from the schematic" "F8",
    Whole "Place and route in one go" "Shift F8",
    Compare "Compare with smaller, cheaper and cooler boards" "Alt F8",
    Arrange "Place all parts, or the selected ones" "Shift M",
    Route "Route all connections" "Shift W",
    Wanted "Say what I want of the tracks" "I",
    Fill "Fill all copper areas again" "B",
    Make "Make the files for the board house" "Ctrl M",
    NextLoose "Go to the next open connection" "J",
    Loose "Hide or show open connections" "K",
    Panels "Hide or show panels" "H",
    What "What is this?" "?",
    Guide "Show the next step, or hide it" "F1",
    Script "Write and run a script" "F9",
    Reload "Read the file again" "F5",
    Look "Only look, or allow changes" "Ctrl L",
    Colors "Colours of the window and the design" "",
    Preferences "Preferences" "Ctrl ,",
    About "About Falkonda" "",
}

impl Command {
    /// Whether it can do something for what is open.
    pub fn fits(self, doc: Option<&Document>) -> bool {
        use Command::*;
        match self {
            New | Open | Window | Start | Search | Units | Colors | Preferences | About => true,
            AddParts | Bring | MakePart => true,
            OpenSheet | SheetAbove | NextSheet | PreviousSheet => {
                let pages = doc.and_then(|d| d.pages.as_ref());
                pages.is_some_and(|p| p.design.sheets.len() > 1)
            }
            c if c.is_for_board() => doc.is_some_and(|d| !d.is_schematic()),
            c if c.is_for_schematic() => doc.is_some_and(Document::is_schematic),
            _ => doc.is_some(),
        }
    }

    pub(crate) fn is_for_board(self) -> bool {
        use Command::*;
        matches!(self, Lock | Keep | Front | Back | Copper | Default | OnFront | OnBack | Outline)
            || matches!(self, Zone | Line | Arc | Rectangle | Circle | Polygon | BoardText)
            || matches!(self, Track | Pair | Lengths | Fanout | Route | NextLoose | Loose | Make | Fill)
            || matches!(self, Simulate | Live | Analyzer | Wanted | Signals | Returns)
    }

    pub(crate) fn is_for_schematic(self) -> bool {
        use Command::*;
        matches!(self, Fields | Part | Power | Wire | Bus | Label | Unused | Text)
            || matches!(self, Number | Tidy | Usual | Around | Signal | Blocks)
    }

    /// The name that fits what is open.
    pub fn title(self, doc: Option<&Document>) -> &'static str {
        if !doc.is_some_and(Document::is_schematic) {
            return self.name();
        }
        match self {
            Command::Switch => "Go to the board",
            Command::Fit => "Show the whole page",
            Command::Swap => "Mirror left to right",
            Command::Flip => "Mirror top to bottom",
            Command::Follow => "Take wires along, or leave them",
            Command::Space => "Show the board in 3D",
            _ => self.name(),
        }
    }

    /// Whether it changes the board or the selection, and so ends a move.
    fn edits(self) -> bool {
        use Command::*;
        let looks =
            matches!(
                self,
                New | Open | Window | Copy | Search | Fit | Flip | Front | Back | Copper | Default
            ) || matches!(self, Units | Colors | Preferences | About | Panels | Loose | Follow | Start)
                || matches!(self, ZoomToSelection | Closer | Further | OnFront | OnBack)
                || matches!(self, What | AddParts | Bring | MakePart | Guide | Script | Check)
                || matches!(self, Route | Compare | Arrange | Look | Signal | Print | Simulate)
                || matches!(self, Live | Analyzer | Signals | Returns);
        !looks
    }

    /// Whether it can be used beside the finished boards that one compares.
    fn leaves_boards(self) -> bool {
        use Command::*;
        matches!(
            self,
            Compare | Undo | Redo | Units | Search | Save | Colors | Preferences | About | Window | What
        ) || matches!(self, New | Open | Start | Look | Guide)
    }

    /// Whether it leaves the design as it is, so that it can be used where one only looks.
    pub(crate) fn only_looks(self) -> bool {
        use Command::*;
        let views = matches!(self, Fit | Flip | Front | Back | Copper | Default | Space | Switch)
            || matches!(self, ZoomToSelection | Closer | Further | OnFront | OnBack | Panels)
            || matches!(self, OpenSheet | SheetAbove | NextSheet | PreviousSheet | SelectNet)
            || matches!(self, Loose | NextLoose | Check | Guide | Units | Pointer | Simulate)
            || matches!(self, Live | Analyzer | Signals | Returns);
        views
            || matches!(self, New | Open | Window | Start | Search | Save | Copy | Reload)
            || matches!(
                self,
                Look | What
                    | Colors
                    | Preferences
                    | About
                    | AddParts
                    | Bring
                    | MakePart
                    | Signal
                    | Variants
                    | Print
            )
    }

    /// Whether it is for the flat board only.
    fn is_flat(self) -> bool {
        use Command::*;
        self.tool().is_some()
            || matches!(self, Move | Duplicate | Paste | SelectNet | NextLoose | Loose | Pair)
    }

    pub(crate) fn tool(self) -> Option<Tool> {
        Some(match self {
            Command::Part => Tool::Part,
            Command::Power => Tool::Power,
            Command::Wire => Tool::Wire,
            Command::Bus => Tool::Bus,
            Command::Label => Tool::Label,
            Command::Unused => Tool::Unused,
            Command::Text => Tool::Text,
            Command::Track => Tool::Track,
            Command::Lengths => Tool::Lengths,
            Command::Fanout => Tool::Fanout,
            Command::Outline => Tool::Outline,
            Command::Zone => Tool::Zone,
            Command::Line => Tool::Line,
            Command::Arc => Tool::Arc,
            Command::Rectangle => Tool::Rectangle,
            Command::Circle => Tool::Circle,
            Command::Polygon => Tool::Polygon,
            Command::BoardText => Tool::BoardText,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Drag {
    /// Moves the board. Holds the pointer's last place.
    Pan {
        last: Point,
    },
    /// Turns the board in 3D.
    Orbit {
        last: Point,
    },
    /// Not yet known whether this will be a click or a box.
    Press {
        start: Point,
    },
    Box {
        start: Point,
    },
}

struct Loading {
    path: PathBuf,
    result: Receiver<Result<(Document, Option<Imported>), String>>,
    since: f64,
    /// Keep the view, layers and selection of the open board.
    again: bool,
}

pub struct Notice {
    pub text: String,
    pub error: bool,
    pub until: f64,
}

/// Which parts of the picture need new shapes.
#[derive(Default)]
pub(crate) struct Changed {
    pub board: bool,
    /// Other items of it are hidden now.
    pub hidden: bool,
    pub selection: bool,
    pub hover: bool,
}

impl Changed {
    pub const ALL: Changed = Changed { board: true, hidden: true, selection: true, hover: true };

    pub fn all(&mut self) {
        *self = Changed::ALL;
    }
}

pub struct App {
    pub ui: Ui,
    pub camera: Camera,
    /// The view in 3D, whether it is shown or not.
    pub depth: InSpace,
    pub doc: Option<Document>,
    /// Where one looked last on the sheets of a schematic, by their paths.
    views: HashMap<String, Pose>,
    pub palette: Option<Palette>,
    pub question: Option<Question>,
    pub prefs: Prefs,
    /// The page to change them is open.
    pub(crate) prefs_open: bool,
    pub(crate) about_open: bool,
    /// The colours of designs, which the preferences name.
    pub(crate) look: Arc<Look>,
    pub(crate) colors: Option<Colors>,
    pub(crate) packs: Option<crate::packs::Packs>,
    pub color_places: crate::colors::Places,
    /// The graphics cards, once they were looked for.
    pub(crate) cards: Option<Vec<Card>>,
    /// What heavy work runs on.
    pub compute: Compute,
    /// Pixels in a point, as the system wants it.
    system_scale: f32,
    pub review: Option<Review>,
    pub(crate) making: Option<Making>,
    pub(crate) printing: Option<Printing>,
    pub(crate) wishes: Wishes,
    pub(crate) tidying: Option<Tidying>,
    pub(crate) around: Around,
    /// Footprints are to be given to all parts once the libraries are there.
    pub(crate) usual: bool,
    pub auto: Auto,
    pub(crate) layouts: Layouts,
    /// Finished boards to choose from, and the packages in the schematic that came with one.
    pub(crate) compared: Option<Compared>,
    pub(crate) along: Vec<Along>,
    pub(crate) noted: Vec<Noted>,
    pub(crate) layers: crate::layers::Layers,
    pub(crate) arrival: Option<Arrival>,
    pub(crate) adding: Adding,
    pub(crate) carry: Carry,
    pub(crate) bringing: Option<Bringing>,
    pub(crate) new_part: NewPart,
    /// Where the user's own parts are, if not in the usual folder.
    pub own_parts: Option<PathBuf>,
    /// Where data sheets are awaited, if not where the browser of the user saves.
    pub downloads: Option<PathBuf>,
    /// Saving that waits, and what comes after it.
    pub(crate) saving: Option<Option<Next>>,
    pub checks: Checks,
    pub(crate) repairs: Repairs,
    pub power: Power,
    pub(crate) analyzer: Analyzer,
    pub(crate) signals: Signals,
    pub(crate) returns: Returns,
    pub(crate) wanted: Wanted,
    pub(crate) jobs: Jobs,
    pub live: Live,
    pub(crate) numbering: Option<Numbering>,
    pub(crate) naming: Option<crate::naming::Naming>,
    /// The board whose files were written last.
    pub(crate) made: Option<Weak<Board>>,
    pub(crate) chooser: Option<Chooser>,
    pub(crate) blocks: Option<Blocks>,
    pub(crate) variants: Option<Variants>,
    pub(crate) followed: Option<Box<Followed>>,
    pub(crate) shelves: Shelves,
    /// The schematic was changed since the board was updated from it.
    pub(crate) behind: bool,
    /// The whole board is being made in one go.
    pub(crate) whole: Whole,
    pub(crate) moving: Option<Moving>,
    /// About the tracks that are laid.
    pub(crate) advice: Advice,
    /// The tool in use, if things are drawn and not selected.
    pub(crate) drawing: Option<Drawing>,
    pub(crate) habits: Habits,
    /// Tracks stay joined to what moves.
    pub take_tracks: bool,
    pub unit: Unit,
    pub panels: bool,
    /// Shows what is not connected yet.
    pub loose: bool,
    /// A setting that is being typed in the side panel.
    pub(crate) typing: Option<Typing>,
    pub(crate) menu: Option<Menu>,
    /// Keys that began a row of them, as Altium has.
    pub(crate) pressed: Vec<Stroke>,
    /// The key that opened a field. The letter it types is not for the field.
    opened_by: Option<Key>,
    pub notice: Option<Notice>,
    pub recent: Vec<PathBuf>,
    pub file_over: bool,
    /// For the window to pick up.
    pub requests: Vec<Request>,
    loading: Option<Loading>,
    pub other: Option<Half>,
    pub(crate) loading_other: Option<LoadingHalf>,
    /// In pixels.
    pub pointer: Option<Point>,
    /// Where the arrow keys point to, while they do.
    pub hand: Option<Pt>,
    pub(crate) drag: Option<Drag>,
    pub palette_pointer: Option<[f32; 2]>,
    /// The button that the pointer rests on, which says what it does.
    pub(crate) tip: Option<(Area, Command)>,
    /// The same in the frame before.
    pub(crate) tipped: Option<(Area, Command)>,
    pub(crate) watched: Watched,
    /// The system was told that things should not move.
    pub wants_calm: Arc<AtomicBool>,
    pub(crate) asked: Option<Asked>,
    /// What the reasons of the last answer were worked out from.
    pub(crate) explained: crate::why::Before,
    pub(crate) space: bool,
    pub(crate) last_click: Option<(f64, Point)>,
    pub(crate) changed: Changed,
    /// The last title given to the window.
    title: String,
    pub now: f64,
    pub(crate) wake: Wake,
    pub(crate) minis: Minis,
    pub guide: Guide,
    pub scripts: Scripts,
    /// The start screen is seen, although something is open.
    pub(crate) at_start: bool,
    pub kept: Kept,
    /// Whether one only looks, and nothing can be changed.
    pub looking: Looking,
    /// The folder in which new projects are made without asking.
    pub home: Option<PathBuf>,
    /// Keeps what is not saved, if there is a place for that.
    pub rescue: Option<Rescue>,
    /// Documents that are still to be opened with what was not saved.
    pub(crate) recovering: Vec<LostDoc>,
}

impl App {
    pub fn new(size: [u32; 2], scale: f64, wake: Wake) -> App {
        let for_letters = wake.clone();
        let mut ui = Ui::new(Letters::new(move || for_letters()));
        ui.scale = scale as f32;
        App {
            ui,
            camera: Camera::new(size.map(f64::from)),
            depth: InSpace::default(),
            doc: None,
            views: HashMap::new(),
            palette: None,
            question: None,
            prefs: Prefs::default(),
            prefs_open: false,
            about_open: false,
            look: Arc::new(Look::dark()),
            colors: None,
            packs: None,
            color_places: Default::default(),
            cards: None,
            compute: Compute::new(Choice::default()),
            system_scale: scale as f32,
            review: None,
            making: None,
            printing: None,
            wishes: Wishes::default(),
            tidying: None,
            around: Around::default(),
            usual: false,
            auto: Auto::default(),
            layouts: Layouts::default(),
            compared: None,
            along: Vec::new(),
            noted: Vec::new(),
            layers: Default::default(),
            arrival: None,
            adding: Adding::default(),
            carry: Carry::default(),
            bringing: None,
            new_part: NewPart::default(),
            own_parts: None,
            downloads: None,
            saving: None,
            checks: Checks::default(),
            repairs: Repairs::default(),
            power: Power::default(),
            analyzer: Analyzer::default(),
            signals: Signals::default(),
            returns: Returns::default(),
            wanted: Wanted::default(),
            jobs: Jobs::default(),
            live: Live::default(),
            numbering: None,
            naming: None,
            made: None,
            chooser: None,
            blocks: None,
            variants: None,
            followed: None,
            shelves: Shelves::default(),
            behind: false,
            whole: Whole::default(),
            moving: None,
            advice: Advice::default(),
            drawing: None,
            habits: Habits::default(),
            take_tracks: true,
            unit: Unit::default(),
            panels: true,
            loose: true,
            typing: None,
            menu: None,
            pressed: Vec::new(),
            opened_by: None,
            notice: None,
            recent: Vec::new(),
            file_over: false,
            requests: Vec::new(),
            loading: None,
            other: None,
            loading_other: None,
            pointer: None,
            hand: None,
            drag: None,
            palette_pointer: None,
            tip: None,
            tipped: None,
            watched: Watched::default(),
            wants_calm: Arc::default(),
            asked: None,
            explained: Default::default(),
            space: false,
            last_click: None,
            changed: Changed::default(),
            title: String::new(),
            now: 0.0,
            wake,
            minis: Minis::default(),
            guide: Guide::default(),
            scripts: Scripts::default(),
            at_start: false,
            kept: Kept::default(),
            looking: Looking::No,
            home: None,
            rescue: None,
            recovering: Vec::new(),
        }
    }

    /// Works by these preferences from now on.
    pub fn set_prefs(&mut self, prefs: Prefs) {
        if prefs.compute != self.prefs.compute {
            self.compute = Compute::new(prefs.compute);
        }
        self.unit = prefs.unit;
        self.ui.scale = self.system_scale * prefs.size as f32 / 100.0;
        self.prefs = prefs;
        self.dress();
    }

    /// Opens a project or a file of one. A design of another program becomes a project first.
    pub fn open(&mut self, path: PathBuf) {
        let path = file_of(path);
        let again = self.doc.as_ref().is_some_and(|d| d.path == path);
        let (send, result) = channel();
        let (wake, file, home) = (self.wake.clone(), path.clone(), self.home.clone());
        let lost = self.recovered(&path);
        std::thread::spawn(move || {
            let read = match lost {
                Some(lost) => Document::recover(&lost).map(|d| (d, None)),
                None => arrival::open(&file, home.as_deref()),
            };
            if send.send(read).is_ok() {
                wake();
            }
        });
        self.loading = Some(Loading { path, result, since: self.now, again });
    }

    pub fn is_loading(&self) -> bool {
        self.loading.is_some()
    }

    /// The file being read and for how long, once that is worth showing.
    pub fn progress(&self) -> Option<(String, f64)> {
        let l = self.loading.as_ref()?;
        let name = l.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        Some((name, self.now - l.since))
    }

    fn finish_loading(&mut self) {
        let Some(loading) = &self.loading else { return };
        let result = match loading.result.try_recv() {
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("reading it failed unexpectedly".to_owned()),
            Ok(r) => r,
        };
        let Some(loading) = self.loading.take() else { return };
        match result {
            Ok((doc, imported)) => {
                let is_back = doc.is_unsaved();
                let is_old = doc.pages.as_ref().is_some_and(|p| p.design.is_converted);
                self.show(doc, loading.again);
                if is_back {
                    self.tell("Your changes are back. Ctrl S saves them".to_owned(), false);
                } else if is_old {
                    let text =
                        "From an old KiCad. Ctrl S writes it as new files, the old ones stay";
                    self.tell(text.to_owned(), false);
                }
                if let Some(new) = imported {
                    self.arrive(new);
                }
            }
            Err(e) => {
                let name = loading.path.file_name().unwrap_or_default().to_string_lossy();
                self.recent.retain(|p| *p != loading.path);
                self.stays_lost();
                self.tell(format!("Could not open {name}: {e}"), true);
            }
        }
    }

    pub fn show(&mut self, mut doc: Document, again: bool) {
        if let Some(old) = self.doc.as_ref().filter(|_| again) {
            doc.look_like(old);
        } else {
            self.views.clear();
            self.other = None;
            self.behind = false;
            self.forget_path(&doc.path);
            if doc.is_schematic() && self.camera.flipped() {
                self.camera.flip();
            }
        }
        self.depth.forget(!again);
        self.at_start = false;
        self.requests.push(Request::Recent);
        let file = file_of(doc.path.clone());
        self.recent.retain(|p| *p != file);
        self.recent.insert(0, file.clone());
        self.recent.truncate(crate::recent::MOST);
        let warnings = doc.pages.as_ref().map_or(0, |p| p.design.warnings.len());
        let unread = doc.board.warnings.len() + warnings;
        if unread > 0 {
            let s = if unread == 1 { "part" } else { "parts" };
            self.tell(format!("{unread} {s} of this file could not be read"), false);
        }
        let view = doc.first_view();
        self.doc = Some(doc);
        self.forget_checks();
        self.forget_power();
        self.forget_analyzer();
        self.forget_signals();
        self.forget_returns();
        self.forget_wanted();
        self.forget_live();
        self.saving = None;
        self.auto = Auto::default();
        self.whole = Whole::default();
        self.layouts = Layouts::default();
        (self.compared, self.along, self.noted) = Default::default();
        if !again {
            self.camera.jump(view, self.insets());
        }
        (self.moving, self.drawing) = (None, None);
        self.look_at_seal(&file);
        self.after_change();
        self.load_other();
    }

    /// Names the window after the board, with a mark while there are unsaved changes.
    pub(crate) fn retitle(&mut self) {
        let Some(doc) = &self.doc else { return };
        let title = if self.is_unsaved() { format!("• {}", doc.name()) } else { doc.name() };
        if title != self.title {
            self.title.clone_from(&title);
            self.requests.push(Request::Title(title));
        }
    }

    pub fn tell(&mut self, text: String, error: bool) {
        self.notice = Some(Notice { text, error, until: self.now + if error { 8.0 } else { 5.0 } });
    }

    /// Room that the panels take from the board, in pixels.
    pub fn insets(&self) -> Insets {
        let k = self.ui.scale as f64;
        let [w, h] = self.camera.size().map(|v| (v / k) as f32);
        let r = self.rooms(Area::new(0.0, 0.0, w, h)).design;
        let bottom = h - r.bottom() + self.scripts.height();
        [r.x, r.y, w - r.right(), bottom].map(|v| v as f64 * k)
    }

    pub fn select(&mut self, targets: Vec<Target>) {
        self.cancel_move();
        self.drop_tool();
        if let Some(doc) = &mut self.doc
            && doc.selection != targets
        {
            doc.selection = targets;
            self.asked = None;
            self.changed.selection = true;
            (self.typing, self.menu) = (None, None);
        }
    }

    pub fn hover(&mut self, target: Option<Target>) {
        if let Some(doc) = &mut self.doc
            && doc.hover != target
        {
            doc.hover = target;
            self.changed.hover = true;
        }
    }

    /// Shows another sheet of a schematic, where one looked last.
    pub fn show_sheet(&mut self, sheet: usize) {
        let Some(doc) = &mut self.doc else { return };
        let Some(pages) = doc.pages.as_ref().filter(|p| p.sheet != sheet) else { return };
        let before = pages.path().to_owned();
        doc.show_sheet(sheet);
        self.look_at_sheet(&before);
        self.after_change();
    }

    /// Sets the view for the sheet that is shown now, if it is another than before.
    pub(crate) fn look_at_sheet(&mut self, before: &str) {
        let Some(doc) = &self.doc else { return };
        let Some(pages) = doc.pages.as_ref().filter(|p| p.path() != before) else { return };
        self.views.insert(before.to_owned(), self.camera.pose());
        match self.views.get(pages.path()) {
            Some(pose) => self.camera.set(*pose),
            None => self.camera.jump(doc.first_view(), self.insets()),
        }
        self.last_click = None;
    }

    /// Goes `by` sheets on, in the order of the page numbers.
    fn step_sheet(&mut self, by: isize) {
        let Some(pages) = self.doc.as_ref().and_then(|d| d.pages.as_ref()) else { return };
        let last = pages.design.sheets.len() - 1;
        self.show_sheet(pages.sheet.saturating_add_signed(by).min(last));
    }

    /// The sheet behind the sheet symbol that is selected.
    pub(crate) fn on_sheet_symbol(&self) -> Option<usize> {
        let doc = self.doc.as_ref()?;
        match (&doc.pages, doc.selection.as_slice()) {
            (Some(pages), [Target::Part(p)]) => pages.below(pages.owner(*p)),
            _ => None,
        }
    }

    fn open_selected_sheet(&mut self) {
        match self.on_sheet_symbol() {
            Some(sheet) => self.show_sheet(sheet),
            None => self.tell("Select a sheet first".to_owned(), false),
        }
    }

    /// Goes up, and selects the sheet that one was on.
    fn show_sheet_above(&mut self) {
        let Some(pages) = self.doc.as_ref().and_then(|d| d.pages.as_ref()) else { return };
        match pages.design.sheets[pages.sheet].parent {
            Some((sheet, symbol)) => {
                self.show_sheet(sheet);
                // Sheets come first among the parts of a page.
                self.select(vec![Target::Part(symbol as u32)]);
            }
            None => self.tell("This is the top sheet".to_owned(), false),
        }
    }

    /// Selects something, on whatever sheet it is, and glides to it.
    pub fn go_to(&mut self, goal: Goal) {
        self.cancel_move();
        let Some(doc) = &self.doc else { return };
        let sheet = doc.sheet_of(goal);
        if let Some(sheet) = sheet {
            self.show_sheet(sheet);
        }
        let Some(doc) = &mut self.doc else { return };
        let Some(target) = doc.here(goal) else { return };
        // What is on a hidden layer would stay hidden.
        for i in doc.items_of(&[target]).into_iter().take(1) {
            let on = doc.surfaces_of(i);
            if !on.iter().any(|s| doc.is_visible(*s))
                && let Some(s) = on.first()
            {
                doc.toggle(*s);
            }
        }
        self.select(vec![target]);
        self.zoom_to_selection();
    }

    /// Whether some of this is on screen, and not too small to make out.
    pub(crate) fn sees(&self, area: Rect) -> bool {
        if self.in_space() {
            return self.sees_in_space(area);
        }
        let [left, top, right, bottom] = self.insets();
        let [w, h] = self.camera.size();
        let corner = |p: Pt| self.camera.to_screen([p.x as f64, p.y as f64]);
        let (a, b) = (corner(area.min), corner(area.max));
        let (x, y) = ((a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0);
        let size = (a[0] - b[0]).abs().max((a[1] - b[1]).abs());
        let least = 28.0 * self.ui.scale as f64;
        (left..w - right).contains(&x) && (top..h - bottom).contains(&y) && size >= least
    }

    pub(crate) fn zoom_to_selection(&mut self) {
        if self.in_space() {
            return self.look_at_selection();
        }
        let Some(doc) = &self.doc else { return };
        self.zoom_to(doc.bounds_of(&doc.selection));
    }

    pub(crate) fn zoom_to(&mut self, area: Rect) {
        let Some(doc) = &self.doc else { return };
        if area.is_empty() {
            return;
        }
        // Room around small things, so that one sees where they are.
        let (w, h) = area.size();
        let (least, closest) = if doc.is_schematic() { (8_000_000, 14.0) } else { (500_000, 60.0) };
        let room = (w.max(h) / 3).clamp(least, 20_000_000) as i32;
        let closest = closest * self.ui.scale as f64 / 1e6;
        self.camera.fly(area.grown(room), self.insets(), closest);
    }

    pub fn run(&mut self, command: Command) {
        if !command.fits(self.doc.as_ref()) {
            return;
        }
        if !command.only_looks() && self.refuses() {
            return;
        }
        if !command.only_looks() && !self.on_schematic() && self.whole_is_in_the_way() {
            return;
        }
        if command != Command::What {
            self.stop_asking();
        }
        if command.is_flat() {
            self.leave_space();
        }
        let turns = matches!(command, Command::Turn | Command::TurnBack | Command::Swap);
        if self.moving.is_some() && command.edits() && !turns {
            self.cancel_move();
        }
        if !command.leaves_boards() {
            self.hide_boards();
        }
        if command == Command::Undo && (self.track_back() || self.put_back()) {
            return;
        }
        if command.edits() && !matches!(command, Command::Track | Command::Pair) {
            self.settle_track();
        }
        if command.edits() && command != Command::Lengths {
            self.put_back();
        }
        if command == Command::Pair {
            return self.take_track(true);
        }
        if self.drawing.is_some() && command.edits() && command.tool().is_none() {
            let busy = self.drawing.as_ref().is_some_and(Drawing::is_busy);
            match command {
                Command::Undo | Command::Redo | Command::Save => self.drop_begun(),
                _ => drop(self.drop_tool()),
            }
            if busy && command == Command::Undo {
                return;
            }
        }
        if let Some(tool) = command.tool() {
            return self.take_tool(tool);
        }
        match command {
            Command::New => self.name_board(),
            Command::Open => self.requests.push(Request::ChooseFile),
            Command::Window => self.requests.push(Request::Window),
            Command::Start => {
                self.at_start = true;
                self.scripts.let_go();
            }
            Command::Search => self.palette = Some(Palette::new(self.doc.as_ref(), self.names())),
            Command::Save => self.save(None),
            Command::Undo => self.undo_or_redo(true),
            Command::Redo => self.undo_or_redo(false),
            Command::Move => self.pick_up(false, None),
            Command::Follow => self.follow_or_not(),
            Command::Duplicate => {
                if !self.repeat_sheets() {
                    self.pick_up(true, None);
                }
            }
            Command::Copy => drop(self.copy()),
            Command::Cut => self.cut(),
            Command::Paste => self.requests.push(Request::Paste),
            Command::Turn => self.turn_or_flip(Step::Turn(1)),
            Command::TurnBack => self.turn_or_flip(Step::Turn(-1)),
            Command::Swap => self.turn_or_flip(Step::Flip),
            Command::Delete => self.delete(),
            Command::Lock => self.lock_or_unlock(),
            Command::Keep => self.keep_or_free(),
            Command::Repair => self.repair_all(),
            Command::Edit => self.begin_with(&[]),
            Command::Value => self.begin_with(&[Setting::Value, Setting::Width, Setting::Words]),
            Command::Pointer => {
                self.drop_tool();
            }
            // These are tools, see above.
            Command::Part | Command::Power | Command::Wire | Command::Bus => {}
            Command::Label | Command::Unused | Command::Text => {}
            Command::Outline | Command::Zone | Command::Line | Command::Arc => {}
            Command::Track | Command::Pair | Command::Lengths | Command::Fanout => {}
            Command::Rectangle | Command::Circle | Command::Polygon | Command::BoardText => {}
            Command::Fit if self.in_space() => self.fit_space(),
            Command::Fit => {
                let area = self.doc.as_ref().map_or(Rect::EMPTY, Document::outline);
                self.camera.fly(area, self.insets(), 1.0);
            }
            Command::ZoomToSelection => self.zoom_to_selection(),
            Command::Closer => self.zoom_by(NOTCH * NOTCH),
            Command::Further => self.zoom_by(1.0 / (NOTCH * NOTCH)),
            Command::OnFront => self.activate(Layer::F_CU),
            Command::OnBack => self.activate(Layer::B_CU),
            Command::Footprint => self.choose_footprint(),
            Command::Fields => self.place_fields(),
            Command::Flip if self.on_schematic() => self.turn_or_flip(Step::Over),
            Command::Flip if self.in_space() => self.flip_space(),
            Command::Flip => self.flip(),
            Command::SelectNet => self.select_net(),
            Command::Signal => self.follow_signal(),
            Command::OpenSheet => self.open_selected_sheet(),
            Command::SheetAbove => self.show_sheet_above(),
            Command::NextSheet => self.step_sheet(1),
            Command::PreviousSheet => self.step_sheet(-1),
            Command::Front | Command::Back | Command::Default if self.in_space() => {
                self.look_from(command);
            }
            Command::Copper if self.in_space() => {}
            Command::Front => self.show_layers(Preset::Front),
            Command::Back => self.show_layers(Preset::Back),
            Command::Copper => self.show_layers(Preset::Copper),
            Command::Default => self.show_layers(Preset::Default),
            Command::Space => self.enter_or_leave_space(),
            Command::Units => {
                self.set_prefs(Prefs { unit: self.unit.next(), ..self.prefs.clone() });
                self.requests.push(Request::Prefs);
            }
            Command::Colors => self.open_colors(),
            Command::Preferences => self.open_prefs(),
            Command::About => self.open_about(),
            Command::Look => self.look_or_not(),
            Command::Switch => self.switch(),
            Command::Update => {
                (self.whole.wanted, self.whole.only_places) = (false, false);
                self.review_update();
            }
            Command::Whole => self.make_whole(),
            Command::Compare => self.compare(),
            Command::Make => self.make_files(),
            Command::Print => self.print(),
            Command::Number => self.number_parts(),
            Command::Tidy => self.tidy_page(),
            Command::Around => self.draw_around(),
            Command::Blocks => self.open_blocks(),
            Command::Variants => self.open_variants(),
            Command::Usual => self.usual_footprints(),
            Command::Check => {
                self.checks.open = !self.checks.open;
                if self.checks.open {
                    self.close_beside(Command::Check);
                }
            }
            Command::Simulate => self.power_up_or_not(),
            Command::Live => self.plug_in_or_not(),
            Command::Analyzer => self.analyzer_or_not(),
            Command::Signals => self.signals_or_not(),
            Command::Returns => self.returns_or_not(),
            Command::Wanted => self.wanted_or_not(),
            Command::Fill => self.fill_copper(),
            Command::Route => self.route_all(),
            Command::Arrange => self.place_from_anywhere(),
            Command::Panels => self.panels = !self.panels,
            Command::NextLoose => self.next_loose(),
            Command::Loose => self.loose = !self.loose,
            Command::What => self.ask_what(),
            Command::Guide => self.guide_or_not(),
            Command::AddParts => self.choose_part_files(),
            Command::Packs => self.open_packs(),
            Command::Bring => self.requests.push(Request::ChooseFolder),
            Command::MakePart => self.make_part(),
            Command::Script => self.script_or_not(),
            Command::Reload => {
                self.shelves.forget();
                if let Some(path) = self.doc.as_ref().map(|d| d.path.clone()) {
                    self.leave(Next::Open(path));
                }
            }
        }
    }

    /// Around the pointer, or else the middle.
    fn zoom_by(&mut self, factor: f64) {
        let [w, h] = self.camera.size();
        let at = self.pointer.unwrap_or([w / 2.0, h / 2.0]);
        if self.in_space() {
            self.zoom_space(factor.ln(), at);
        } else {
            self.camera.zoom(factor, at);
        }
    }

    /// Turns the board over around the middle of what is seen.
    fn flip(&mut self) {
        let [left, top, right, bottom] = self.insets();
        let [w, h] = self.camera.size();
        let middle = [(left + w - right) / 2.0, (top + h - bottom) / 2.0];
        let under = self.camera.to_board(middle);
        self.camera.flip();
        let now = self.camera.to_screen(under);
        self.camera.pan([middle[0] - now[0], middle[1] - now[1]]);
    }

    fn select_net(&mut self) {
        let Some(doc) = &self.doc else { return };
        let mut nets: Vec<NetId> = doc.selection.iter().map(|t| doc.net_of(*t)).collect();
        nets.retain(|n| *n != NetId::NONE);
        nets.sort_unstable_by_key(|n| n.0);
        nets.dedup();
        if nets.is_empty() {
            let what = if doc.is_schematic() { "wire, pin or label" } else { "track, pad or via" };
            self.tell(format!("Select a {what} first, then press N"), false);
        } else {
            self.select(nets.into_iter().map(Target::Net).collect());
        }
    }

    fn show_layers(&mut self, preset: Preset) {
        if let Some(doc) = &mut self.doc {
            doc.show(preset);
        }
        self.keep_sketch_layer(false);
    }

    /// Takes events and moves on to the time `now`, in seconds. Draws nothing yet.
    pub fn update(&mut self, events: impl IntoIterator<Item = Event>, now: f64) {
        self.wear();
        let dt = (now - self.now).clamp(0.0, 0.05);
        self.now = now;
        self.finish_loading();
        self.finish_loading_other();
        self.keep_work();
        self.give_usual();
        self.follow_path();
        self.finish_script();
        self.camera.advance(dt);
        self.keep_hand();
        for e in events {
            if e == Event::Key(Key::Enter) && self.hand_clicks() {
                self.click_at_hand();
                continue;
            }
            let step = matches!(e, Event::Press(_) | Event::Release(_) | Event::Key(_));
            self.take(e);
            if step {
                // Each of these can change what the next one meets.
                self.pass(0.0);
            }
        }
        self.advance_space(dt as f32);
        let before = self.moved_by();
        self.pass(dt as f32);
        if self.moved_by() != before {
            // What is said about a move, and its lines, were laid out before it went on.
            self.pass(0.0);
        }
        if let Some(f) = &mut self.followed {
            f.advance(dt);
        }
        self.watch_scripts();
        self.look_at_nets();
        self.look_aside();
        self.look_for_clashes();
        self.look_for_loose();
        self.hear_router();
        self.hear_matcher();
        self.hear_fanout();
        self.look_for_advice();
        self.hear_why();
        self.look_at_copper();
        self.save_at_last();
        self.look_at_layouts();
        self.look_at_auto();
        self.look_at_whole();
        self.look_at_boards();
        self.look_at_layers();
        self.finish_tidying();
        self.look_around();
        self.look_at_checks();
        self.look_at_repairs();
        self.look_at_power();
        self.look_at_analyzer();
        self.look_at_signals();
        self.look_at_returns();
        self.look_at_live();
        self.look_at_new_parts();
        self.look_at_carried();
        self.look_at_bringing();
        if self.notice.as_ref().is_some_and(|n| n.until <= now) {
            self.notice = None;
        }
    }

    fn take(&mut self, e: Event) {
        let k = self.ui.scale;
        match e {
            Event::Pointer(p) => {
                self.drop_hand();
                self.pointer = Some(p);
                self.ui.input.pointer = Some([p[0] as f32 / k, p[1] as f32 / k]);
            }
            Event::PointerLeft => {
                self.pointer = None;
                self.ui.input.pointer = None;
            }
            Event::Press(b) => self.ui.input.pressed = Some(b),
            Event::Release(b) => self.ui.input.released = Some(b),
            Event::Wheel(notches) => {
                if !self.over_ui() && self.turn_knob(notches) {
                } else if self.over_ui() {
                    self.ui.input.scroll += notches as f32 * 60.0;
                } else if let Some(p) = self.pointer {
                    if self.in_space() {
                        self.zoom_space(NOTCH.ln() * notches, p);
                    } else {
                        self.camera.zoom(NOTCH.powf(notches), p);
                    }
                }
            }
            Event::Scroll(by) => {
                if !self.over_ui() && self.turn_knob(by[1] / 40.0) {
                } else if self.over_ui() {
                    self.ui.input.scroll += by[1] as f32 / k;
                } else if let Some(p) = self.pointer.filter(|_| self.ui.input.mods.command) {
                    if self.in_space() {
                        return self.zoom_space(by[1] * 0.005 / k as f64, p);
                    }
                    self.camera.zoom_now((by[1] * 0.005 / k as f64).exp(), p);
                } else if self.in_space() {
                    self.scroll_space(by);
                } else {
                    self.camera.pan(by);
                }
            }
            Event::Pinch(factor) => {
                if let Some(p) = self.pointer.filter(|_| !self.over_ui()) {
                    if self.in_space() {
                        self.zoom_space(factor.ln(), p);
                    } else {
                        self.camera.zoom_now(factor, p);
                    }
                }
            }
            Event::Key(key) => {
                let before = self.takes_text();
                self.key(key);
                self.opened_by = (!before && self.takes_text()).then_some(key);
            }
            Event::Paste(t) => {
                if self.takes_text() {
                    self.ui.input.text.push_str(&t);
                } else {
                    self.paste(&t);
                }
            }
            Event::KeyUp(Key::Space) => self.space = false,
            Event::KeyUp(_) => {}
            Event::Text(t) => {
                let mut letters = t.chars().flat_map(char::to_lowercase);
                let first = letters.next().filter(|_| letters.next().is_none());
                let echo = first.is_some() && self.opened_by.take() == first.map(Key::Letter);
                if self.takes_text() && !self.ui.input.mods.command && !echo {
                    self.ui.input.text.push_str(&t);
                }
            }
            Event::Mods(m) => self.ui.input.mods = m,
            Event::Resize(size) => {
                self.camera.resize(size.map(f64::from));
            }
            Event::Scale(s) => {
                self.system_scale = s as f32;
                self.set_prefs(self.prefs.clone());
            }
            Event::SaveScript(file) => self.save_script(file, true),
            Event::SavePack(file) => self.save_pack(file),
            Event::Cards(cards) => self.cards = Some(cards),
            Event::FileOver(over) => self.file_over = over,
            Event::File(path) => {
                self.file_over = false;
                if ecad_bench::is_program(&path) {
                    return self.take_program(path);
                }
                if crate::analyzer::is_measured(&path) {
                    return self.open_measured(&path);
                }
                if crate::plans::is_drawing(&path) {
                    return self.open_drawing(&path);
                }
                // Parts and designs of other programs come as such files too.
                let for_page = self.colors.is_some() && crate::colors::is_colors(&path);
                if for_page || crate::colors::holds_colors(&path) {
                    return self.open_color_file(&path);
                }
                if path.extension().is_some_and(|e| e == "kern") {
                    return self.open_script(&path);
                }
                if path.is_dir() || ecad_migrate::is_packed(&path) {
                    return self.bring(path);
                }
                if add_parts::is_part(&path) {
                    return self.adding.push(path);
                }
                self.leave(Next::Open(path));
            }
            Event::Create(path) => drop(self.create(&path)),
            Event::LostFocus => {
                self.space = false;
                self.drag = None;
                if self.moving.as_ref().is_some_and(|m| m.held) {
                    self.cancel_move();
                }
                if self.is_dragging_copper() {
                    self.drop_tool();
                }
                self.ui.input.mods = Mods::default();
            }
        }
    }

    pub(crate) fn over_ui(&self) -> bool {
        self.ui.covered || self.in_window()
    }

    /// Whether something lies over the design and wants an answer first.
    pub fn in_window(&self) -> bool {
        self.palette.is_some()
            || self.question.is_some()
            || self.menu.is_some()
            || self.jobs.open.is_some()
            || self.review.is_some()
            || self.making.is_some()
            || self.printing.is_some()
            || self.arrival.is_some()
            || self.bringing.is_some()
            || self.adding.is_open()
            || self.new_part.open
            || self.numbering.is_some()
            || self.naming.is_some()
            || self.prefs_open
            || self.about_open
            || self.colors.is_some()
            || self.packs.is_some()
            || self.followed.is_some()
            || self.blocks.is_some()
            || self.variants.is_some()
            || self.chooser.is_some()
    }

    /// Whether letters are typed into something, and are not commands.
    pub(crate) fn takes_text(&self) -> bool {
        self.palette.is_some()
            || self.chooser.is_some()
            || self.blocks.is_some()
            || self.variants.is_some()
            || self.typing.is_some()
            || self.menu.as_ref().is_some_and(|m| m.is_long())
            || self.asks_for_words()
            || self.scripts.has_focus()
            || self.power.is_typing()
            || self.analyzer.is_typing()
            || self.wanted.is_typing()
            || self.signals.is_typing()
            || self.packs.as_ref().is_some_and(|p| p.is_typing())
            || self.live.is_typing()
            || self.types_length()
            || self.types_size()
            || self.new_part.open
            || self.naming.is_some()
    }

    /// Copies what is picked in the open field, takes it out, or puts something in.
    fn use_clipboard(&mut self, key: Key) {
        if key == Key::Letter('v') {
            return self.requests.push(Request::Paste);
        }
        let typing = self.typing.as_mut().map(|t| &mut t.line);
        let words = self.drawing.as_mut().and_then(Drawing::line);
        let query = self.palette.as_mut().map(|p| p.query_mut());
        let query = query.or(self.chooser.as_mut().map(|c| c.query_mut()));
        let query = query.or(self.blocks.as_mut().map(|b| b.query_mut()));
        let query = query.or(self.variants.as_mut().map(|v| v.query_mut()));
        let query = query.or(self.new_part.line());
        let query = query.or(self.naming.as_mut().map(|n| n.line()));
        let query = query.or(self.packs.as_mut().and_then(|p| p.line()));
        let script = self.scripts.line();
        let Some(line) = query.or(typing).or(words).or(script) else {
            return;
        };
        let picked = line.text()[line.picked()].to_owned();
        if picked.is_empty() {
            return;
        }
        if key == Key::Letter('x') {
            line.insert("");
        }
        self.requests.push(Request::Copy(picked));
    }

    /// Goes through what can be pressed, where the keys have nothing better to do: on the start
    /// screen, in windows that ask something, and in the panels after F6.
    fn steps(&mut self, key: Key) -> bool {
        let mods = self.ui.input.mods;
        if mods.command || mods.alt || self.takes_text() || self.palette.is_some() {
            return false;
        }
        let asks = self.question.is_some()
            || self.review.is_some()
            || self.making.is_some()
            || self.printing.is_some();
        let is_window = self.prefs_open
            || self.about_open
            || self.colors.is_some()
            || self.packs.is_some()
            || self.adding.is_open()
            || self.bringing.is_some();
        let is_alone = asks || is_window || self.is_at_start();
        if key == Key::F6 {
            self.ui.focus_next(mods.shift);
            return true;
        }
        let has_focus = self.ui.focus().is_some();
        match key {
            Key::Tab if is_alone || has_focus => self.ui.focus_next(mods.shift),
            Key::Up if has_focus => self.ui.focus_towards([0.0, -1.0]),
            Key::Down if has_focus => self.ui.focus_towards([0.0, 1.0]),
            Key::Left if has_focus && self.ui.nudge(-0.05) => {}
            Key::Right if has_focus && self.ui.nudge(0.05) => {}
            Key::Left if has_focus => self.ui.focus_towards([-1.0, 0.0]),
            Key::Right if has_focus => self.ui.focus_towards([1.0, 0.0]),
            Key::Down | Key::Right if self.is_at_start() && !asks => self.ui.focus_next(false),
            Key::Enter | Key::Space if has_focus => self.ui.press_focus(),
            Key::Escape if has_focus && !is_alone => self.ui.unfocus(),
            _ => return false,
        }
        true
    }

    fn key(&mut self, key: Key) {
        let mods = self.ui.input.mods;
        if self.steps(key) {
            return;
        }
        let asks = self.question.is_some()
            || self.review.is_some()
            || self.making.is_some()
            || self.printing.is_some();
        let clipboard = matches!(key, Key::Letter('c' | 'v' | 'x'));
        if self.packs.is_some() && self.takes_text() && mods.command && clipboard {
            return self.use_clipboard(key);
        }
        if asks
            || self.adding.is_open()
            || self.bringing.is_some()
            || self.arrival.is_some()
            || self.followed.is_some()
            || self.numbering.is_some()
            || self.prefs_open
            || self.about_open
            || self.colors.is_some()
            || self.packs.is_some()
        {
            self.ui.input.keys.push(key);
            return;
        }
        let types = self.power.is_typing() || self.live.is_typing();
        let types = types
            || self.types_length()
            || self.types_size()
            || self.analyzer.is_typing()
            || self.wanted.is_typing()
            || self.signals.is_typing();
        let is_for_words = clipboard || !matches!(key, Key::Letter(l) if l != 'a');
        if types && self.palette.is_none() && (!mods.command || is_for_words) {
            return self.ui.input.keys.push(key);
        }
        if self.takes_text() && mods.command && clipboard {
            return self.use_clipboard(key);
        }
        if self.chooser.is_some()
            || self.blocks.is_some()
            || self.variants.is_some()
            || self.new_part.open
            || self.naming.is_some()
        {
            return self.ui.input.keys.push(key);
        }
        if self.palette.is_none() && self.menu.is_none() && self.scripts.takes(key, mods) {
            return self.ui.input.keys.push(key);
        }
        if self.palette.is_none()
            && (self.typing.is_some() || self.menu.is_some() || self.asks_for_words())
        {
            let own = !mods.command || !matches!(key, Key::Letter(l) if l != 'a');
            if own {
                return self.ui.input.keys.push(key);
            }
            self.menu = None;
            if key == Key::Letter('z') {
                self.typing = None;
                self.drop_begun();
                return;
            }
            self.finish_words();
            // All other commands first take over what was typed.
            if !self.settle() {
                return;
            }
        }
        if self.at_start && self.palette.is_none() && !mods.command {
            // The project behind the start screen is not for letters now.
            self.at_start = key != Key::Escape;
            return;
        }
        if self.palette.is_some() {
            if mods.command && key == Key::Letter('k') {
                self.palette = None;
            } else {
                self.ui.input.keys.push(key);
            }
            return;
        }
        if self.jobs.open.is_some() {
            use Key::{Down, Enter, Escape, Left, Right, Up};
            if matches!(key, Up | Down | Left | Right | Enter | Escape) {
                return self.ui.input.keys.push(key);
            }
            self.open_job(None);
        }
        if key == Key::Escape && self.stop_asking() {
            return;
        }
        if self.compare_key(key) {
            return;
        }
        if self.point_key(key, mods) {
            return;
        }
        match self.hear(key) {
            Heard::Run(command) if self.turn_drawn(command) => return,
            Heard::Run(command) => return self.run(command),
            Heard::Taken => return,
            Heard::Nothing => {}
        }
        if !mods.command && self.draw_key(key) {
            return;
        }
        let command = match (mods.command, key) {
            (true, Key::Letter('n')) if mods.shift => Command::Window,
            (true, Key::Letter('n')) => Command::New,
            (true, Key::Letter('o')) => Command::Open,
            (true, Key::Letter('k' | 'f')) => Command::Search,
            (true, Key::Letter('r')) | (false, Key::F5) => Command::Reload,
            (true, Key::Letter('s')) => Command::Save,
            (true, Key::Letter('z')) if mods.shift => Command::Redo,
            (true, Key::Letter('z')) => Command::Undo,
            (true, Key::Letter('y')) => Command::Redo,
            (true, Key::Letter('d')) => Command::Duplicate,
            (true, Key::Letter('c')) => Command::Copy,
            (true, Key::Letter('x')) => Command::Cut,
            (true, Key::Letter('v')) => Command::Paste,
            (true, Key::Letter(',')) => Command::Preferences,
            (true, Key::Letter('m')) => Command::Make,
            (true, Key::Letter('p')) => Command::Print,
            (true, Key::Letter('l')) => Command::Look,
            (true, _) => return,
            (_, Key::Letter('m')) if mods.shift => Command::Arrange,
            (_, Key::Letter('m')) => Command::Move,
            (_, Key::Letter('r')) if mods.shift => Command::TurnBack,
            (_, Key::Letter('r')) => Command::Turn,
            (_, Key::Letter('l')) if self.on_schematic() => Command::Label,
            (_, Key::Letter('l')) if mods.shift => Command::Lock,
            (_, Key::Letter('l')) => Command::Lengths,
            (_, Key::Letter('t')) if mods.shift && self.on_schematic() => Command::Tidy,
            (_, Key::Letter('t')) if self.moving.is_some() => Command::Follow,
            (_, Key::Letter('t')) if self.on_schematic() => Command::Text,
            (_, Key::Letter('t')) if self.has_selection() => Command::Follow,
            (_, Key::Letter('t')) => Command::BoardText,
            (_, Key::Letter('a')) if mods.shift && self.on_schematic() => Command::Around,
            (_, Key::Letter('a')) => Command::Part,
            (_, Key::Letter('d')) if mods.shift => Command::Arc,
            (_, Key::Letter('p')) if mods.shift => Command::Footprint,
            (_, Key::Letter('p')) if !self.on_schematic() => Command::Zone,
            (_, Key::Letter('i')) if !self.on_schematic() => Command::Wanted,
            (_, Key::Letter('o')) if self.on_schematic() => Command::Fields,
            (_, Key::Letter('o')) => Command::Outline,
            (_, Key::Letter('d')) => Command::Line,
            (_, Key::Letter('s')) if self.on_schematic() => Command::Signal,
            (_, Key::Letter('s')) => Command::Rectangle,
            (_, Key::Letter('c')) => Command::Circle,
            (_, Key::Letter('g')) => Command::Polygon,
            (_, Key::Letter('p')) => Command::Power,
            (_, Key::Letter('w')) if self.on_schematic() => Command::Wire,
            (_, Key::Letter('w')) if mods.shift => Command::Route,
            (_, Key::Letter('w')) if mods.alt => Command::Pair,
            (_, Key::Letter('w')) => Command::Track,
            (_, Key::Letter('b')) if !self.on_schematic() => Command::Fill,
            (_, Key::Letter('b')) if mods.shift => Command::Blocks,
            (_, Key::Letter('b')) => Command::Bus,
            (_, Key::Letter('x')) if !self.on_schematic() => Command::Fanout,
            (_, Key::Letter('x')) => Command::Unused,
            (_, Key::Delete | Key::Backspace) => Command::Delete,
            (_, Key::Letter('f')) if !mods.shift && self.has_selection() => Command::Swap,
            (_, Key::Letter('/')) => Command::Search,
            (_, Key::Letter('f')) => Command::Flip,
            (_, Key::Letter('n')) if mods.shift && self.on_schematic() => Command::Number,
            (_, Key::Letter('n')) => Command::SelectNet,
            (_, Key::Letter('u')) if mods.shift => Command::Usual,
            (_, Key::Letter('u')) => Command::Units,
            (_, Key::Letter('z')) => Command::ZoomToSelection,
            (_, Key::Letter('3')) if mods.alt => Command::Space,
            (_, Key::Letter('1')) => Command::Front,
            (_, Key::Letter('2')) => Command::Back,
            (_, Key::Letter('3')) => Command::Copper,
            (_, Key::Letter('4')) => Command::Default,
            (_, Key::Home) => Command::Fit,
            (_, Key::F1) => Command::Guide,
            (_, Key::Letter('?')) => Command::What,
            (_, Key::F(7)) if mods.shift => Command::Signals,
            (_, Key::F(7)) => Command::Check,
            (_, Key::F8) if mods.shift => Command::Whole,
            (_, Key::F8) if mods.alt => Command::Compare,
            (_, Key::F8) => Command::Update,
            (_, Key::F9) => Command::Script,
            (_, Key::F(10)) => Command::Simulate,
            (_, Key::F(11)) => Command::Live,
            (_, Key::F(12)) if mods.shift => Command::Returns,
            (_, Key::F(12)) => Command::Analyzer,
            (_, Key::Tab) => Command::Switch,
            (_, Key::Letter('h')) => Command::Panels,
            (_, Key::Letter('j')) => Command::NextLoose,
            (_, Key::Letter('k')) if mods.shift && !self.on_schematic() => Command::Keep,
            (_, Key::Letter('k')) => Command::Loose,
            (_, Key::Space) => {
                self.space = true;
                return;
            }
            (_, Key::Escape) => {
                self.drop_hand();
                if !self.cancel_move()
                    && self.drag.take().is_none()
                    && !self.stop_reading()
                    && !self.close_results()
                {
                    self.select(Vec::new());
                }
                return;
            }
            (_, Key::Letter('e')) => Command::Edit,
            (_, Key::Letter('v')) if mods.shift => Command::Variants,
            (_, Key::Letter('v')) => Command::Value,
            (_, Key::Enter) if self.on_sheet_symbol().is_some() => Command::OpenSheet,
            (_, Key::Enter) => Command::Edit,
            (_, Key::Up) if mods.alt => Command::SheetAbove,
            (_, Key::PageUp) if self.on_schematic() => Command::PreviousSheet,
            (_, Key::PageDown) if self.on_schematic() => Command::NextSheet,
            (_, Key::PageUp) => Command::OnFront,
            (_, Key::PageDown) => Command::OnBack,
            (_, Key::Letter('+' | '=')) => Command::Closer,
            (_, Key::Letter('-')) => Command::Further,
            _ => return,
        };
        // What a finished board does is asked for from its pages, too.
        use Command::{Analyzer, Live, Returns, Signals, Simulate};
        if self.on_schematic() && matches!(command, Simulate | Live | Analyzer | Signals | Returns) {
            return match self.what_lacks(crate::jobs::Does::Run(command)) {
                Some(why) => self.tell(why.to_owned(), false),
                None => self.do_next(command),
            };
        }
        self.run(command);
    }

    pub(crate) fn has_selection(&self) -> bool {
        self.doc.as_ref().is_some_and(|d| !d.selection.is_empty())
    }

    pub(crate) fn on_schematic(&self) -> bool {
        self.doc.as_ref().is_some_and(Document::is_schematic)
    }

    fn activate(&mut self, l: Layer) {
        if let Some(doc) = &mut self.doc {
            doc.activate(Surface::Layer(l));
        }
        self.keep_sketch_layer(true);
    }

    /// Lays out one frame and reacts to what happened.
    pub(crate) fn pass(&mut self, dt: f32) {
        let k = self.ui.scale;
        let [w, h] = self.camera.size().map(|v| v as f32 / k);
        let window = Area::new(0.0, 0.0, w, h);
        self.ui.letters.begin();
        self.ui.begin(window, dt);
        if self.in_space() {
            self.interface(window);
            // The interface may have gone back to the flat board.
            if self.in_space() {
                self.space_canvas(STEADY * k as f64);
            }
            return self.ui.end();
        }
        theme::over(Some(self.over()));
        self.labels();
        self.loose_lines();
        self.measured_way();
        self.old_ways();
        self.mark_warmest();
        self.draw_live(window);
        self.draw_returns(window);
        self.clash_marks();
        self.plan_lines();
        self.cross_out();
        self.place_signs(window);
        self.draw_mark();
        self.draw_hand();
        self.guide_marks();
        self.why_marks();
        self.mark_analyzer();
        self.selection_box();
        theme::over(None);
        self.interface(window);
        self.canvas();
        self.ui.end();
    }

    pub(crate) fn board_point(&self, p: Point) -> Pt {
        // From far away the window shows more than there are numbers for places.
        let [x, y] = self.camera.to_board(p).map(|v| v.clamp(-FURTHEST, FURTHEST));
        pt(round(x), round(y))
    }

    /// The pointer on the board itself.
    fn canvas(&mut self) {
        let input = &self.ui.input;
        let (pressed, released) = (input.pressed, input.released);
        let free = !self.over_ui() && !self.ui.is_held() && self.doc.is_some();
        let Some(p) = self.pointer else {
            if self.drag.is_none() {
                self.hover(None);
            }
            return;
        };
        let steady = STEADY * self.ui.scale as f64;
        if pressed == Some(Button::Left) && free {
            // What was put down before is not what this click is about.
            self.settle_move();
        }
        match pressed {
            Some(Button::Middle | Button::Right) if free => self.drag = Some(Drag::Pan { last: p }),
            Some(Button::Left) if free && self.space => self.drag = Some(Drag::Pan { last: p }),
            Some(Button::Left) if free && self.moving.is_some() => {
                self.follow(p);
                self.put_down();
            }
            Some(Button::Left) if free && self.drawing.is_some() => self.draw_down(p),
            Some(Button::Left) if free => self.drag = Some(Drag::Press { start: p }),
            _ => {}
        }
        match self.drag {
            Some(Drag::Pan { last }) => {
                self.camera.pan([p[0] - last[0], p[1] - last[1]]);
                self.drag = Some(Drag::Pan { last: p });
            }
            Some(Drag::Press { start }) if (p[0] - start[0]).hypot(p[1] - start[1]) > steady => {
                if self.looks_only() || self.shows_live() {
                    // There is nothing to move, so the page itself does.
                    self.drag = Some(Drag::Pan { last: p });
                } else if self.pull_wire(start) {
                    self.draw_to(p);
                } else if self.starts_move(start) {
                    self.pick_up(false, Some(start));
                } else {
                    self.drag = Some(Drag::Box { start });
                }
            }
            _ => {}
        }
        let held = self.moving.as_ref().map(|m| m.held);
        if held == Some(true) || (held.is_some() && free) {
            self.follow(p);
        }
        if held == Some(true) && released == Some(Button::Left) {
            self.put_down();
        }
        if self.drawing.is_some() && self.drag.is_none() {
            if free || self.drawing.as_ref().is_some_and(Drawing::is_held) {
                self.draw_to(p);
            }
            if released == Some(Button::Left) {
                self.draw_up();
            }
        }
        if released.is_some() {
            match self.drag.take() {
                Some(Drag::Press { start }) => self.click(start),
                Some(Drag::Box { start }) => self.take_box(start, p),
                _ => {}
            }
        }
        self.ui.cursor = match self.drag {
            Some(Drag::Pan { .. }) => Cursor::Grabbing,
            _ if held.is_some() && free => Cursor::Grabbing,
            Some(Drag::Box { .. }) => Cursor::Cross,
            None if free && self.space => Cursor::Hand,
            None if free => self.draw_cursor(p).unwrap_or(self.ui.cursor),
            _ => self.ui.cursor,
        };
        let idle = self.moving.is_none() && self.drawing.is_none();
        if self.drag.is_none() && !self.camera.moving() && idle {
            // While a list shows something, it decides what is lit.
            if free {
                let first = self.pick(p).into_iter().next();
                self.hover(first);
            }
        } else {
            self.hover(None);
        }
    }

    /// Whether a drag from here moves the selection. Zones lie under almost everything, so they
    /// only move on command.
    fn starts_move(&self, start: Point) -> bool {
        let Some(doc) = &self.doc else { return false };
        if self.ui.input.mods.shift || doc.selection.is_empty() {
            return false;
        }
        let selected = doc.editable(&doc.selection, true).targets;
        let under = doc.editable(&self.pick(start), true).targets;
        let is_zone = |t: &Target| matches!(*t, Target::Item(i) if is_zone(doc.item(i).source));
        under.iter().any(|t| selected.contains(t) && !is_zone(t))
    }

    pub(crate) fn pick(&self, p: Point) -> Vec<Target> {
        let reach = REACH * self.ui.scale as f64 / self.camera.scale();
        let at = self.board_point(p);
        self.doc.as_ref().map_or(Vec::new(), |d| d.pick(at, reach, self.camera.flipped()))
    }

    fn click(&mut self, p: Point) {
        if self.shows_live() {
            return self.click_live(p);
        }
        let steady = STEADY * self.ui.scale as f64;
        let before = self.last_click.take();
        let before = before.filter(|(_, q)| (p[0] - q[0]).hypot(p[1] - q[1]) <= steady);
        let double = before.is_some_and(|(t, _)| self.now - t < DOUBLE_CLICK);
        let found = self.pick(p);
        let Some(doc) = &self.doc else { return };
        if double {
            if let (Some(pages), Some(&Target::Part(p))) = (&doc.pages, found.first())
                && let Some(sheet) = pages.below(pages.owner(p))
            {
                return self.show_sheet(sheet);
            }
            let net = found.first().map(|t| doc.net_of(*t)).filter(|n| *n != NetId::NONE);
            if let Some(net) = net {
                return self.select(vec![Target::Net(net)]);
            }
            if let Some(&words @ Target::Item(_)) = found.first()
                && doc.settings(words).first().is_some_and(|s| s.0.is_empty())
            {
                self.select(vec![words]);
                return self.begin_with(&[]);
            }
        }
        self.last_click = Some((self.now, p));
        let Some(first) = found.first().copied() else {
            if !self.ui.input.mods.shift {
                self.select(Vec::new());
            }
            return;
        };
        let mut selection = doc.selection.clone();
        if self.ui.input.mods.shift {
            match selection.iter().position(|t| *t == first) {
                Some(i) => drop(selection.remove(i)),
                None => selection.push(first),
            }
        } else {
            // Another click in the same place goes on to what lies below.
            let next = match selection.as_slice() {
                [only] if before.is_some() => {
                    found.iter().position(|t| t == only).map_or(0, |i| (i + 1) % found.len())
                }
                _ => 0,
            };
            selection = vec![found[next]];
        }
        self.select(selection);
    }

    fn take_box(&mut self, from: Point, to: Point) {
        let area = Rect::of([self.board_point(from), self.board_point(to)]);
        let flipped = self.camera.flipped();
        let Some(doc) = &self.doc else { return };
        // As in KiCad: to the left takes all it touches, to the right what is wholly inside.
        let mut found = doc.pick_box(area, to[0] < from[0], flipped);
        if self.ui.input.mods.shift {
            let mut all = doc.selection.clone();
            found.retain(|t| !all.contains(t));
            all.append(&mut found);
            found = all;
        }
        self.select(found);
    }

    fn selection_box(&mut self) {
        let (Some(Drag::Box { start }), Some(p)) = (self.drag, self.pointer) else { return };
        let k = self.ui.scale as f64;
        let low = [start[0].min(p[0]) / k, start[1].min(p[1]) / k];
        let size = [(start[0] - p[0]).abs() / k, (start[1] - p[1]).abs() / k];
        let area = Area::new(low[0] as f32, low[1] as f32, size[0] as f32, size[1] as f32);
        let color = if p[0] < start[0] { self.ui.light } else { theme::TEXT };
        self.ui.frame(area, 2.0, color.fade(0.08), color.fade(0.9));
    }

    /// What the design that is open lies on.
    fn over(&self) -> Over {
        if self.on_schematic() { Over::Page } else { Over::Board }
    }

    fn grid(&self) -> Option<Grid> {
        self.doc.as_ref()?;
        let step = self.grid_step();
        let [x, y] = self.camera.to_board([0.0, 0.0]);
        let nearest = [(x / step).round() * step, (y / step).round() * step];
        Some(Grid {
            color: if theme::is_dark(self.over()) {
                [0.55, 0.62, 0.72, 0.28]
            } else {
                [0.30, 0.34, 0.40, 0.34]
            },
            origin: self.camera.to_screen(nearest).map(|v| v as f32),
            step: (step * self.camera.scale()) as f32,
            radius: 0.6 * self.ui.scale,
        })
    }

    pub fn grid_step(&self) -> f64 {
        let k = self.ui.scale as f64;
        if self.on_schematic() {
            return page_grid_step(self.camera.scale(), k);
        }
        grid_step(self.unit, self.camera.scale(), k)
    }

    /// The nets that are shown, with everything else dimmed.
    pub(crate) fn focus(&self) -> Vec<NetId> {
        let net = |t: &Target| match t {
            Target::Net(n) => Some(*n),
            _ => None,
        };
        self.doc.as_ref().map_or(Vec::new(), |d| d.selection.iter().filter_map(net).collect())
    }

    /// The colours of what is shown now, from the bottom up.
    pub fn paints(&self) -> Vec<Paint> {
        let Some(doc) = &self.doc else { return Vec::new() };
        match (&doc.pages, self.trial()) {
            // The page itself may not have any wires or parts yet.
            (Some(pages), Some(t)) => pages.paints(&t.scene),
            _ => doc.paints(self.camera.flipped()),
        }
    }

    /// Draws the frame. Gives `true` if another one should follow at once.
    pub fn draw(&mut self, stage: &mut Stage, output: &wgpu::TextureView) -> bool {
        self.wear();
        let changed = std::mem::take(&mut self.changed);
        let mut parts: [(Vec<Paint>, f32); 4] = Default::default();
        if let Some(c) = self.chooser.as_mut().filter(|c| c.fresh) {
            c.fresh = false;
            stage.set(Part::Sample, c.sample().map(|s| &s.scene));
        }
        if let Some(scene) = self.followed.as_mut().and_then(|f| f.new_scene()) {
            stage.set(Part::Sample, Some(scene));
        }
        if self.new_part.open && std::mem::take(&mut self.new_part.fresh) {
            stage.set(Part::Sample, self.new_part.sample().map(|s| &s.scene));
        }
        if let Some(scene) = self.new_map() {
            stage.set(Part::Map, Some(scene));
        }
        if let Some(scene) = self.new_glow() {
            stage.set(Part::Map, Some(&scene));
        }
        if let Some(doc) = &self.doc {
            let trial = self.trial().map(|t| &t.scene).or(self.repaired().map(|r| r.0));
            if changed.board {
                stage.set(Part::Board, Some(trial.unwrap_or(&doc.scene)));
            }
            if (changed.board || changed.hidden) && trial.is_none() {
                let moving = self.moving.as_ref().filter(|m| !m.copy).map(|m| &m.items);
                let hidden = moving.map(Vec::as_slice).or(self.ghost().map(|g| g.hidden));
                stage.hide(Part::Board, &doc.scene, hidden.unwrap_or(&[]));
            }
        }
        if let Some(doc) = &self.doc {
            let shapes = |targets: &[Target]| (!targets.is_empty()).then(|| doc.extract(targets));
            let sketch = self.drawing.as_ref().and_then(|d| d.sketch.as_ref());
            if changed.selection
                && let Some(sketch) = sketch
            {
                stage.set(Part::Selection, sketch.shown.as_ref());
            } else if changed.selection
                && let Some(ghost) = self.ghost()
            {
                stage.set(Part::Selection, ghost.head);
            } else if changed.selection
                && let Some((_, new)) = self.repaired()
            {
                stage.set(Part::Selection, Some(new));
            } else if changed.selection {
                match (self.trial(), &self.moving) {
                    (Some(t), _) => stage.set(Part::Selection, Some(&t.lit)),
                    (None, Some(m)) => stage.set(Part::Selection, Some(&m.shapes)),
                    (None, None) => stage.set(Part::Selection, shapes(&doc.selection).as_ref()),
                }
            }
            if changed.hover {
                let following = self.moving.as_ref().and_then(Moving::following);
                let shown = following.or_else(|| shapes(doc.lit().as_slice()));
                let pushed = self.ghost().and_then(|g| g.pushed);
                stage.set(Part::Hover, pushed.or(shown.as_ref()));
            }
            let mut paints = self.paints();
            let has_map = self.shows_map() || self.shows_glow();
            if has_map {
                paints = self.over_map(&paints);
            }
            // Away from what is behind the design.
            let end = if theme::is_dark(self.over()) { 1.0 } else { 0.0 };
            let lit = |by: f32, alpha: f32| -> Vec<Paint> {
                let light = |p: &Paint| {
                    let hole = matches!(p.surface, Surface::PlatedHoles | Surface::BareHoles);
                    let [r, g, b, a] = p.color;
                    if is_fill(p.surface) {
                        // Only a little, so that what is drawn on it can still be read.
                        let up = |v: f32| v + (end - v) * by * 0.2;
                        return Paint { surface: p.surface, color: [up(r), up(g), up(b), a] };
                    }
                    let up = |v: f32| v + (end - v) * by;
                    // Holes only get light enough for dark letters across them.
                    let color = if hole && alpha < 1.0 {
                        [r, g, b, a]
                    } else if hole {
                        [0.62, 0.55, 0.55, 1.0]
                    } else {
                        [up(r), up(g), up(b), alpha]
                    };
                    Paint { surface: p.surface, color }
                };
                paints.iter().map(light).collect()
            };
            let matched = self.matching().is_some_and(Matching::is_focused)
                || self.fanout().is_some_and(Fanout::is_focused);
            let focused = matched || !self.focus().is_empty();
            let mut selected = lit(if focused { 0.12 } else { 0.55 }, 1.0);
            if self.ghost().is_some_and(|g| !g.is_ok) {
                // What cannot stay there.
                let bad = theme::ERROR.rgba();
                selected.iter_mut().for_each(|p| p.color = bad);
            }
            let moves = self.moving.is_some() || self.ghost().is_some_and(|g| g.is_on);
            let hovered = if moves { lit(0.4, 0.9) } else { lit(0.7, 0.55) };
            let is_live = self.shows_live();
            let board = if focused {
                DIMMED
            } else if is_live {
                DUSK
            } else {
                1.0
            };
            parts = [
                (App::map_paints(), if has_map { 1.0 } else { 0.0 }),
                (paints, board),
                (selected, if doc.has_zone() { 0.45 } else { 1.0 }),
                (hovered, 1.0),
            ];
        }
        let was_in_space = self.in_space();
        let space = self.draw_space(stage);
        // The interface was laid out for 3D, so it needs another frame if that failed.
        let has_left = was_in_space && !self.in_space();
        let goes_on = has_left || space.as_ref().is_some_and(|s| s.1);
        if space.is_some() {
            parts = Default::default();
        }
        // The lines of a schematic would fade away from afar.
        let thinnest = if self.on_schematic() { self.ui.scale } else { 0.0 };
        let followed = self.followed.as_ref().and_then(|f| f.sample(self.ui.scale));
        let sample = followed.or_else(|| {
            let (view, corner) = self.sample_view()?;
            // They were made on another thread, which knows no theme.
            let own = |p: &Paint| Paint { color: theme::paint(p.surface), ..*p };
            let paints = self.shown_sample()?.0.paints.iter().map(own).collect();
            Some(Sample { view, corner, paints })
        });
        let frame = Frame {
            sample,
            view: View { thinnest, ..self.camera.view() },
            back: match (self.is_at_start(), self.over()) {
                (true, _) => theme::GROUND.rgba(),
                (_, Over::Page) => theme::PAGE.rgba(),
                _ => theme::BOARD.rgba(),
            },
            grid: self.grid().filter(|_| space.is_none()),
            space: space.map(|s| s.0),
            parts,
            moved: self.moving.as_ref().map_or(pt(0, 0), Moving::offset),
            quads: &self.ui.quads,
            patches: std::mem::take(&mut self.ui.letters.patches),
        };
        let blurred = stage.draw(output, frame);
        blurred
            || goes_on
            || self.camera.moving()
            || self.followed.as_ref().is_some_and(|f| f.is_moving())
            || self.ui.moving
            || self.ui.letters.is_full()
            || self.loading.is_some()
            || self.is_bringing()
            || self.loading_other.as_ref().is_some_and(|l| l.then.is_some())
    }

    /// When something on screen will change on its own, in seconds from now.
    pub fn next_change(&self) -> Option<f64> {
        let notice = self.notice.as_ref().map(|n| (n.until - self.now).max(0.0));
        let own = self.time_to_look().into_iter().chain(self.time_to_refine());
        let own = own.chain(self.time_to_keep_scripts()).chain(self.time_to_count());
        let own = own.chain(self.time_to_keep_work()).chain(self.time_to_lay());
        let own = own.chain(self.time_to_make()).chain(self.time_to_compare());
        let own = own.chain(self.time_to_film()).chain(self.time_to_analyze());
        let own = own.chain(self.time_to_read_packs());
        notice.into_iter().chain(own).chain(self.time_to_follow()).reduce(f64::min)
    }
}

/// Distance between grid points in nanometres: 1, 2 or 5 times a power of ten, not too dense.
fn grid_step(unit: Unit, scale: f64, k: f64) -> f64 {
    let base = if unit == Unit::Millimetre { 1e6 } else { 25_400.0 };
    let least = 16.0 * k / scale / base;
    let power = 10f64.powf(least.log10().floor());
    let times = [1.0, 2.0, 5.0, 10.0].into_iter().find(|t| t * power >= least).unwrap_or(10.0);
    times * power * base
}

/// The ends of pins lie on 1.27 mm, so nothing finer is needed.
fn page_grid_step(scale: f64, k: f64) -> f64 {
    let least = 16.0 * k / scale / PAGE_GRID;
    PAGE_GRID * least.max(1.0).log2().ceil().exp2()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_steps_are_round_and_far_enough_apart() {
        for i in 0..60 {
            let scale = 1e-7 * 1.2f64.powi(i);
            let step = grid_step(Unit::Millimetre, scale, 1.0);
            assert!(step * scale >= 15.99 && step * scale <= 41.0, "{step} {scale}");
        }
        assert!((grid_step(Unit::Millimetre, 2e-5, 1.0) - 1e6).abs() < 1.0);
    }
}
