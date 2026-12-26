//! Own parts go into a pack and come out again on another computer.

use ecad_library::outside::Outside;
use ecad_library::pack::About;
use ecad_library::{Libraries, Places, Scope};
use ecad_parts::Store;
use ecad_project::{embedded_file, embedded_model};
use std::fs;
use std::path::Path;

#[test]
fn a_part_with_a_model_travels() {
    let folder = std::env::temp_dir().join(format!("ecad-share-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    let mine = folder.join("mine");
    for name in ["My_Parts.kicad_symdir", "My_Parts.pretty", "My_Parts.3dshapes"] {
        fs::create_dir_all(mine.join(name)).unwrap();
    }
    let model = mine.join("My_Parts.3dshapes/U.step");
    let step: Vec<u8> = (0..5000u32).flat_map(|i| format!("#{i}=POINT;\n").into_bytes()).collect();
    fs::write(&model, &step).unwrap();
    let local = |p: &Path| p.to_str().unwrap().replace('\\', "/");
    let model = local(&model);
    let symbol = format!(
        "(kicad_symbol_lib (version 20241209) (generator \"ecad\") (symbol \"U\" \
         (property \"Reference\" \"U\") (property \"Footprint\" \"My_Parts:U\") \
         (property \"Datasheet\" \"{}\") (symbol \"U_1_1\" (pin input line (at 0 0 0) \
         (length 2.54) (name \"A\") (number \"1\")))))",
        local(&mine.join("U.pdf"))
    );
    fs::write(mine.join("My_Parts.kicad_symdir/U.kicad_sym"), symbol).unwrap();
    let at = "(offset (xyz 0 0 0)) (scale (xyz 1 1 1)) (rotate (xyz 0 0 0))";
    let footprint = format!(
        "(footprint \"U\" (version 20241229) (generator \"ecad\") (layer \"F.Cu\") \
         (pad \"1\" smd rect (at 0 0) (size 1 1) (layers \"F.Cu\")) (model \"{model}\" {at}) \
         (model \"/nowhere/at/all.step\" {at}) \
         (model \"${{KICAD10_3DMODEL_DIR}}/a.3dshapes/a.step\" {at}))"
    );
    fs::write(mine.join("My_Parts.pretty/U.kicad_mod"), footprint).unwrap();

    let about = About { name: "Mine".into(), licence: "CC0-1.0".into(), credits: "me".into() };
    let store = Store::at(&mine);
    assert!(store.share(&["Other".to_owned()], about.clone()).is_err());
    let shared = store.share(&[], about.clone()).unwrap();
    assert_eq!((shared.symbols, shared.footprints, shared.models), (1, 1, 1));
    assert_eq!(shared.notes.len(), 2, "{:?}", shared.notes);
    let pack = folder.join("mine.pack");
    fs::write(&pack, &shared.bytes).unwrap();
    fs::remove_dir_all(&mine).unwrap();

    let theirs = folder.join("theirs");
    let added = Outside::in_own(&theirs).add(pack.to_str().unwrap()).unwrap();
    assert_eq!(added.pack.about, about);
    let all = Libraries::with(&Places { own: theirs, ..Places::default() });
    assert_eq!(all.symbols[0].scope, Scope::Outside);
    let symbol = all.symbol("Mine:U").unwrap();
    assert_eq!(all.symbols[0].symbol_infos().unwrap()[0].1.footprint, "Mine:U");
    let footprint = all.footprint("Mine:U").unwrap();
    for doc in [&symbol.doc, &footprint.doc] {
        let text = doc.write(ecad_sexpr::Style::Normal);
        assert!(!text.contains(&local(&folder)), "a path of this computer is in it: {text}");
        assert!(!text.contains("nowhere"));
    }
    assert_eq!(embedded_file(&footprint.doc, "U.step").as_deref(), Some(&step[..]));
    // It is found on a board too, where the footprint has it.
    let text = footprint.doc.write(ecad_sexpr::Style::Normal);
    let sum = text.split("(checksum \"").nth(1).unwrap().split('"').next().unwrap();
    let board = ecad_sexpr::Doc::parse(format!("(kicad_pcb {text})")).unwrap();
    assert_eq!(embedded_model(&board, "U.step", sum).as_deref(), Some(&step[..]));
    fs::remove_dir_all(folder).unwrap();
}
