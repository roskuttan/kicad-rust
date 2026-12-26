//! Letters and icons for the interface: shaping, drawing into one shared picture, and measuring.

use crate::icons::Icon;
use cosmic_text::{
    Attrs, Buffer, CacheKey, Family, FeatureTag, FontFeatures, FontSystem, LayoutGlyph, Metrics,
    Shaping, SwashCache, Weight, fontdb,
};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

pub const ATLAS: u32 = 2048;
/// Laid out texts that are kept from one frame to the next.
const KEPT_RUNS: usize = 8192;

const FONTS: [&[u8]; 5] = [
    include_bytes!("../fonts/DINish-Regular.ttf"),
    include_bytes!("../fonts/DINish-Medium.ttf"),
    include_bytes!("../fonts/DINish-SemiBold.ttf"),
    include_bytes!("../fonts/JetBrainsMono-Regular.ttf"),
    // For letters that DINish lacks.
    include_bytes!("../fonts/Inter-Regular.otf"),
];

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Boldness {
    Regular,
    Medium,
    Semibold,
    /// Letters of equal width, for scripts.
    Code,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Font {
    /// In pixels.
    pub size: f32,
    pub boldness: Boldness,
}

/// One line of text ready to be placed.
pub struct Run {
    glyphs: Vec<LayoutGlyph>,
    pub width: f32,
}

impl Run {
    /// Where the letter that starts at byte `at` begins.
    pub fn offset(&self, at: usize) -> f32 {
        self.glyphs.iter().find(|g| g.start >= at).map_or(self.width, |g| g.x)
    }
}

/// A picture of a letter or icon in the shared picture.
#[derive(Clone, Copy, Debug)]
pub struct Cell {
    /// Position from the letter's origin.
    pub offset: [f32; 2],
    pub at: [u32; 2],
    pub size: [u32; 2],
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Key {
    Letter(CacheKey),
    Icon(Icon, u32),
}

/// New pixels for the shared picture.
pub struct Patch {
    pub at: [u32; 2],
    pub size: [u32; 2],
    pub pixels: Vec<u8>,
}

pub struct Letters {
    system: FontSystem,
    swash: SwashCache,
    /// The computer's own fonts, for letters ours lack. Finding them takes a while.
    others: Option<Receiver<fontdb::Database>>,
    runs: HashMap<(String, u32, Boldness), Arc<Run>>,
    cells: HashMap<Key, Option<Cell>>,
    /// Next free place on the current shelf, and the shelf's height.
    pen: [u32; 2],
    shelf: u32,
    full: bool,
    pub patches: Vec<Patch>,
}

impl Letters {
    /// `wake` is called when more fonts have been found.
    pub fn new(wake: impl Fn() + Send + 'static) -> Letters {
        let mut db = fontdb::Database::new();
        load_ours(&mut db);
        let (send, others) = channel();
        std::thread::spawn(move || {
            let mut db = fontdb::Database::new();
            load_ours(&mut db);
            db.load_system_fonts();
            if send.send(db).is_ok() {
                wake();
            }
        });
        Letters {
            system: FontSystem::new_with_locale_and_db("en-US".to_owned(), db),
            swash: SwashCache::new(),
            others: Some(others),
            runs: HashMap::new(),
            cells: HashMap::new(),
            pen: [0, 0],
            shelf: 0,
            full: false,
            patches: Vec::new(),
        }
    }

    /// Call before each frame. Gives `true` if letters drawn earlier are gone.
    pub fn begin(&mut self) {
        if let Some(others) = &self.others {
            match others.try_recv() {
                Ok(db) => {
                    self.system = FontSystem::new_with_locale_and_db("en-US".to_owned(), db);
                    self.swash = SwashCache::new();
                    self.runs.clear();
                    self.full = true;
                    self.others = None;
                }
                Err(TryRecvError::Disconnected) => self.others = None,
                Err(TryRecvError::Empty) => {}
            }
        }
        if self.runs.len() > KEPT_RUNS {
            self.runs.clear();
        }
        if self.full {
            self.cells.clear();
            self.pen = [0, 0];
            self.shelf = 0;
            self.full = false;
        }
    }

    /// Whether the shared picture ran out of room, so that this frame lacks some letters.
    pub fn is_full(&self) -> bool {
        self.full
    }

    pub fn run(&mut self, text: &str, font: Font) -> Arc<Run> {
        // In a tiny window a drawing can shrink to nothing, but letters need a size.
        let font = Font { size: font.size.max(1.0), ..font };
        let key = (text.to_owned(), font.size.to_bits(), font.boldness);
        if let Some(run) = self.runs.get(&key) {
            return run.clone();
        }
        let weight = match font.boldness {
            Boldness::Regular | Boldness::Code => Weight::NORMAL,
            Boldness::Medium => Weight::MEDIUM,
            Boldness::Semibold => Weight::SEMIBOLD,
        };
        // Digits of equal width, so that running coordinates do not wobble.
        let mut features = FontFeatures::new();
        features.enable(FeatureTag::new(b"tnum"));
        let mut family = "DINish";
        if font.boldness == Boldness::Code {
            // Signs stay as they are typed, `!=` too.
            features.disable(FeatureTag::new(b"calt"));
            family = "JetBrains Mono";
        }
        let attrs =
            Attrs::new().family(Family::Name(family)).weight(weight).font_features(features);
        let mut buffer = Buffer::new(&mut self.system, Metrics::new(font.size, font.size * 1.4));
        buffer.set_size(None, None);
        let line: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
        buffer.set_text(&line, &attrs, Shaping::Advanced, None);
        buffer.shape_until_scroll(&mut self.system, false);
        let run = match buffer.layout_runs().next() {
            Some(r) => Run { glyphs: r.glyphs.to_vec(), width: r.line_w },
            None => Run { glyphs: Vec::new(), width: 0.0 },
        };
        let run = Arc::new(run);
        self.runs.insert(key, run.clone());
        run
    }

    /// Calls `draw` with the place on screen and the picture of each letter of `run`.
    pub fn place(
        &mut self,
        run: &Run,
        x: f32,
        baseline: f32,
        mut draw: impl FnMut([f32; 2], Cell),
    ) {
        for g in &run.glyphs {
            let p = g.physical((x, baseline.round()), 1.0);
            if let Some(cell) = self.letter(p.cache_key) {
                draw([p.x as f32 + cell.offset[0], p.y as f32 + cell.offset[1]], cell);
            }
        }
    }

    fn letter(&mut self, key: CacheKey) -> Option<Cell> {
        if let Some(cell) = self.cells.get(&Key::Letter(key)) {
            return *cell;
        }
        let cell = self.swash.get_image_uncached(&mut self.system, key).and_then(|image| {
            let p = image.placement;
            let pixels = match image.content {
                cosmic_text::SwashContent::Mask => image.data,
                // Coloured letters are drawn in one colour like all others.
                _ => image.data.chunks_exact(4).map(|c| c[3]).collect(),
            };
            self.store([p.left as f32, -p.top as f32], [p.width, p.height], pixels)
        });
        self.cells.insert(Key::Letter(key), cell);
        cell
    }

    pub fn icon(&mut self, icon: Icon, size: u32) -> Option<Cell> {
        let key = Key::Icon(icon, size);
        if let Some(cell) = self.cells.get(&key) {
            return *cell;
        }
        let cell = self.store([0.0, 0.0], [size, size], icon.pixels(size));
        self.cells.insert(key, cell);
        cell
    }

    fn store(&mut self, offset: [f32; 2], size: [u32; 2], pixels: Vec<u8>) -> Option<Cell> {
        if size[0] == 0 || size[1] == 0 || size[0] >= ATLAS || size[1] >= ATLAS {
            return None;
        }
        if self.pen[0] + size[0] + 1 > ATLAS {
            self.pen = [0, self.pen[1] + self.shelf];
            self.shelf = 0;
        }
        if self.pen[1] + size[1] + 1 > ATLAS {
            self.full = true;
            return None;
        }
        let at = self.pen;
        self.pen[0] += size[0] + 1;
        self.shelf = self.shelf.max(size[1] + 1);
        self.patches.push(Patch { at, size, pixels });
        Some(Cell { offset, at, size })
    }
}

fn load_ours(db: &mut fontdb::Database) {
    for font in FONTS {
        db.load_font_data(font.to_vec());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FONT: Font = Font { size: 13.0, boldness: Boldness::Regular };

    #[test]
    fn digits_are_equally_wide() {
        let mut l = Letters::new(|| {});
        let width = l.run("000.000", FONT).width;
        assert!(width > 20.0);
        assert_eq!(l.run("111.111", FONT).width, width);
    }

    #[test]
    fn a_letter_is_drawn_once() {
        let mut l = Letters::new(|| {});
        let run = l.run("oo o", FONT);
        let mut places = Vec::new();
        l.place(&run, 10.0, 20.0, |at, _| places.push(at));
        assert_eq!(places.len(), 3);
        let drawn = l.patches.len();
        l.place(&run, 10.0, 20.0, |_, _| {});
        assert_eq!(l.patches.len(), drawn);
    }

    #[test]
    fn a_full_picture_starts_over() {
        let mut l = Letters::new(|| {});
        for size in 1000..1010 {
            l.icon(Icon::Eye, size);
        }
        assert!(l.is_full());
        l.begin();
        assert!(l.icon(Icon::Eye, 1000).is_some());
    }
}
