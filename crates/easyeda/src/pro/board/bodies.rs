//! Bodies for the 3D view. The models themselves are only on EasyEDA's servers, but footprints
//! have their outlines, and what parts say has their height.

use super::super::archive::Document;
use super::super::shape::{self, MIL};
use super::Converter;
use super::layers::number;
use crate::board::models::{HEIGHT, solids, standing};
use ecad_import::board::Footprint;
use ecad_poly::PolySet;

/// The height of a model in micrometres, by its name and its size in mil. Zero if they do not
/// say it.
pub fn height(title: &str, size: &str) -> i64 {
    let given = size.split(',').nth(2).and_then(|v| v.trim().parse::<f64>().ok());
    let given = given.map(|v| v * 0.0254).filter(|h| (0.05..200.0).contains(h));
    let mm = given.or_else(|| crate::board::models::height(title));
    mm.map_or(0, |h| (h * 1000.0).round() as i64)
}

impl Converter<'_> {
    pub fn body(&mut self, doc: &Document, height: i64, f: &mut Footprint) {
        let on = |layers: &[i64]| {
            let mut all = PolySet::new();
            let rows = doc.rows.iter().filter(|r| matches!(r.kind.as_str(), "POLY" | "FILL"));
            for r in rows.filter(|r| r.count("layerId").is_some_and(|l| layers.contains(&l))) {
                all.append(shape::path(r.get("path"), MIL).area(self.origin));
            }
            all.simplify();
            all
        };
        let (body, leads) = (on(&[number::BODY]), on(&[number::LEADS, number::FREE_LEADS]));
        if body.is_empty() {
            return;
        }
        let top = if height > 0 { height as f64 / 1000.0 } else { HEIGHT };
        let solids = solids(body, leads, 0.0, top);
        if !solids.is_empty() {
            self.has_models = true;
            self.guessed |= height <= 0;
            f.models.push(standing(self.models.make(&f.name, solids)));
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn heights() {
        let height = super::height;
        assert_eq!(height("SOT-23_L2.9-W1.6-H1.1-P0.95", "118,94,43.3071,0,0,0,0,0,0"), 1100);
        assert_eq!((height("CAP_H5.4mm", "9,9,0,0,0,0,0,0,0"), height("HDR", "")), (5400, 0));
    }
}
