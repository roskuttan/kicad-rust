//! Jobs that turn parts of KiCad's source into data files for this project.
//!
//!     cargo run -p xtask -- stroke-font ../kicad
//!     cargo run --release -p xtask --features pack -- pack ../kicad-symbols ../kicad-footprints
//!
//! The second one makes the libraries that are part of the program, from checkouts of
//! <https://gitlab.com/kicad/libraries/kicad-symbols> and `kicad-footprints`. The 3D models come
//! from `kicad-packages3D`:
//!
//!     cargo run --release -p xtask --features pack -- models ../kicad-packages3D
//!
//! The parts made from data sheets, with the example `library` of `ecad-datasheet`, are packed too:
//!
//!     cargo run --release -p xtask --features pack -- sheets FOLDER
//!
//! And one makes the download for Linux, which runs with glibc 2.28 (2018) and newer. It needs
//! `zig` and `cargo-zigbuild`, which link against that old version:
//!
//!     cargo run -p xtask -- linux-download

use std::error::Error;
use std::path::Path;
use std::process::Command;

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["stroke-font", kicad] => stroke_font(Path::new(kicad)),
        ["pack", symbols, footprints] => {
            pack(Path::new(symbols), Path::new(footprints), "parts.pack")
        }
        ["sheets", folder] => {
            let folder = Path::new(folder);
            pack(&folder.join("symbols"), &folder.join("footprints"), "sheets.pack")
        }
        ["models", folder] => models(Path::new(folder)),
        ["linux-download"] => linux_download(),
        _ => Err("usage: xtask stroke-font KICAD_SOURCE | pack SYMBOLS FOOTPRINTS | sheets FOLDER | \
            models MODELS | linux-download"
            .into()),
    }
}

/// Builds the window and packs it with a name that makes it install itself on a double click.
fn linux_download() -> Result<(), Box<dyn Error>> {
    const TARGET: &str = "x86_64-unknown-linux-gnu";
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize()?;
    let git = Command::new("git")
        .args(["log", "-1", "--format=%cs %h"])
        .current_dir(&root)
        .output()?;
    let build = String::from_utf8(git.stdout)?.trim().to_owned();
    run(Command::new("cargo")
        .args(["zigbuild", "--profile", "download", "-p", "ecad-app"])
        .args(["--target", &format!("{TARGET}.2.28")])
        .env("ECAD_BUILD", build)
        .current_dir(&root))?;

    let target = std::env::var_os("CARGO_TARGET_DIR").map_or(root.join("target"), |d| root.join(d));
    let out = target.join("linux-download");
    let folder = out.join("Falkonda");
    std::fs::create_dir_all(&folder)?;
    let program = target.join(TARGET).join("download/ecad-app");
    std::fs::copy(program, folder.join("Install Falkonda"))?;
    std::fs::copy(root.join("crates/app/linux/Read me.txt"), folder.join("Read me.txt"))?;
    std::fs::copy(root.join("LICENSE"), folder.join("LICENSE"))?;
    let file = out.join("ecad-linux.tar.xz");
    run(Command::new("tar")
        .args(["--owner=0", "--group=0", "-cJf"])
        .arg(&file)
        .args(["Falkonda/Install Falkonda", "Falkonda/Read me.txt", "Falkonda/LICENSE"])
        .env("XZ_OPT", "-9e")
        .current_dir(&out))?;
    println!("{} ({} MB)", file.display(), std::fs::metadata(&file)?.len() / 1_000_000);
    Ok(())
}

fn run(command: &mut Command) -> Result<(), Box<dyn Error>> {
    let end = command.status().map_err(|e| format!("{command:?}: {e}"))?;
    if end.success() { Ok(()) } else { Err(format!("{command:?}: {end}").into()) }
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
fn pack(_: &Path, _: &Path, _: &str) -> Result<(), Box<dyn Error>> {
    Err("this needs `--features pack`".into())
}

/// Packs libraries, KiCad's or those made from data sheets. Every part is taken out again and compared.
#[cfg(feature = "pack")]
fn pack(symbols: &Path, footprints: &Path, name: &str) -> Result<(), Box<dyn Error>> {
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
    let bytes = packer.write(compress);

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
    let to = Path::new(env!("CARGO_MANIFEST_DIR")).join("../library/data").join(name);
    std::fs::write(&to, &bytes)?;
    println!("{} symbols, {} footprints, {} bytes", counts[0], counts[1], bytes.len());
    Ok(())
}

#[cfg(feature = "pack")]
fn compress(piece: &[u8]) -> Vec<u8> {
    let compress = || {
        let mut c = zstd::bulk::Compressor::new(22)?;
        c.window_log(22)?;
        c.compress(piece)
    };
    compress().expect("memory is enough")
}

#[cfg(not(feature = "pack"))]
fn models(_: &Path) -> Result<(), Box<dyn Error>> {
    Err("this needs `--features pack`".into())
}

/// Packs KiCad's 3D models. Every one is taken out again and compared.
#[cfg(feature = "pack")]
fn models(folder: &Path) -> Result<(), Box<dyn Error>> {
    use ecad_library::pack::files;
    use ecad_models::{Models, Packer, Ready};
    use rayon::prelude::*;

    let mut all = Vec::new();
    for library in files(folder, "3dshapes")? {
        let name = library.file_name().unwrap_or_default().to_string_lossy().into_owned();
        for file in files(&library, "step")? {
            let own = file.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            all.push((format!("{name}/{own}"), file));
        }
    }
    let mut read = read_models(&all);
    let mut packer = Packer::default();
    let mut taken = Vec::new();
    for (i, (name, _)) in all.iter().enumerate() {
        match read.remove(&i).unwrap_or_else(|| Err("takes too long to read".into())) {
            Ok((solid, ready)) => {
                packer.add(ready);
                taken.push(solid);
            }
            Err(why) => println!("left out: {name}: {why}"),
        }
    }
    let bytes = packer.write(compress);
    let pack = Models::open(bytes.clone().leak())?;
    let names: Vec<&str> = pack.names().collect();
    taken.par_iter().enumerate().try_for_each(|(i, was)| {
        let now = pack.read(i).map_err(|e| e.to_string())?;
        same(&now, was).map_err(|e| format!("{}: {e}", names[i]))
    })?;
    let triangles: usize = taken.iter().map(|s| s.triangle_count()).sum();
    let to = Path::new(env!("CARGO_MANIFEST_DIR")).join("../models/data/models.pack");
    std::fs::write(&to, &bytes)?;
    println!("{} models, {triangles} triangles, {} bytes", names.len(), bytes.len());
    Ok(())
}

#[cfg(feature = "pack")]
type Model = Result<(ecad_solid::Solid, ecad_models::Ready), String>;

/// Reads these models, by their numbers. Some keep the kernel busy for ever, and are not there.
#[cfg(feature = "pack")]
fn read_models(all: &[(String, std::path::PathBuf)]) -> std::collections::HashMap<usize, Model> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, mpsc};

    let read = |name: &str, file: &Path| -> Model {
        let bytes = std::fs::read(file).map_err(|e| e.to_string())?;
        let mut solid = ecad_solid::read("model.step", &bytes, Default::default())
            .map_err(|e| e.to_string())?;
        for w in std::mem::take(&mut solid.warnings) {
            // A small hole is better than no model.
            let numbers = w.split_once(" surfaces").and_then(|(n, _)| n.split_once(" of "));
            let numbers = numbers.and_then(|(n, of)| Some((n.parse().ok()?, of.parse().ok()?)));
            let is_small = numbers.is_some_and(|(n, of): (f64, f64)| n / of < 0.02);
            println!("{name}: {w}");
            if !is_small {
                return Err("too much is missing".into());
            }
        }
        let ready = ecad_models::Ready::new(name, &solid);
        Ok((solid, ready))
    };
    let all: Arc<Vec<_>> = Arc::new(all.to_vec());
    let next = Arc::new(AtomicUsize::new(0));
    let (sender, done) = mpsc::channel();
    let start = || {
        let (all, next, sender) = (all.clone(), next.clone(), sender.clone());
        std::thread::spawn(move || {
            loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some((name, file)) = all.get(i) else { return };
                if sender.send((i, read(name, file))).is_err() {
                    return;
                }
            }
        });
    };
    (0..std::thread::available_parallelism().map_or(4, |n| n.get())).for_each(|_| start());
    let mut out = std::collections::HashMap::new();
    let mut quiet = 0;
    while out.len() < all.len() && quiet < 20 {
        match done.recv_timeout(std::time::Duration::from_secs(12)) {
            Ok((i, model)) => {
                out.insert(i, model);
                quiet = 0;
            }
            // All are busy with slow ones, so another goes on with the rest.
            Err(_) => {
                quiet += 1;
                if next.load(Ordering::Relaxed) < all.len() {
                    start();
                }
            }
        }
    }
    out
}

/// Whether each triangle has one of the same material at the same place, facing the same way.
#[cfg(feature = "pack")]
fn same(now: &ecad_solid::Solid, was: &ecad_solid::Solid) -> Result<(), String> {
    use std::collections::HashMap;
    const NEAR: f64 = ecad_models::EXACT;
    type Corners = [[f64; 3]; 3];
    for (from, to) in [(now, was), (was, now)] {
        for piece in &from.pieces {
            let corners = |p: &ecad_solid::Piece, t: &[u32; 3]| -> Corners {
                t.map(|i| p.points[i as usize].map(|c| c as f64))
            };
            let middle = |c: &Corners| -> [f64; 3] {
                std::array::from_fn(|i| (c[0][i] + c[1][i] + c[2][i]) / 3.0)
            };
            let cell = |m: [f64; 3], by: [f64; 3]| -> [i64; 3] {
                std::array::from_fn(|i| ((m[i] + by[i]) / (4.0 * NEAR)).floor() as i64)
            };
            let mut there: HashMap<[i64; 3], Vec<Corners>> = HashMap::new();
            for other in to.pieces.iter().filter(|o| o.material == piece.material) {
                for c in other.triangles.iter().map(|t| corners(other, t)) {
                    there.entry(cell(middle(&c), [0.0; 3])).or_default().push(c);
                }
            }
            for t in &piece.triangles {
                let own = corners(piece, t);
                let near = |a: [f64; 3], b: [f64; 3]| (0..3).all(|i| (a[i] - b[i]).abs() < NEAR);
                // Those without an area are left out.
                if near(own[0], own[1]) || near(own[1], own[2]) || near(own[2], own[0]) {
                    continue;
                }
                let mut found = false;
                for corner in 0..8 {
                    let by =
                        std::array::from_fn(|i| if corner >> i & 1 == 1 { NEAR } else { -NEAR });
                    let all = there.get(&cell(middle(&own), by));
                    let turned =
                        |c: &Corners| (0..3).any(|q| (0..3).all(|i| near(own[i], c[(i + q) % 3])));
                    found |= all.is_some_and(|all| all.iter().any(turned));
                }
                if !found {
                    return Err(format!("a triangle at {:?} is not the same", middle(&own)));
                }
            }
        }
    }
    Ok(())
}
