//! Converts boards and schematics: `convert FOLDER FILE...`. With `ALONE` set, the file next to one
//! that belongs to it is left out.

fn main() {
    let mut args = std::env::args().skip(1);
    let folder = std::path::PathBuf::from(args.next().expect("a folder"));
    let alone = std::env::var_os("ALONE").is_some();
    for path in args {
        let begin = std::time::Instant::now();
        let path = std::path::PathBuf::from(path);
        let data = std::fs::read(&path).expect("a file");
        let name = path.file_stem().unwrap().to_string_lossy().into_owned();
        let other = |n: &str| std::fs::read(path.with_file_name(n)).ok().filter(|_| !alone);
        let import = ecad_eagle::import(&name, &data, &other).expect("a design");
        print!("== {}:", path.display());
        if let Some(s) = &import.schematic {
            let parts: usize = s.pages.iter().map(|p| p.parts.len()).sum();
            print!(" pages {} symbols {} parts {parts}", s.pages.len(), s.symbols.len());
        }
        if let Some(b) = &import.board {
            print!(
                " footprints {} tracks {} vias {} zones {} drawings {} texts {} rules {}",
                b.footprints.len(),
                b.tracks.len(),
                b.vias.len(),
                b.zones.len(),
                b.drawings.len(),
                b.texts.len(),
                import.rules.custom.len()
            );
        }
        println!(", {:.2} s", begin.elapsed().as_secs_f64());
        print!("{}", import.report);
        import.write().save(&folder.join(&name)).expect("saved");
    }
}
