//! What a design uses is with the project on every computer.

use ecad_library::outside::Outside;
use ecad_library::pack::About;
use ecad_library::{Libraries, Places};
use ecad_parts::{Kept, Store, keep};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

/// A computer with the own part `U`, whose pad has this size.
fn computer(folder: &Path, size: u32) -> PathBuf {
    let own = folder.to_owned();
    for name in ["My_Parts.kicad_symdir", "My_Parts.pretty"] {
        fs::create_dir_all(own.join(name)).unwrap();
    }
    let symbol = "(kicad_symbol_lib (version 20241209) (generator \"ecad\") (symbol \"U\" \
         (property \"Reference\" \"U\") (property \"Footprint\" \"My_Parts:U\") \
         (symbol \"U_1_1\" (pin input line (at 0 0 0) (length 2.54) (name \"A\") (number \"1\")))))";
    fs::write(own.join("My_Parts.kicad_symdir/U.kicad_sym"), symbol).unwrap();
    draw(&own, "U", size);
    own
}

fn draw(own: &Path, name: &str, size: u32) {
    let model = own.join("U.step");
    fs::write(&model, "ISO-10303-21;").unwrap();
    let model = model.to_str().unwrap().replace('\\', "/");
    let footprint = format!(
        "(footprint \"{name}\" (version 20241229) (generator \"ecad\") (layer \"F.Cu\") \
         (pad \"1\" smd rect (at 0 0) (size {size} 1) (layers \"F.Cu\")) (model \"{model}\" \
         (offset (xyz 0 0 0)) (scale (xyz 1 1 1)) (rotate (xyz 0 0 0))))"
    );
    fs::write(own.join(format!("My_Parts.pretty/{name}.kicad_mod")), footprint).unwrap();
}

fn places(project: &Path, own: &Path) -> Places {
    let (project, own) = (project.to_owned(), own.to_owned());
    Places { project, own, built_in: true, ..Places::default() }
}

fn keeps(places: &Places, ids: &[&str]) -> Kept {
    let ids: BTreeSet<String> = ids.iter().map(|i| (*i).to_owned()).collect();
    keep(places, &[ids.clone(), ids], true).unwrap()
}

/// The size of the pad of a footprint.
fn size(places: &Places, id: &str) -> Option<String> {
    let text = Libraries::with(places).footprint(id).ok()?.doc.write(Default::default());
    let size = text.split_once("(size ")?.1.split_once(' ')?.0;
    Some(size.to_owned())
}

fn folder(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("ecad-keep-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(folder.join("project")).unwrap();
    folder
}

#[test]
fn own_parts_are_with_the_project() {
    let folder = folder("own");
    let project = folder.join("project");
    let mine = places(&project, &computer(&folder.join("mine"), 2));
    // KiCad's parts are everywhere, and unknown ones are for the checks.
    let ids = ["My_Parts:U", "My_Parts:Gone", "Resistor_SMD:R_0603_1608Metric", "Device:R", "x:y"];
    assert_eq!(keeps(&mine, &ids).new, ["My_Parts:U"]);
    assert_eq!(keeps(&mine, &ids), Kept::default());
    let tables = ["fp-lib-table", "sym-lib-table"].map(|t| fs::read_to_string(project.join(t)));
    for (table, ending) in tables.iter().zip(["pretty", "kicad_symdir"]) {
        let table = table.as_ref().unwrap();
        assert!(table.contains(&format!("\"${{KIPRJMOD}}/parts/My_Parts.{ending}\"")), "{table}");
        assert_eq!(table.matches("(lib ").count(), 1, "{table}");
    }

    // Here the own library counts, also when it is changed, and what is gone stays.
    draw(&mine.own, "U", 3);
    assert_eq!(size(&mine, "My_Parts:U").unwrap(), "3");
    assert_eq!(keeps(&mine, &ids).new, ["My_Parts:U"]);
    fs::remove_file(mine.own.join("My_Parts.pretty/U.kicad_mod")).unwrap();
    assert_eq!(size(&mine, "My_Parts:U").unwrap(), "3");

    // Somebody else has another part of this name. Here it must not take the place.
    let other = places(&project, &computer(&folder.join("other"), 7));
    draw(&other.own, "More", 8);
    assert_eq!(size(&other, "My_Parts:U").unwrap(), "3");
    assert_eq!(size(&other, "My_Parts:More").unwrap(), "8");
    assert_eq!(keeps(&other, &ids), Kept::default());
    assert_eq!(keeps(&other, &["My_Parts:More"]).new, ["My_Parts:More"]);
    let all = Libraries::with(&other);
    let library = all.footprints.iter().find(|l| l.name == "My_Parts").unwrap();
    assert_eq!(library.footprint_names().unwrap(), ["More", "U"]);

    // On a third one there is nothing but the project, with the 3D file inside.
    let none = places(&project, &folder.join("none"));
    let footprint = Libraries::with(&none).footprint("My_Parts:U").unwrap();
    let text = footprint.doc.write(Default::default());
    assert!(text.contains("kicad-embed://U.step") && !text.contains("mine"), "{text}");
    assert!(Libraries::with(&none).symbol("My_Parts:U").is_ok());
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn parts_of_packs_and_of_the_program_are_with_the_project() {
    let folder = folder("packs");
    let mine = computer(&folder.join("mine"), 2);
    let about = About { name: "Shop".into(), licence: "CC0-1.0".into(), credits: String::new() };
    let pack = folder.join("shop.pack");
    fs::write(&pack, Store::at(&mine).share(&[], about).unwrap().bytes).unwrap();
    let here = places(&folder.join("project"), &folder.join("here"));
    Outside::in_own(&here.own).add(pack.to_str().unwrap()).unwrap();

    let all = Libraries::with(&here);
    let ours = all.footprints.iter().find(|l| l.name == "Sheet_Packages").unwrap();
    let ours = format!("Sheet_Packages:{}", ours.footprint_names().unwrap()[0]);
    let mut kept = keeps(&here, &["Shop:U", &ours]).new;
    kept.sort();
    assert_eq!(kept, [&*ours, "Shop:U"]);
    // The table says nothing about where the file was.
    let table = fs::read_to_string(here.project.join("fp-lib-table")).unwrap();
    assert!(!table.contains("shop.pack"), "{table}");

    // Somebody without the pack has the part.
    let other = places(&here.project, &folder.join("other"));
    assert_eq!(size(&other, "Shop:U").unwrap(), "2");
    let plain = Places { built_in: false, ..other };
    assert!(size(&plain, &ours).is_some());
    fs::remove_dir_all(folder).unwrap();
}
