//! Converts board files: `convert FOLDER FILE...`.

fn main() {
    let mut args = std::env::args().skip(1);
    let folder = std::path::PathBuf::from(args.next().expect("a folder"));
    for path in args {
        let begin = std::time::Instant::now();
        let data = std::fs::read(&path).expect("a file");
        let file = ecad_altium::Compound::read(&data).expect("a compound file");
        let name = std::path::Path::new(&path).file_stem().unwrap().to_string_lossy().into_owned();
        let import = ecad_altium::import_board(&name, &file, &|_| None).expect("a board");
        let board = import.board.as_ref().unwrap();
        println!(
            "== {path}: footprints {} tracks {} vias {} zones {} drawings {} texts {} rules {}, {:.2} s",
            board.footprints.len(),
            board.tracks.len(),
            board.vias.len(),
            board.zones.len(),
            board.drawings.len(),
            board.texts.len(),
            import.rules.custom.len(),
            begin.elapsed().as_secs_f64()
        );
        for n in &import.report.notes {
            println!(
                "  {:?} {}: {:?} ({})",
                n.level,
                n.text,
                &n.items[..n.items.len().min(6)],
                n.items.len()
            );
        }
        import.write().save(&folder.join(&name)).expect("saved");
    }
}
