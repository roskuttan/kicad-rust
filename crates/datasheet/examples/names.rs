//! All names and kinds of pins in a folder of libraries, with how many parts have them: `names
//! FOLDER`. Faults of the reader stand out here that no check of a single part can see, such as a
//! port that is an output, or `Ripple` where a sheet says `Ripple Carry Output`.

use std::collections::BTreeMap;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let folder = std::env::args().nth(1).ok_or("names FOLDER")?;
    let mut all: BTreeMap<(String, String), usize> = BTreeMap::new();
    for library in std::fs::read_dir(format!("{folder}/symbols"))? {
        let library = library?.path();
        if !library.is_dir() {
            continue;
        }
        for file in std::fs::read_dir(library)? {
            let text = std::fs::read_to_string(file?.path())?;
            for pin in text.split("(pin ").skip(1) {
                let kind = pin.split_whitespace().next().unwrap_or_default();
                let name = pin.split("(name \"").nth(1).and_then(|t| t.split('"').next());
                let key = (kind.to_owned(), name.unwrap_or_default().to_owned());
                *all.entry(key).or_default() += 1;
            }
        }
    }
    let mut all: Vec<_> = all.into_iter().collect();
    all.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    for ((kind, name), count) in all {
        println!("{count}\t{kind}\t{name}");
    }
    Ok(())
}
