//! 3D models, which are inside of the file.

use super::{Converter, code};
use crate::allegro::blocks::{Block, Key, Value};
use ecad_import::board::Model;
use ecad_import::{Level, file_name};
use std::io::Read;

/// What the names of properties with a solid begin with.
const SOLID: &str = "STEP3D_";

/// No solid is larger than this.
const LARGEST: u64 = 1 << 30;

/// The solid in a property, which is packed.
fn unpacked(data: &[u8]) -> Option<Vec<u8>> {
    let start =
        data.windows(2).position(|w| w[0] == 0x78 && matches!(w[1], 0x01 | 0x5e | 0x9c | 0xda))?;
    let mut out = Vec::new();
    let unpack = flate2::read::ZlibDecoder::new(&data[start..]);
    unpack.take(LARGEST).read_to_end(&mut out).ok()?;
    out.starts_with(b"ISO-10303-21").then_some(out)
}

/// How many millimetres a unit has.
fn unit(name: &str) -> Option<f64> {
    Some(match name.trim().to_uppercase().as_str() {
        "MM" => 1.0,
        "CM" => 10.0,
        "MICRONS" => 0.001,
        "MILS" => 0.0254,
        "INCH" => 25.4,
        _ => return None,
    })
}

impl Converter<'_> {
    pub fn read_solids(&mut self) {
        for b in &self.file.blocks {
            let Block::Property(name, data) = b else { continue };
            let Some(name) = name.strip_prefix(SOLID) else { continue };
            if let Some(solid) = unpacked(data) {
                self.solids.insert(name.to_uppercase(), solid);
            }
        }
    }

    /// The model of a footprint, if the file has it.
    pub fn model(&mut self, footprint: &str, fields: Key, owner: Key) -> Option<Model> {
        let text = |code| match self.file.field(fields, owner, code) {
            Some(Value::Text(t)) => Some(t.as_str()),
            _ => None,
        };
        let (file, place) = (text(code::MODEL), text(code::MODEL_PLACE));
        let named = file.and_then(|f| f.split(',').next()).map(str::trim).filter(|n| !n.is_empty());
        let solid = self.solids.get(&footprint.trim().to_uppercase()).cloned();
        let Some(solid) = solid else {
            if let Some(name) = named {
                let text = "3D models that are not in the file, but only named in it";
                self.report.item(Level::Lost, text, format!("{name} for {footprint}"));
            }
            return None;
        };
        let name = named.map_or_else(|| format!("{footprint}.step"), str::to_owned);
        let stem = name.rsplit_once('.').map_or(name.as_str(), |n| n.0);
        let file = self.models.add(&format!("{}.step", file_name(stem)), solid);
        let mut model =
            Model { file, offset: [0.0; 3], rotate: [0.0; 3], scale: [1.0; 3], opacity: 1.0 };
        let mut words = place.unwrap_or("").split(',');
        if let Some(mm) = words.next().and_then(unit) {
            let numbers: Vec<f64> = words.map_while(|w| w.trim().parse().ok()).collect();
            if let [x, y, z, a, b, c, ..] = numbers[..] {
                model.offset = [x, y, z].map(|v| v * mm);
                model.rotate = [a, b, c].map(|v| if v == 0.0 { 0.0 } else { -v });
            }
        }
        Some(model)
    }
}
