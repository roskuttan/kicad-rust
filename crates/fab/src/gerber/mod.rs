//! One Gerber file for each layer, which is what board houses make boards from.

mod aperture;
mod attribute;
mod cross;
mod dash;
mod ending;
mod hatch;
mod holes;
mod job;
mod layer;
mod mask;
mod pad;
mod parts;
mod shape;
mod solid;
mod stackup;
mod text;
mod writer;

use std::borrow::Cow;
use crate::{File, Job, copper_number};
use ecad_board::{Board, Layer, LayerSet};
use ecad_geom::{MM, Pt, round};
use ecad_scene::Copper;
pub use holes::{GerberDrillOptions, gerber_drills};
pub use parts::{GerberPlaceOptions, gerber_places};
pub use stackup::between_copper;
use rayon::prelude::*;
use std::fmt::Write;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct GerberOptions {
    /// What becomes 0, 0 in the files.
    pub origin: Pt,
    /// Draws parts that are not to be placed with thin lines on the fabrication layers.
    pub sketch_dnp: bool,
    /// Crosses out parts that are not to be placed on the fabrication layers.
    pub cross_out_dnp: bool,
    /// Leaves out all other layers.
    pub only: Option<LayerSet>,
}

impl GerberOptions {
    /// Only what a board is made from, without layers for documents.
    pub fn to_make() -> GerberOptions {
        use Layer as L;
        let both = [L::F_MASK, L::B_MASK, L::F_PASTE, L::B_PASTE, L::F_SILK, L::B_SILK, L::EDGE];
        let only = Some(LayerSet::ALL_COPPER | LayerSet::of(&both));
        GerberOptions { only, ..GerberOptions::default() }
    }
}

/// What all layers need to know.
struct Shared<'a> {
    board: &'a Board,
    options: GerberOptions,
    copper: Copper,
    /// How far curves may be off when they are turned into straight lines.
    max_error: i32,
}

impl Shared<'_> {
    fn new(board: &Board, options: GerberOptions) -> Shared<'_> {
        let max_error = board.project.max_error.map_or(5000, |e| round(e * MM as f64));
        Shared { board, options, copper: Copper::new(board), max_error }
    }
}

/// The files for all layers the board uses, and the job file that lists them.
pub fn gerbers(job: &Job, options: &GerberOptions) -> Vec<File> {
    let board = job.board;
    let shared = Shared::new(board, *options);
    let mut layers = plotted_layers(board);
    layers.retain(|&l| options.only.is_none_or(|only| only.contains(l)));
    let plot = |&layer: &Layer| {
        let writer = layer::plot(&shared, layer);
        let (function, polarity) = function(board, layer);
        let text = writer.finish(header(job, &function, polarity));
        File { name: file_name(job, layer), text }
    };
    let mut files: Vec<File> = layers.par_iter().map(plot).collect();
    let listed: Vec<_> = layers.iter().zip(&files).map(|(&l, f)| (l, f.name.as_str())).collect();
    let list = job::job_file(job, &listed);
    files.push(list);
    files
}

fn plotted_layers(board: &Board) -> Vec<Layer> {
    let mut layers: Vec<_> = board.layers.iter().map(|l| l.layer).collect();
    // These exist on every board, listed or not.
    layers.extend([Layer::F_CU, Layer::B_CU, Layer::F_COURTYARD, Layer::B_COURTYARD]);
    layers.extend([Layer::EDGE, Layer::MARGIN]);
    layers.sort();
    layers.dedup();
    layers
}

/// The layer's name as the user sees it.
fn layer_name(board: &Board, layer: Layer) -> String {
    let listed = board.layers.iter().find(|l| l.layer == layer);
    if let Some(name) = listed.and_then(|l| l.user_name.clone()) {
        return name;
    }
    // Old boards name every layer themselves.
    let doc = &board.doc;
    if doc.find(doc.root(), "layers").is_some() && listed.is_some() && board.version < 20_200_922 {
        return layer.name();
    }
    {
        let known = match layer {
            Layer::F_ADHES => "F.Adhesive",
            Layer::B_ADHES => "B.Adhesive",
            Layer::F_SILK => "F.Silkscreen",
            Layer::B_SILK => "B.Silkscreen",
            Layer::DWGS => "User.Drawings",
            Layer::CMTS => "User.Comments",
            Layer::ECO1 => "User.Eco1",
            Layer::ECO2 => "User.Eco2",
            Layer::F_COURTYARD => "F.Courtyard",
            Layer::B_COURTYARD => "B.Courtyard",
            _ => return layer.name(),
        };
        known.to_owned()
    }
}

fn file_name(job: &Job, layer: Layer) -> String {
    let ending = match layer {
        Layer::F_CU => "gtl",
        Layer::B_CU => "gbl",
        Layer::F_ADHES => "gta",
        Layer::B_ADHES => "gba",
        Layer::F_PASTE => "gtp",
        Layer::B_PASTE => "gbp",
        Layer::F_SILK => "gto",
        Layer::B_SILK => "gbo",
        Layer::F_MASK => "gts",
        Layer::B_MASK => "gbs",
        Layer::EDGE => "gm1",
        l if l.is_copper() => &format!("g{}", l.copper_depth().unwrap_or(0)),
        _ => "gbr",
    };
    let name = layer_name(job.board, layer);
    let name = name.trim().replace(['\\', '/', ':', '*', '?', '"', '<', '>', '|', '%', '.'], "_");
    let dash = if name.is_empty() { "" } else { "-" };
    format!("{}{dash}{name}.{ending}", job.name)
}

/// What the file is for, and whether it shows what is there or what is missing.
fn function(board: &Board, layer: Layer) -> (String, &'static str) {
    let side = if layer.is_back() { "Bot" } else { "Top" };
    let (function, polarity) = match layer {
        Layer::F_ADHES | Layer::B_ADHES => (format!("Glue,{side}"), "Positive"),
        Layer::F_SILK | Layer::B_SILK => (format!("Legend,{side}"), "Positive"),
        Layer::F_MASK | Layer::B_MASK => (format!("Soldermask,{side}"), "Negative"),
        Layer::F_PASTE | Layer::B_PASTE => (format!("Paste,{side}"), "Positive"),
        Layer::EDGE => ("Profile,NP".to_owned(), ""),
        Layer::DWGS => ("OtherDrawing,Comment".to_owned(), ""),
        Layer::CMTS => ("Other,Comment".to_owned(), ""),
        Layer::ECO1 => ("Other,ECO1".to_owned(), ""),
        Layer::ECO2 => ("Other,ECO2".to_owned(), ""),
        Layer::F_FAB | Layer::B_FAB => (format!("AssemblyDrawing,{side}"), ""),
        l if l.is_copper() => {
            let side = match l {
                Layer::F_CU => "Top",
                Layer::B_CU => "Bot",
                _ => "Inr",
            };
            (format!("Copper,L{},{side}", copper_number(board, l)), "Positive")
        }
        _ => ("Other,User".to_owned(), ""),
    };
    (function, polarity)
}

/// Replaces what a project name or revision cannot hold.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            ',' => out.push('_'),
            '*' => out.push_str("\\u002A"),
            '%' => out.push_str("\\u0025"),
            c if c.is_ascii() => out.push(c),
            _ => out.push('_'),
        }
    }
    out
}

/// An id in the form of a random UUID, but made from the board's file name.
fn project_guid(file_name: &str) -> String {
    let mut c: Vec<u32> = file_name.chars().map(u32::from).collect();
    c.resize(c.len().max(16), u32::from('X'));
    let byte = |i: usize| c[i] & 0xff;
    let mut out = String::new();
    let _ = write!(out, "{:02x}{:02x}{:02x}{:02x}", byte(0), byte(1), byte(2), byte(3));
    let _ = write!(out, "-{:02x}{:02x}", byte(4), byte(5));
    let _ = write!(out, "-4{:03x}", (c[6] << 4 & 0xff0) + (c[7] >> 4 & 0xf));
    let _ = write!(out, "-9{:03x}-", ((c[7] & 0xf) << 8) + byte(8));
    (9..15).for_each(|i| out.push_str(&format!("{:02x}", byte(i))));
    out
}

/// As the title block has it.
fn revision(job: &Job) -> String {
    let revision = job.board.title_block.iter().find(|(name, _)| name == "REVISION");
    let revision = revision.map_or("", |(_, v)| v);
    // Variables of the board are not looked at.
    let variable = |name: &str, _| job.board.project.variable(name).map(Cow::into_owned);
    ecad_project::expand(revision, 0, &variable)
}

/// The project's name, id and revision.
fn project(job: &Job) -> [String; 3] {
    let file = job.board.path.file_name().unwrap_or_default().to_string_lossy();
    let revision = plain(&revision(job));
    let revision = if revision.is_empty() { "rev?".to_owned() } else { revision };
    [plain(job.name), project_guid(&file), revision]
}

/// What the board itself wants to be 0, 0.
fn board_origin(board: &Board) -> Pt {
    let doc = &board.doc;
    let setup = doc.find(doc.root(), "setup").and_then(|n| doc.find(n, "pcbplotparams"));
    let flag = setup.and_then(|n| doc.find(n, "useauxorigin")).and_then(|n| doc.arg(n, 0));
    let used = flag.is_some_and(|n| matches!(doc.raw(n), "yes" | "true"));
    if used { crate::origin(board) } else { Pt::default() }
}

/// Files with the same key fit on top of each other. As in KiCad, the key follows the setting in the
/// board, not the origin asked for.
fn registration(board: &Board) -> String {
    let at = board_origin(board);
    if at.x == 0 || at.y == 0 {
        return "Original".to_owned();
    }
    format!("PX{:x}PY{:x}", at.x, at.y)
}

/// The lines before the apertures. `function` tells what the file is for.
fn header(job: &Job, function: &str, polarity: &str) -> String {
    let stamp = job.stamp;
    let mut out = String::new();
    let _ = writeln!(out, "%TF.GenerationSoftware,{0},{0},{1}*%", stamp.program, stamp.version);
    let _ = writeln!(out, "%TF.CreationDate,{}+00:00*%", stamp.time);
    let _ = writeln!(out, "%TF.ProjectId,{}*%", project(job).join(","));
    let _ = writeln!(out, "%TF.SameCoordinates,{}*%", registration(job.board));
    let _ = writeln!(out, "%TF.FileFunction,{function}*%");
    if !polarity.is_empty() {
        let _ = writeln!(out, "%TF.FilePolarity,{polarity}*%");
    }
    out.push_str("%FSLAX46Y46*%\n");
    out.push_str("G04 Gerber Fmt 4.6, Leading zero omitted, Abs format (unit mm)*\n");
    let time = stamp.time.replace('T', " ");
    let _ = writeln!(out, "G04 Created by {} ({}) date {time}*", stamp.program, stamp.version);
    out.push_str("%MOMM*%\n%LPD*%\nG01*\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guid_from_name() {
        let guid = project_guid("pic_programmer.kicad_pcb");
        assert_eq!(guid, "7069635f-7072-46f6-9772-616d6d65722e");
    }
}
