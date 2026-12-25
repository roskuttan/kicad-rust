//! Zips with designs in them are like folders.

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

/// No file of a design is larger. A damaged or malicious zip could claim to be.
const LARGEST: u64 = 1 << 29;
const MOST_IN_ALL: u64 = 1 << 32;

/// The files that are designs of other programs. The rest of a project comes along with them.
const DESIGNS: &[&str] =
    &["prjpcb", "schdoc", "pcbdoc", "cmpcbdoc", "cspcbdoc", "swpcbdoc", "brd", "sch"];

/// The content of a zip in a folder of its own, which goes away with this.
#[derive(Debug)]
pub struct Unpacked(PathBuf);

impl Unpacked {
    pub fn folder(&self) -> &Path {
        &self.0
    }

    fn new() -> io::Result<Unpacked> {
        static NUMBER: AtomicU32 = AtomicU32::new(0);
        loop {
            let number = NUMBER.fetch_add(1, Ordering::Relaxed);
            let name = format!("ecad-unpacked-{}-{number}", std::process::id());
            let folder = std::env::temp_dir().join(name);
            match fs::create_dir(&folder) {
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                done => return done.map(|()| Unpacked(folder)),
            }
        }
    }
}

impl Drop for Unpacked {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Whether there is a folder with designs in a zip.
pub fn is_packed(path: &Path) -> bool {
    let is_zip = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip"));
    let zip = || Some(zip::ZipArchive::new(io::BufReader::new(File::open(path).ok()?)).ok()?);
    is_zip && zip().is_some_and(|zip| has(&zip, DESIGNS))
}

/// Whether there are parts in a zip, as part sites give them.
pub fn has_parts(path: &Path) -> bool {
    const PARTS: &[&str] = &["schlib", "pcblib", "intlib", "lbr", "kicad_sym", "kicad_mod"];
    let zip = File::open(path).map(|f| zip::ZipArchive::new(io::BufReader::new(f)));
    zip.is_ok_and(|zip| zip.is_ok_and(|zip| has(&zip, PARTS)))
}

fn has<R: Read + io::Seek>(zip: &zip::ZipArchive<R>, endings: &[&str]) -> bool {
    let is_one = |name: &str| {
        let ending = name.rsplit_once('.').map_or(String::new(), |(_, e)| e.to_lowercase());
        endings.contains(&ending.as_str())
    };
    zip.file_names().any(|n| n.is_ok_and(|n| is_one(&n)))
}

/// Unpacks a zip that has designs of other programs in it as files. `None` for all others.
pub fn unpack(path: &Path) -> io::Result<Option<Unpacked>> {
    let Ok(mut zip) = zip::ZipArchive::new(io::BufReader::new(File::open(path)?)) else {
        return Ok(None);
    };
    if !has(&zip, DESIGNS) {
        return Ok(None);
    }
    let out = Unpacked::new()?;
    let mut left = MOST_IN_ALL;
    for i in 0..zip.len() {
        let Ok(file) = zip.by_index(i) else { continue };
        // Names that lead out of the folder have no such path.
        let Some(inside) = file.enclosed_name() else { continue };
        if file.is_dir() || file.is_symlink() {
            continue;
        }
        let place = out.0.join(inside);
        if let Some(folder) = place.parent() {
            fs::create_dir_all(folder)?;
        }
        let most = LARGEST.min(left);
        // A file that is damaged or too large is missing then, and the import says so.
        match io::copy(&mut file.take(most), &mut File::create(&place)?) {
            Ok(size) if size < most => left -= size,
            _ => fs::remove_file(&place)?,
        }
    }
    Ok(Some(out))
}
