//! Writes the symbols and footprints of libraries into folders: `library FOLDER FILE...`.

fn main() {
    let mut args = std::env::args().skip(1);
    let folder = std::path::PathBuf::from(args.next().expect("a folder"));
    for path in args {
        let data = std::fs::read(&path).expect("a file");
        let library = ecad_altium::import_library(&data).expect("a library");
        let name = std::path::Path::new(&path).file_name().unwrap().to_string_lossy().into_owned();
        let (symbols, footprints) = (library.symbol_docs(), library.footprint_docs());
        println!("== {path}: {} symbols, {} footprints", symbols.len(), footprints.len());
        print!("{}", library.report);
        let folder = folder.join(name);
        std::fs::create_dir_all(folder.join("lib.pretty")).expect("a new folder");
        let safe = |name: &str| ecad_import::file_name(name);
        for (name, doc) in &symbols {
            let file = folder.join(safe(name) + ".kicad_sym");
            std::fs::write(file, doc.write(Default::default())).expect("written");
        }
        for (name, doc) in &footprints {
            let file = folder.join("lib.pretty").join(safe(name) + ".kicad_mod");
            std::fs::write(file, doc.write(Default::default())).expect("written");
        }
        for (name, content) in library.models.into_files() {
            println!("model {name}: {} bytes", content.len());
            std::fs::write(folder.join(name), content).expect("written");
        }
    }
}
