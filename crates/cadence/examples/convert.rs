//! Writes projects from files of Cadence's programs: `convert FOLDER FILE...`

use std::fs;
use std::path::Path;

fn main() {
    let mut args = std::env::args().skip(1);
    let folder = args.next().expect("a folder");
    for path in args {
        let path = Path::new(&path);
        let data = fs::read(path).expect("a file");
        let name = path.file_stem().unwrap_or_default().to_string_lossy();
        let beside = path.parent().unwrap_or(Path::new(""));
        let files = |other: &str| fs::read(beside.join(other.replace('\\', "/"))).ok();
        let Some(mut design) = ecad_cadence::import(&name, &data, &files) else {
            println!("{}: not one of these", path.display());
            continue;
        };
        let others = std::mem::take(&mut design.more);
        for design in std::iter::once(design).chain(others) {
            let written = design.write();
            println!("{}\n{}", written.name, design.report);
            written.save(&Path::new(&folder).join(&written.name)).expect("a new folder");
        }
    }
}
