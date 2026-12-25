//! Jobs that turn parts of KiCad's source into data files for this project.
//!
//!     cargo run -p xtask -- stroke-font ../kicad
//!     cargo run --release -p xtask --features pack -- pack ../kicad-symbols ../kicad-footprints
//!
//! The second one makes the libraries that are part of the program, from checkouts of
//! <https://gitlab.com/kicad/libraries/kicad-symbols> and `kicad-footprints`.

use std::error::Error;
use std::path::Path;

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["stroke-font", kicad] => stroke_font(Path::new(kicad)),
        ["pack", symbols, footprints] => pack(Path::new(symbols), Path::new(footprints)),
        _ => Err("usage: xtask stroke-font KICAD_SOURCE | pack SYMBOLS FOOTPRINTS".into()),
    }
}

/// Writes one line per glyph, starting at the space character, in the Hershey-like code of the
/// original: two letters per point, relative to 'R'.
fn stroke_font(kicad: &Path) -> Result<(), Box<dyn Error>> {
    let source = std::fs::read_to_string(kicad.join("common/newstroke_font.cpp"))?;
    let table = source.split_once("newstroke_font[] =").ok_or("glyph table not found")?.1;
    let mut out = String::new();
    let mut count = 0;
    for line in table.lines() {
        let line = line.trim();
        if line.starts_with("};") {
            break;
        }
        let Some(rest) = line.strip_prefix('"') else { continue };
        let mut chars = rest.chars();
        loop {
            match chars.next().ok_or_else(|| format!("unterminated glyph: {line}"))? {
                '"' => break,
                '\\' => out.push(chars.next().ok_or("dangling escape")?),
                c => out.push(c),
            }
        }
        out.push('\n');
        count += 1;
    }
    let to = Path::new(env!("CARGO_MANIFEST_DIR")).join("../text/data/newstroke.txt");
    std::fs::write(&to, out)?;
    println!("{count} glyphs written to {}", to.display());
    Ok(())
}

#[cfg(not(feature = "pack"))]
fn pack(_: &Path, _: &Path) -> Result<(), Box<dyn Error>> {
    Err("this needs `--features pack`".into())
}

/// Packs KiCad's libraries. Every part is taken out again and compared.
#[cfg(feature = "pack")]
fn pack(symbols: &Path, footprints: &Path) -> Result<(), Box<dyn Error>> {
    use ecad_library::pack::{Pack, Packer, files, without_ids};
    use ecad_library::{Libraries, Places};
    use ecad_sexpr::Doc;
    use rayon::prelude::*;
    use std::collections::HashMap;

    let (symbols, footprints) = (&std::path::absolute(symbols)?, &std::path::absolute(footprints)?);
    let variables = [("KICAD10_SYMBOL_DIR", symbols), ("KICAD10_FOOTPRINT_DIR", footprints)];
    let variables = variables.map(|(name, path)| (name.to_owned(), path.display().to_string()));
    // Their own tables have the names and descriptions.
    let tables = |folder: &Path| {
        Libraries::with(&Places {
            project: folder.to_owned(),
            variables: HashMap::from(variables.clone()),
            ..Places::default()
        })
    };
    let mut packer = Packer::default();
    let mut sources = Vec::new();
    for library in tables(symbols).symbols {
        let folder = library.path.as_ref().ok_or("a library without a folder")?;
        packer.add_symbols(&library.name, &library.description, &files(folder, "kicad_sym")?)?;
        sources.push(library);
    }
    let libraries = tables(footprints).footprints;
    for library in &libraries {
        let folder = library.path.as_ref().ok_or("a library without a folder")?;
        let files = files(folder, "kicad_mod")?;
        packer.add_footprints(&library.name, &library.description, &files)?;
    }
    let bytes = packer.write(|piece| {
        let compress = || {
            let mut c = zstd::bulk::Compressor::new(22)?;
            c.window_log(22)?;
            c.compress(piece)
        };
        compress().expect("memory is enough")
    });

    let pack = Pack::open(bytes.clone().leak())?;
    let count = |l: &[ecad_library::pack::PackedLibrary]| l.iter().map(|l| l.parts.len()).sum();
    let counts: [usize; 2] = [count(&pack.symbols), count(&pack.footprints)];
    pack.symbols.par_iter().zip(&sources).try_for_each(|(packed, source)| {
        let source = source.read_symbols().map_err(|e| e.to_string())?;
        for (part, text) in packed.parts.iter().zip(pack.texts(packed).map_err(|e| e.to_string())?)
        {
            let doc = Doc::parse(text).map_err(|e| e.to_string())?;
            let same = source.is_same(&part.name, &doc);
            if !same {
                return Err(format!("{}:{} is not the same", packed.name, part.name));
            }
        }
        Ok(())
    })?;
    pack.footprints.par_iter().zip(&libraries).try_for_each(|(packed, source)| {
        let folder = source.path.as_deref().unwrap_or(Path::new(""));
        for (part, text) in packed.parts.iter().zip(pack.texts(packed).map_err(|e| e.to_string())?)
        {
            let file = std::fs::read_to_string(folder.join(format!("{}.kicad_mod", part.name)));
            let read = |t: String| Doc::parse(t).map_err(|e| e.to_string());
            let file = without_ids(&file.map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
            if !read(file)?.same_tokens(&read(text)?) {
                return Err(format!("{}:{} is not the same", packed.name, part.name));
            }
        }
        Ok(())
    })?;
    let to = Path::new(env!("CARGO_MANIFEST_DIR")).join("../library/data/parts.pack");
    std::fs::write(&to, &bytes)?;
    println!("{} symbols, {} footprints, {} bytes", counts[0], counts[1], bytes.len());
    Ok(())
}
