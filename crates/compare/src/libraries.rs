//! `ecad-compare --libraries DIR BOARD...` writes those of our built-in footprints that the boards
//! use as KiCad libraries, with a table. `--drc` with `KICAD_CONFIG_HOME=DIR` then lets both sides
//! compare boards with the same libraries.

use crate::probe::Failure;
use ecad_board::Board;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

pub fn run(out: &Path, boards: &[PathBuf]) -> ExitCode {
    match write(out, boards) {
        Ok(n) => {
            println!("{n} footprints written");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn write(out: &Path, boards: &[PathBuf]) -> Result<usize, Failure> {
    let parts = |file: &PathBuf| Board::open(file).map(|b| b.footprints).unwrap_or_default();
    let ids: BTreeSet<String> = boards.iter().flat_map(parts).map(|f| f.lib_id).collect();
    let out = std::path::absolute(out)?;
    let pack = ecad_library::pack::built_in();
    let mut table = String::from("(fp_lib_table\n  (version 7)\n");
    let mut written = 0;
    for library in &pack.footprints {
        let name_in = |id: &str| id.strip_prefix(&*library.name)?.strip_prefix(':').map(str::to_owned);
        let used: Vec<String> = ids.iter().filter_map(|id| name_in(id)).collect();
        if used.is_empty() {
            continue;
        }
        let folder = out.join("footprints").join(format!("{}.pretty", library.name));
        fs::create_dir_all(&folder)?;
        let (name, uri) = (&library.name, folder.display());
        table += &format!("  (lib (name \"{name}\")(type \"KiCad\")(uri \"{uri}\")(options \"\")(descr \"\"))\n");
        for name in used {
            if let Some(part) = library.find(&name) {
                fs::write(folder.join(format!("{name}.kicad_mod")), pack.text(part)?)?;
                written += 1;
            }
        }
    }
    // KiCad has its settings in a folder with the number of its version.
    let settings = out.join("11.0");
    fs::create_dir_all(&settings)?;
    fs::write(settings.join("fp-lib-table"), table + ")\n")?;
    Ok(written)
}
