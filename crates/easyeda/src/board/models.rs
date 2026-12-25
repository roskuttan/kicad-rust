//! Bodies for the 3D view. The models themselves are only on EasyEDA's servers, but the file has
//! their outlines and names, and those say how high they are.

use super::Converter;
use super::layers::number;
use crate::path::{Path, area};
use crate::record::Record;
use ecad_geom::pt;
use ecad_import::board::{Footprint, Model};
use ecad_import::models::Body;
use ecad_poly::PolySet;
use serde_json::Value;

/// Of parts whose name does not say it, in millimetres.
pub const HEIGHT: f64 = 1.0;

/// How thick the feet of parts are.
const FEET: f64 = 0.2;

const BLACK: [f64; 3] = [0.18, 0.18, 0.19];
const METAL: [f64; 3] = [0.78, 0.78, 0.76];

/// The height in the name of a model, such as `SOT-23_L2.9-W1.6-H1.1-P0.95`.
pub fn height(title: &str) -> Option<f64> {
    let upper = title.to_ascii_uppercase();
    let parts = upper.split(['-', '_', ' ']);
    let value = |p: &str| p.strip_prefix('H')?.trim_end_matches("MM").parse::<f64>().ok();
    parts.filter_map(value).find(|h| (0.05..200.0).contains(h))
}

/// A body on its feet. Without a body, all of it is one.
pub fn solids(body: PolySet, mut feet: PolySet, bottom: f64, top: f64) -> Vec<Body> {
    if body.is_empty() {
        return Body::prism(&feet, bottom, top, BLACK).into_iter().collect();
    }
    feet.subtract(&body);
    let foot = (bottom + FEET).min(top);
    let feet = Body::prism(&feet, bottom, foot, METAL);
    Body::prism(&body, bottom, top, BLACK).into_iter().chain(feet).collect()
}

/// A model that stands where it was made.
pub fn standing(file: String) -> Model {
    Model { file, offset: [0.0; 3], rotate: [0.0; 3], scale: [1.0; 3], opacity: 1.0 }
}

impl<'a> Converter<'a> {
    /// The outline of a model. Says whether a line is one.
    pub fn model(&mut self, line: &str, f: &mut Footprint, lines: &[&'a str]) -> bool {
        let json = line.split_once('~').map_or("", |(_, j)| j);
        let Ok(node) = serde_json::from_str::<Value>(json) else { return false };
        if node["layerid"].as_str() != Some("19") || node["attrs"]["c_etype"] != "outline3D" {
            return false;
        }
        let title = node["attrs"]["title"].as_str().unwrap_or("").trim();
        let to_part = |mut a: PolySet| {
            a.map(|p| {
                let p = f.local(p);
                if f.back { pt(p.x, -p.y) } else { p }
            });
            a
        };
        let points = node["childNodes"].as_array().into_iter().flatten();
        let rings = points.filter_map(|n| n["attrs"]["points"].as_str());
        let rings = rings.flat_map(|p| Path::read(p).outlines(self.origin));
        let mut whole = PolySet::new();
        rings.for_each(|c| whole.append(area([c.flat(5_000.0)])));
        whole.simplify();
        // Other layers tell the body from its feet.
        let on_layer = |layer: u32| {
            let mut all = PolySet::new();
            for r in lines.iter().map(|l| Record::new(l)) {
                let here = r.kind() == "SOLIDREGION" && r.text(1).parse() == Ok(layer);
                if here && r.text(4) == "solid" {
                    all.append(Path::read(r.text(3)).area(self.origin));
                }
            }
            all.simplify();
            all
        };
        let body = on_layer(number::BODY);
        let above = node["attrs"]["z"].as_str().and_then(crate::record::number).unwrap_or(0.0);
        let bottom = above * 0.254;
        let known = height(title);
        let top = bottom + known.unwrap_or(HEIGHT);
        if !body.is_empty() {
            whole.append(on_layer(number::LEADS));
            whole.simplify();
        }
        let solids = solids(to_part(body), to_part(whole), bottom, top);
        if solids.is_empty() {
            return true;
        }
        self.has_models = true;
        self.guessed |= known.is_none();
        let name = if title.is_empty() { &f.name } else { title };
        let file = self.models.make(name, solids);
        f.models.push(standing(file));
        true
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn heights() {
        let height = super::height;
        assert_eq!(height("SOT-363-6P_L2.0-W1.3-H1.1-LS2.0-P0.65"), Some(1.1));
        assert_eq!((height("HDR-TH_5P"), height("CAP_H5.4mm")), (None, Some(5.4)));
    }
}
