//! Pictures on schematics, boards and page frames.

use crate::embedded::base64;
use ecad_geom::{Pt, Vec2, round};
use ecad_sexpr::{Doc, NodeId};
use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex, OnceLock};

/// Without a resolution in the file.
const PER_INCH: i32 = 300;

/// A picture file. It is unpacked when its pixels are needed for the first time.
pub struct Picture {
    file: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// Pixels per inch.
    pub per_inch: i32,
    /// The same as KiCad worked it out until June 2026, without the fraction of pixels per
    /// centimetre.
    old_per_inch: i32,
    pixels: OnceLock<Vec<u8>>,
}

impl fmt::Debug for Picture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Picture({} x {}, {} per inch)", self.width, self.height, self.per_inch)
    }
}

impl PartialEq for Picture {
    fn eq(&self, other: &Picture) -> bool {
        let is_same = || !self.file.is_empty() || self.pixels == other.pixels;
        self.file == other.file && self.per_inch == other.per_inch && is_same()
    }
}

impl Picture {
    /// Reads size and resolution. `None` if this is not a picture in a format we know.
    pub fn parse(file: Vec<u8>) -> Option<Picture> {
        let reader =
            image::ImageReader::new(std::io::Cursor::new(&file)).with_guessed_format().ok()?;
        let (width, height) = reader.into_dimensions().ok()?;
        if width == 0 || height == 0 {
            return None;
        }
        let (per_inch, old_per_inch) = match density(&file) {
            Some(Density::Inch(n)) if n > 1.0 => (round(n), n as i32),
            Some(Density::Centimetre(n)) if n > 1.0 => {
                let old = if n >= 2.0 { round(n.trunc() * 2.54) } else { PER_INCH };
                (round(n * 2.54), old)
            }
            _ => (PER_INCH, PER_INCH),
        };
        let pixels = OnceLock::new();
        Some(Picture { file, width, height, per_inch, old_per_inch, pixels })
    }

    /// One that never was a file: red green blue alpha, row by row from the top.
    pub fn of_pixels(width: u32, height: u32, pixels: Vec<u8>) -> Picture {
        let is_whole = pixels.len() == width as usize * height as usize * 4;
        let pixels = OnceLock::from(if is_whole { pixels } else { Vec::new() });
        let (per_inch, old_per_inch) = (PER_INCH, PER_INCH);
        Picture { file: Vec::new(), width, height, per_inch, old_per_inch, pixels }
    }

    /// Row by row from the top, red green blue alpha. Empty if the file is damaged.
    pub fn pixels(&self) -> &[u8] {
        self.pixels.get_or_init(|| {
            let all = image::load_from_memory(&self.file).map(|p| p.into_rgba8());
            all.ok()
                .filter(|p| p.dimensions() == (self.width, self.height))
                .map_or(Vec::new(), |p| p.into_raw())
        })
    }

    /// The file it came from, such as a PNG.
    pub fn file(&self) -> &[u8] {
        &self.file
    }

    /// In nanometres, at `scale`.
    pub fn size(&self, scale: f64) -> Vec2 {
        let pixel = 25.4e6 / self.per_inch as f64 * scale;
        Vec2::new(self.width as f64 * pixel, self.height as f64 * pixel)
    }

    /// Reads `(data ...)` inside `n`.
    pub(crate) fn read(doc: &Doc, n: NodeId) -> Option<Picture> {
        let mut text = Vec::new();
        for part in doc.args(doc.find(n, "data")?) {
            text.extend(doc.text(part).bytes());
        }
        Picture::parse(base64(&text))
    }

    /// Early page frames have the bytes in base 16, and no resolution.
    pub(crate) fn read_old(doc: &Doc, n: NodeId) -> Option<Picture> {
        let mut file = Vec::new();
        for line in doc.find_all(n, "data") {
            for part in doc.args(line) {
                let text = doc.text(part);
                file.extend(text.split_whitespace().filter_map(|b| u8::from_str_radix(b, 16).ok()));
            }
        }
        Some(Picture { per_inch: PER_INCH, ..Picture::parse(file)? })
    }
}

#[derive(Debug, PartialEq)]
enum Density {
    Inch(f64),
    Centimetre(f64),
}

/// Pixels per length, across.
fn density(file: &[u8]) -> Option<Density> {
    let four = |at: usize| {
        let b = file.get(at..at + 4)?;
        Some([b[0], b[1], b[2], b[3]])
    };
    if file.starts_with(b"\x89PNG\r\n\x1a\n") {
        let mut at = 8;
        loop {
            let length = u32::from_be_bytes(four(at)?) as usize;
            match &four(at + 4)? {
                b"pHYs" => {
                    let n = u32::from_be_bytes(four(at + 8)?) as f64;
                    let metres = *file.get(at + 16)? == 1;
                    return Some(if metres {
                        Density::Centimetre(n / 100.0)
                    } else {
                        Density::Inch(n)
                    });
                }
                b"IDAT" => return None,
                _ => at = at.checked_add(length)?.checked_add(12)?,
            }
        }
    }
    if file.starts_with(b"\xff\xd8\xff\xe0") && file.get(6..11)? == b"JFIF\0" {
        let n = u16::from_be_bytes([*file.get(14)?, *file.get(15)?]) as f64;
        return match file.get(13)? {
            1 => Some(Density::Inch(n)),
            2 => Some(Density::Centimetre(n)),
            _ => None,
        };
    }
    if file.starts_with(b"BM") {
        return Some(Density::Centimetre((i32::from_le_bytes(four(38)?) / 100) as f64));
    }
    None
}

/// A picture in its place.
#[derive(Debug, Clone)]
pub struct Image {
    pub node: NodeId,
    /// The middle.
    pub at: Pt,
    /// Degrees, counter-clockwise.
    pub angle: f64,
    /// 1 hides what is below.
    pub opacity: f32,
    pub scale: f64,
    pub picture: Arc<Picture>,
}

impl Image {
    /// In nanometres, before it is turned.
    pub fn size(&self) -> Vec2 {
        self.picture.size(self.scale)
    }
}

/// By the node with the data and its length. `None` if it cannot be read.
type Known = HashMap<(NodeId, usize), Option<Arc<Picture>>>;

/// Keeps pictures between readings of a file.
#[derive(Debug, Default)]
pub struct Pictures(Mutex<Known>);

impl Clone for Pictures {
    fn clone(&self) -> Pictures {
        Pictures(Mutex::new(self.0.lock().map(|m| m.clone()).unwrap_or_default()))
    }
}

/// Files up to this version of schematics take 300 pixels per inch for all pictures.
const ALL_300: u32 = 20230121;
/// Files before this one were made with [`Picture::old_per_inch`].
const EXACT: u32 = 20260623;

impl Pictures {
    /// Reads `(image ...)`. `None` if there is no picture in it that we can show.
    pub fn image(&self, doc: &Doc, n: NodeId, version: u32, on_board: bool) -> Option<Image> {
        let data = doc.find(n, "data")?;
        let length = doc.args(data).map(|a| doc.raw(a).len()).sum();
        let picture = {
            let mut known = self.0.lock().ok()?;
            let new = || Picture::read(doc, n).map(Arc::new);
            known.entry((data, length)).or_insert_with(new).clone()?
        };
        let value = |name, i| doc.raw(doc.arg(doc.find(n, name)?, i)?).parse::<f64>().ok();
        let mut scale = value("scale", 0).filter(|s| s.is_normal()).unwrap_or(1.0);
        if version <= ALL_300 && !on_board {
            scale *= picture.per_inch as f64 / 300.0;
        } else if version < EXACT && picture.old_per_inch > 0 {
            scale *= picture.per_inch as f64 / picture.old_per_inch as f64;
        }
        Some(Image {
            node: n,
            at: Vec2::new(value("at", 0)? * 1e6, value("at", 1)? * 1e6).round(),
            angle: value("rotate", 0).unwrap_or(0.0),
            opacity: value("opacity", 0).unwrap_or(1.0).clamp(0.0, 1.0) as f32,
            scale,
            picture,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One red pixel, with 3780 pixels per metre.
    const DOT: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAACXBIWXMAAA7EAAAOxAGVKw4bAAAADUlEQVR4nGP4z8DwHwAFAAH/iZk9HQAAAABJRU5ErkJggg==";

    #[test]
    fn pictures_are_read_once_and_scaled() {
        let text = format!("(x (image (at 1 2) (scale 2) (data \"{DOT}\")))");
        let doc = Doc::parse(&text).unwrap();
        let n = doc.find(doc.root(), "image").unwrap();
        let all = Pictures::default();
        let new = all.image(&doc, n, EXACT, false).unwrap();
        assert_eq!((new.picture.width, new.picture.per_inch, new.scale), (1, 96, 2.0));
        assert_eq!(new.picture.pixels(), [255, 0, 0, 255]);
        let old = all.image(&doc, n, EXACT - 1, true).unwrap();
        assert_eq!(old.scale, 2.0 * 96.0 / 94.0);
        assert!(Arc::ptr_eq(&new.picture, &old.picture));
        let oldest = all.image(&doc, n, ALL_300, false).unwrap();
        assert_eq!(oldest.scale, 2.0 * 96.0 / 300.0);
    }

    #[test]
    fn pictures_can_be_made_of_pixels() {
        let red = Picture::of_pixels(1, 2, vec![255, 0, 0, 255, 0, 0, 0, 0]);
        assert_eq!(red.pixels().len(), 8);
        assert!(red != Picture::of_pixels(1, 2, vec![0; 8]));
        assert!(Picture::of_pixels(2, 2, vec![0; 8]).pixels().is_empty());
    }

    #[test]
    fn damaged_pictures_are_left_out() {
        assert!(Picture::parse(b"no picture".to_vec()).is_none());
        assert!(Picture::parse(b"\x89PNG\r\n\x1a\n".to_vec()).is_none());
    }
}
