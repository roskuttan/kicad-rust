//! Gives every pad and via of a board teardrops of some kind, and its project some at the ends of
//! tracks, to have more to compare with KiCad.
//!
//! `cargo run --release -p ecad-teardrop --example everywhere -- SEED BOARD...` changes the boards.

use ecad_board::{Board, Layer};
use ecad_rules::TeardropStyle;
use serde_json::{Value, json};
use std::error::Error;
use std::path::Path;

/// Numbers that look random, but are the same in each run.
struct Dice(u64);

impl Dice {
    fn next(&mut self, sides: u64) -> u64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % sides
    }

    fn pick<T: Copy>(&mut self, all: &[T]) -> T {
        all[self.next(all.len() as u64) as usize]
    }

    fn style(&mut self) -> TeardropStyle {
        TeardropStyle {
            enabled: true,
            max_length: self.pick(&[0, 300_000, 1_000_000, 1_000_000, 3_000_000]),
            max_width: self.pick(&[0, 500_000, 2_000_000, 2_000_000]),
            length_ratio: self.pick(&[0.2, 0.5, 0.5, 0.9, 1.0]),
            width_ratio: self.pick(&[0.5, 0.8, 1.0, 1.0]),
            track_ratio: self.pick(&[0.5, 0.9, 1.0]),
            curved: self.next(2) == 0,
            two_tracks: self.next(4) > 0,
            in_zones: self.next(2) == 0,
        }
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args().skip(1);
    let seed: u64 = args.next().ok_or("no seed")?.parse()?;
    for (file, i) in args.zip(0..) {
        change(Path::new(&file), &mut Dice(seed * 1_000_003 + i)).map_err(|e| format!("{file}: {e}"))?;
    }
    Ok(())
}

fn change(file: &Path, dice: &mut Dice) -> Result<(), Box<dyn Error>> {
    let mut board = Board::open(file)?;
    let old: Vec<_> = board.zones.iter().filter(|z| z.teardrop.is_some()).map(|z| z.node).collect();
    let holes = board.footprints.iter().flat_map(|f| &f.pads).map(|p| p.node);
    let holes: Vec<_> = holes.chain(board.vias.iter().map(|v| v.node)).collect();
    let is_outside = |l: Layer| l == Layer::F_CU || l == Layer::B_CU;
    let tracks = board.tracks.iter().filter(|t| is_outside(t.layer) && !t.mask_opening);
    let tracks: Vec<_> = tracks.map(|t| (t.node, t.layer)).filter(|_| dice.next(10) == 0).collect();
    board.edit("", |edit| {
        if !old.is_empty() {
            edit.delete(&old)?;
        }
        for hole in holes {
            let style = dice.style();
            edit.change(hole, |doc| {
                doc.remove_where(hole, |doc, n| doc.head(n) == Some("teardrops"));
                let new = doc.new_from_text(&style.text())?;
                doc.append(hole, new);
                Ok::<_, ecad_board::EditError>(())
            })??;
        }
        for (track, layer) in tracks {
            let mask = if layer == Layer::F_CU { "F.Mask" } else { "B.Mask" };
            let margin = dice.pick(&["0.05", "0", "0.2", "-0.02"]);
            edit.change(track, |doc| {
                doc.remove_where(track, |doc, n| doc.head(n) == Some("layer"));
                for text in [format!("(layers \"{}\" \"{mask}\")", layer.name()), format!("(solder_mask_margin {margin})")] {
                    let new = doc.new_from_text(&text)?;
                    doc.append(track, new);
                }
                Ok::<_, ecad_board::EditError>(())
            })??;
        }
        Ok(())
    })?;
    let text = board.doc.write(Default::default());
    std::fs::write(file, text.replace("(legacy_teardrops yes)", "(legacy_teardrops no)"))?;

    let project = file.with_extension("kicad_pro");
    let mut json: Value = match std::fs::read(&project) {
        Ok(text) => serde_json::from_slice(&text)?,
        Err(_) => json!({ "meta": { "filename": project.file_name().and_then(|n| n.to_str()), "version": 3 } }),
    };
    let mut entry = |name: &str| {
        let s = dice.style();
        let mm = |size: i32| f64::from(size) / 1e6;
        json!({
            "td_allow_use_two_tracks": s.two_tracks,
            "td_curve_segcount": u8::from(s.curved),
            "td_enabled": name == "td_track_end",
            "td_height_ratio": s.width_ratio,
            "td_length_ratio": s.length_ratio,
            "td_maxheight": mm(s.max_width),
            "td_maxlen": mm(s.max_length),
            "td_on_pad_in_zone": s.in_zones,
            "td_target_name": name,
            "td_width_to_size_filter_ratio": s.track_ratio
        })
    };
    let entries = ["td_round_shape", "td_rect_shape", "td_track_end"].map(&mut entry);
    if !json["board"]["design_settings"].is_object() {
        json["board"]["design_settings"] = json!({ "meta": { "version": 2 } });
    }
    let design = &mut json["board"]["design_settings"];
    design["teardrop_parameters"] = json!(entries);
    design["teardrop_options"] = json!([{}]);
    std::fs::write(project, serde_json::to_string_pretty(&json)?)?;
    Ok(())
}
