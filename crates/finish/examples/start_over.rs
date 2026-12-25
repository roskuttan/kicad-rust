//! Prepares a test of the whole way: a folder with only the schematic of a finished board, so that
//! `ecad make` has to do the rest. The footprints are those of the finished board.
//!
//!     start_over BOARD FOLDER [--free]
//!
//! What the case around the board decides is given too: the outline, the number of layers, the
//! holes, and where connectors, switches and batteries are. With `--free`, not even that.

use ecad_board::{Board, Footprint, Layer};
use ecad_geom::{Angle, Pt};
use ecad_roles::{Kind, Roles};
use ecad_sexpr::{Doc, NodeId};
use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fs;
use std::path::Path;

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [from, to, options @ ..] = args.as_slice() else {
        return Err("usage: start_over BOARD FOLDER [--free]".into());
    };
    let (from, to) = (Path::new(from), Path::new(to));
    let board = Board::open(from)?;
    fs::create_dir_all(to)?;
    copy_schematic(from.parent().unwrap_or(Path::new(".")), to)?;
    let names = write_library(&board, &wanted(to)?, to)?;
    let kept = if options.iter().any(|o| o == "--free") {
        0
    } else {
        let board = frame(board)?;
        let name = from.file_name().unwrap_or_default();
        fs::write(to.join(name), board.doc.write(Default::default()))?;
        board.footprints.len()
    };
    println!("{names} footprints in the library, {kept} parts given");
    Ok(())
}

fn copy_schematic(from: &Path, to: &Path) -> std::io::Result<()> {
    const KINDS: [&str; 4] = ["kicad_sch", "kicad_pro", "kicad_dru", "kicad_sym"];
    for entry in fs::read_dir(from)? {
        let path = entry?.path();
        let target = to.join(path.file_name().unwrap_or_default());
        let kind = path.extension().and_then(|e| e.to_str()).unwrap_or_default();
        if path.is_dir() {
            copy_schematic(&path, &target)?;
        } else if KINDS.contains(&kind) || path.ends_with("sym-lib-table") {
            fs::create_dir_all(to)?;
            fs::copy(&path, target)?;
        }
    }
    Ok(())
}

/// The footprints that the schematics in a folder ask for.
fn wanted(folder: &Path) -> Result<BTreeSet<String>, Box<dyn Error>> {
    let mut out = BTreeSet::new();
    for entry in fs::read_dir(folder)? {
        let path = entry?.path();
        if path.is_dir() {
            out.extend(wanted(&path)?);
        } else if path.extension().is_some_and(|e| e == "kicad_sch") {
            let text = fs::read_to_string(&path)?;
            let ids = text.split("(property \"Footprint\" \"").skip(1).filter_map(|t| t.split('"').next());
            out.extend(ids.filter(|id| id.contains(':')).map(String::from));
        }
    }
    Ok(out)
}

/// Writes each kind of footprint once, as it would be in a library. The schematic may know it from
/// another library than the board does.
fn write_library(board: &Board, wanted: &BTreeSet<String>, to: &Path) -> Result<usize, Box<dyn Error>> {
    let mut kinds: BTreeMap<String, &Footprint> = BTreeMap::new();
    for f in &board.footprints {
        kinds.entry(f.lib_id.clone()).or_insert(f);
    }
    let name = |id: &str| id.split_once(':').map_or(id, |(_, name)| name).to_string();
    let by_name: BTreeMap<String, &Footprint> = kinds.iter().map(|(id, f)| (name(id), *f)).collect();
    for id in wanted {
        if let Some(f) = by_name.get(&name(id)) {
            kinds.entry(id.clone()).or_insert(f);
        }
    }
    let mut straight = board.clone();
    straight.edit("Straighten", |e| {
        for f in kinds.values().map(|f| (f.node, f)).collect::<BTreeMap<_, _>>().values() {
            if f.side == Layer::B_CU {
                e.flip_upright(&[f.node], f.transform.translate)?;
            }
            let now = e.footprint(f.node).transform;
            e.rotate(&[f.node], now.translate, Angle(-now.rotate.0))?;
            e.translate(&[f.node], Pt::default() - now.translate)?;
        }
        Ok(())
    })?;
    let mut libraries = BTreeSet::new();
    for (id, f) in &kinds {
        let (library, name) = id.split_once(':').unwrap_or(("none", id));
        let folder = to.join(format!("{library}.pretty"));
        fs::create_dir_all(&folder)?;
        let file = format!("{}.kicad_mod", name.replace('/', "{slash}"));
        fs::write(folder.join(file), alone(&straight, f.node, name)?)?;
        libraries.insert(library);
    }
    let lines: String = libraries
        .iter()
        .map(|l| {
            let uri = format!("${{KIPRJMOD}}/{l}.pretty");
            format!("  (lib (name \"{l}\")(type \"KiCad\")(uri \"{uri}\")(options \"\")(descr \"\"))\n")
        })
        .collect();
    fs::write(to.join("fp-lib-table"), format!("(fp_lib_table\n  (version 7)\n{lines})\n"))?;
    Ok(kinds.len())
}

/// A footprint as a file of its own, without what only a board says about it.
fn alone(board: &Board, node: NodeId, name: &str) -> Result<String, Box<dyn Error>> {
    const OF_BOARD: [&str; 8] =
        ["uuid", "tstamp", "at", "path", "sheetname", "sheetfile", "units", "locked"];
    let mut doc = Doc::parse("(footprint \"\")")?;
    let copy = doc.import(&board.doc, node);
    doc.remove_where(copy, |d, n| d.head(n).is_some_and(|h| OF_BOARD.contains(&h)));
    let root = doc.root();
    let version = doc.new_from_text(&format!("(version {})", board.version))?;
    if let Some(own) = doc.arg(root, 0) {
        doc.set_str(own, name);
    }
    doc.append(root, version);
    // Without the first two: the word "footprint" and the name.
    let parts: Vec<NodeId> = doc.children(copy).skip(2).collect();
    parts.into_iter().for_each(|n| doc.append(root, n));
    Ok(doc.write(Default::default()))
}

/// The board as it is before the first part of the circuit is placed.
fn frame(mut board: Board) -> Result<Board, Box<dyn Error>> {
    let roles = Roles::of(&board);
    let is_given = |kind: Kind| {
        matches!(kind, Kind::MountingHole | Kind::Fiducial | Kind::Connector | Kind::Switch | Kind::Battery)
    };
    let mut gone: Vec<NodeId> = Vec::new();
    gone.extend(board.tracks.iter().map(|t| t.node));
    gone.extend(board.vias.iter().map(|v| v.node));
    gone.extend(board.zones.iter().map(|z| z.node));
    let drawn = board.shapes.iter().filter(|s| !s.layers.contains(Layer::EDGE));
    gone.extend(drawn.map(|s| s.node));
    gone.extend(board.texts.iter().map(|t| t.node));
    gone.extend(board.text_boxes.iter().map(|t| t.text.node));
    gone.extend(board.tables.iter().map(|t| t.node));
    gone.extend(board.dimensions.iter().map(|d| d.node));
    gone.extend(board.barcodes.iter().map(|b| b.text.node));
    let cuts = |f: &Footprint| f.shapes.iter().any(|s| s.layers.contains(Layer::EDGE));
    let parts = board.footprints.iter().zip(&roles.parts);
    gone.extend(parts.filter(|(f, r)| !is_given(r.kind) && !cuts(f)).map(|(f, _)| f.node));
    board.edit("Start over", |e| e.delete(&gone))?;
    Ok(board)
}
