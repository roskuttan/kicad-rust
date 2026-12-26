//! How teardrops look: copper that widens the end of a track towards a pad, a via or a wider track.

use crate::settings::nm;
use ecad_geom::{Nm, format_mm, parse_mm};
use ecad_sexpr::{Doc, NodeId};
use serde_json::Value;

/// The teardrops at one pad or via, or at all things of a kind.
#[derive(Clone, PartialEq, Debug)]
pub struct TeardropStyle {
    pub enabled: bool,
    /// 0 for no limit.
    pub max_length: Nm,
    /// 0 for no limit.
    pub max_width: Nm,
    /// The length as a part of the size of what the track leads to.
    pub length_ratio: f64,
    /// The same for the width at the wide end.
    pub width_ratio: f64,
    /// Tracks that are wider than this part of it get none.
    pub track_ratio: f64,
    pub curved: bool,
    /// Goes on along the next piece of track if the first one is too short.
    pub two_tracks: bool,
    /// Also where a zone joins the pad and the track.
    pub in_zones: bool,
}

impl Default for TeardropStyle {
    fn default() -> TeardropStyle {
        TeardropStyle {
            enabled: false,
            max_length: 1_000_000,
            max_width: 2_000_000,
            length_ratio: 0.5,
            width_ratio: 1.0,
            track_ratio: 0.9,
            curved: false,
            two_tracks: true,
            in_zones: false,
        }
    }
}

impl TeardropStyle {
    /// What the file says about a pad or via. `None` if it says nothing, so that there are none.
    pub fn of(doc: &Doc, item: NodeId) -> Option<TeardropStyle> {
        let node = doc.find(item, "teardrops")?;
        let word = |name| doc.find(node, name).map(|n| doc.arg(n, 0).map(|a| doc.text(a).into_owned()));
        let flag = |name, bare| word(name).map(|w| w.map_or(bare, |w| w == "yes" || w == "true"));
        let number = |name| word(name).flatten().and_then(|w| w.parse::<f64>().ok());
        let size = |name| word(name).flatten().and_then(|w| parse_mm(&w));
        let d = TeardropStyle::default();
        Some(TeardropStyle {
            enabled: flag("enabled", true).unwrap_or(false),
            max_length: size("max_length").unwrap_or(d.max_length),
            max_width: size("max_width").unwrap_or(d.max_width),
            length_ratio: number("best_length_ratio").unwrap_or(d.length_ratio),
            width_ratio: number("best_width_ratio").unwrap_or(d.width_ratio),
            track_ratio: number("filter_ratio").unwrap_or(d.track_ratio),
            curved: flag("curved_edges", true).unwrap_or(number("curve_points").is_some_and(|n| n > 0.0)),
            two_tracks: flag("allow_two_segments", true).unwrap_or(false),
            in_zones: !flag("prefer_zone_connections", false).unwrap_or(false),
        })
    }

    /// As it is written in a board file of today.
    pub fn text(&self) -> String {
        let flag = |on| if on { "yes" } else { "no" };
        format!(
            "(teardrops (best_length_ratio {}) (max_length {}) (best_width_ratio {}) (max_width {}) \
             (curved_edges {}) (filter_ratio {}) (enabled {}) (allow_two_segments {}) \
             (prefer_zone_connections {}))",
            self.length_ratio,
            format_mm(self.max_length),
            self.width_ratio,
            format_mm(self.max_width),
            flag(self.curved),
            self.track_ratio,
            flag(self.enabled),
            flag(self.two_tracks),
            flag(!self.in_zones),
        )
    }

    fn take(&mut self, json: &Value) {
        let flag = |to: &mut bool, key: &str| *to = json[key].as_bool().unwrap_or(*to);
        let size = |to: &mut Nm, key: &str| *to = json[key].as_f64().map_or(*to, nm);
        let ratio = |to: &mut f64, key: &str| *to = json[key].as_f64().unwrap_or(*to);
        flag(&mut self.enabled, "td_enabled");
        size(&mut self.max_length, "td_maxlen");
        size(&mut self.max_width, "td_maxheight");
        ratio(&mut self.length_ratio, "td_length_ratio");
        ratio(&mut self.width_ratio, "td_height_ratio");
        ratio(&mut self.track_ratio, "td_width_to_size_filter_ratio");
        self.take_shared(json);
    }

    /// What older projects set for all kinds at once.
    fn take_shared(&mut self, json: &Value) {
        self.curved |= json["td_curve_segcount"].as_f64().is_some_and(|n| n > 0.0);
        self.two_tracks = json["td_allow_use_two_tracks"].as_bool().unwrap_or(self.two_tracks);
        self.in_zones = json["td_on_pad_in_zone"].as_bool().unwrap_or(self.in_zones);
    }
}

/// What a project says about teardrops.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Teardrops {
    /// For whoever gives new ones to round pads and vias. Each pad and via has its own.
    pub round: TeardropStyle,
    /// The same for other pads.
    pub rect: TeardropStyle,
    /// Where a track goes on as a wider one. These hold for the whole board.
    pub track_ends: TeardropStyle,
}

impl Teardrops {
    /// Takes over what `board.design_settings` of a project says.
    pub(crate) fn take(&mut self, design: &Value) {
        for entry in design["teardrop_options"].as_array().into_iter().flatten() {
            let all = [&mut self.round, &mut self.rect, &mut self.track_ends];
            all.into_iter().for_each(|s| s.take_shared(entry));
        }
        for entry in design["teardrop_parameters"].as_array().into_iter().flatten() {
            match entry["td_target_name"].as_str() {
                Some("td_round_shape") => self.round.take(entry),
                Some("td_rect_shape") => self.rect.take(entry),
                Some("td_track_end") => self.track_ends.take(entry),
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_style_survives_the_file() {
        let style = TeardropStyle { enabled: true, curved: true, max_width: 1_250_000, width_ratio: 0.85, ..Default::default() };
        let mut doc = Doc::parse(format!("(via {})", style.text())).unwrap();
        assert_eq!(TeardropStyle::of(&doc, doc.root()), Some(style));
        // What is left out does not have the values that it has for new pads.
        doc = Doc::parse("(via (teardrops (enabled) (curve_points 5)))").unwrap();
        let bare = TeardropStyle { enabled: true, curved: true, two_tracks: false, in_zones: true, ..Default::default() };
        assert_eq!(TeardropStyle::of(&doc, doc.root()), Some(bare));
        assert_eq!(TeardropStyle::of(&doc, doc.arg(doc.root(), 0).unwrap()), None);
    }

    #[test]
    fn a_project_tells_about_track_ends() {
        let json = serde_json::json!({
            "teardrop_options": [{ "td_allow_use_two_tracks": false, "td_curve_segcount": 5 }],
            "teardrop_parameters": [
                { "td_target_name": "td_track_end", "td_enabled": true, "td_maxlen": 1.5, "td_length_ratio": 0.7 },
                { "td_target_name": "td_new_shape", "td_maxlen": 9.0 }
            ]
        });
        let mut all = Teardrops::default();
        all.take(&json);
        let ends = &all.track_ends;
        assert!(ends.enabled && ends.curved && !ends.two_tracks);
        assert_eq!((ends.max_length, ends.length_ratio, ends.max_width), (1_500_000, 0.7, 2_000_000));
        assert!(!all.round.enabled && all.round.curved);
    }
}
