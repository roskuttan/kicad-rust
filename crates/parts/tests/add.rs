//! Downloads as part sites give them, and what is in the library afterwards.

use ecad_library::{Libraries, Places};
use ecad_parts::{Found, Same, Store};
use std::io::{Cursor, Write};
use std::path::PathBuf;

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let path = std::env::temp_dir().join(format!("ecad-parts-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Folder(path)
    }

    fn libraries(&self) -> Libraries {
        Libraries::with(&Places { own: self.0.clone(), ..Places::default() })
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn zip(files: &[(&str, &str)]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for (name, text) in files {
        zip.start_file(*name, options).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn symbol(name: &str, footprint: &str, pins: &[u32]) -> String {
    let mut text = format!(
        "(kicad_symbol_lib (version 20211014) (generator site) (symbol \"{name}\" (in_bom yes) \
         (on_board yes) (property \"Reference\" \"U\" (id 0) (at 0 0 0) (effects (font (size 1.27 1.27)))) \
         (property \"Footprint\" \"{footprint}\" (id 2) (at 0 0 0) (effects (font (size 1.27 1.27)) hide)) \
         (symbol \"{name}_1_1\""
    );
    for n in pins {
        text += &format!(
            "(pin input line (at 0 {n} 0) (length 2.54) (name \"P{n}\" (effects (font (size 1.27 1.27)))) \
             (number \"{n}\" (effects (font (size 1.27 1.27)))))"
        );
    }
    text + ")))"
}

fn footprint(name: &str, model: &str) -> String {
    let model = if model.is_empty() {
        String::new()
    } else {
        format!(
            "(model \"{model}\" (offset (xyz 0 0 1)) (scale (xyz 1 1 1)) (rotate (xyz 0 0 90)))"
        )
    };
    format!(
        "(module \"{name}\" (layer F.Cu) (pad 1 smd rect (at 0 0) (size 1 1) (layers F.Cu)) \
         (pad 2 smd rect (at 2 0) (size 1 1) (layers F.Cu)) {model})"
    )
}

const OLD: &str = "EESchema-LIBRARY Version 2.3\n#encoding utf-8\n#SITE\nDEF ABC-1/X U 0 30 Y Y 1 F N\n\
    F0 \"U\" 0 100 50 H V L CNN\nF1 \"ABC-1/X\" 0 200 50 H V L CNN\nF2 \"SOT95\" 0 0 50 H I L CNN\n\
    F3 \"http://a.b/c.pdf\" 0 0 50 H I L CNN \"Datasheet\"\nF4 \"Two pins\" 0 0 50 H I L CNN \"Description\"\n\
    F5 \"ACME \\\"Inc\\\"\" 0 0 50 H I L CNN \"Manufacturer_Name\"\nDRAW\nX ~EN 1 0 0 200 R 50 50 0 0 I\n\
    X OUT 2 0 -100 200 R 50 50 0 0 O\nP 5 0 1 6 200 100 600 100 600 -200 200 -200 200 100 N\nENDDRAW\nENDDEF\n#\n#End Library\n";

#[test]
fn a_zip_becomes_a_part() {
    let folder = Folder::new("zip");
    let bytes = zip(&[
        ("LIB_ABC/how-to-import.htm", "<html>"),
        ("LIB_ABC/__MACOSX/._ABC.kicad_sym", "junk"),
        ("LIB_ABC/KiCad/ABC.kicad_sym", &symbol("ABC", "SOT95", &[1, 2, 3])),
        ("LIB_ABC/KiCad/SOT95.kicad_mod", &footprint("SOT95", "ABC.stp")),
        ("LIB_ABC/3D/ABC.stp", "ISO-10303-21;"),
        ("LIB_ABC/Altium/ABC.SchLib", "other"),
    ]);
    let mut found = Found::default();
    found.add("LIB_ABC.zip", &bytes);
    assert_eq!(found.left_out.len(), 1, "{:?}", found.left_out);
    let store = Store::at(&folder.0);
    let added = store.add(&found, Same::KeepBoth).unwrap();
    assert_eq!(added.len(), 1);
    assert_eq!(added[0].symbol.as_deref(), Some("My_Parts:ABC"));
    assert_eq!(added[0].footprint.as_deref(), Some("My_Parts:SOT95"));
    assert_eq!(added[0].without_pad, ["3"]);
    assert!(!added[0].was_there);

    let libraries = folder.libraries();
    let info = libraries.symbols[0].symbol_infos().unwrap().remove(0).1;
    assert_eq!((info.footprint.as_str(), info.pins), ("My_Parts:SOT95", 3));
    let doc = libraries.footprint("My_Parts:SOT95").unwrap().doc;
    let model = doc.find(doc.root(), "model").unwrap();
    let path = doc.text(doc.arg(model, 0).unwrap()).into_owned();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "ISO-10303-21;");
    assert!(doc.write(Default::default()).contains("(xyz 0 0 90)"));

    // The same file once more changes nothing.
    let again = store.add(&found, Same::KeepBoth).unwrap();
    assert!(again[0].was_there);
    assert_eq!(folder.libraries().symbols[0].symbol_infos().unwrap().len(), 1);
}

#[test]
fn old_files_work_and_new_ones_win() {
    let folder = Folder::new("old");
    let mut found = Found::default();
    let files =
        [("a/ABC.lib", OLD), ("a/SOT95.kicad_mod", &footprint("SOT95", "")), ("b/x.STEP", "S")];
    found.add("a.zip", &zip(&files));
    let added = Store::at(&folder.0).add(&found, Same::KeepBoth).unwrap();
    assert_eq!(added[0].symbol.as_deref(), Some("My_Parts:ABC-1/X"));
    assert_eq!(added[0].models.len(), 1);
    let library = &folder.libraries().symbols[0];
    let (name, info) = library.symbol_infos().unwrap().remove(0);
    assert_eq!(info.description, "Two pins");
    assert_eq!(info.datasheet, "http://a.b/c.pdf");
    let text = library.symbol(&name).unwrap().doc.write(Default::default());
    assert!(text.contains("ACME \\\"Inc\\\"") && text.contains("~{EN}"), "{text}");
    // A symbol in the new format of the same name stands in for the old one.
    found.add("ABC.kicad_sym", symbol("ABC-1/X", "", &[1, 2]).as_bytes());
    assert_eq!(found.symbols.len(), 1);
    assert!(!found.symbols["ABC-1/X"].write(Default::default()).contains("ACME"));
}

#[test]
fn another_part_of_the_same_name_is_kept_unless_told() {
    let folder = Folder::new("same");
    let store = Store::at(&folder.0);
    let part = |pins: &[u32]| {
        let mut found = Found::default();
        found.add("X.kicad_sym", symbol("X", "Package_SO:SOIC-8", pins).as_bytes());
        found
    };
    store.add(&part(&[1, 2]), Same::KeepBoth).unwrap();
    let second = store.add(&part(&[1, 2, 3]), Same::KeepBoth).unwrap();
    assert_eq!(second[0].symbol.as_deref(), Some("My_Parts:X_2"));
    // A footprint of another library stays.
    assert_eq!(second[0].footprint.as_deref(), Some("Package_SO:SOIC-8"));
    let pins = |name: &str| {
        let all = folder.libraries().symbols[0].symbol_infos().unwrap();
        all.into_iter().find(|(n, _)| n == name).map(|(_, i)| i.pins)
    };
    assert_eq!((pins("X"), pins("X_2")), (Some(2), Some(3)));
    store.add(&part(&[1, 2, 3, 4]), Same::Replace).unwrap();
    assert_eq!(pins("X"), Some(4));
}

#[test]
fn bad_files_do_no_harm() {
    let folder = Folder::new("bad");
    let mut found = Found::default();
    found.add("cut.zip", &zip(&[("a.kicad_sym", "(")])[..30]);
    found.add("a.kicad_sym", b"(kicad_symbol_lib (symbol");
    found.add("b.kicad_mod", b"(kicad_pcb)");
    found.add("c.lib", b"EESchema-LIBRARY Version 2.4\nDEF X U 0 40\nDRAW\nX A 1 a b\nENDDEF\n");
    found.add("d.lib", b".subckt x 1 2\n.ends");
    assert!(found.is_empty());
    assert_eq!(found.left_out.len(), 5, "{:?}", found.left_out);
    // A name cannot lead out of the folder.
    found.add("e.kicad_sym", symbol("../../evil", "", &[1]).as_bytes());
    found.add("../../../f.kicad_mod", footprint("f", "").as_bytes());
    let store = Store::at(folder.0.join("own"));
    store.add(&found, Same::KeepBoth).unwrap();
    assert_eq!(std::fs::read_dir(&folder.0).unwrap().count(), 1);
    assert_eq!(std::fs::read_dir(folder.0.join("own")).unwrap().count(), 2);
}

/// A resistor with one pin and its footprint, as libraries of Altium.
const FOREIGN: [(&str, &[u8]); 2] = [
    ("Res.SchLib", include_bytes!("data/Res.SchLib")),
    ("Res.PcbLib", include_bytes!("data/Res.PcbLib")),
];

#[test]
fn libraries_of_altium_become_parts() {
    let folder = Folder::new("altium");
    let mut found = Found::default();
    FOREIGN.iter().for_each(|(name, bytes)| found.add(name, bytes));
    assert!(found.left_out.is_empty(), "{:?}", found.left_out);
    let added = Store::at(&folder.0).add(&found, Same::KeepBoth).unwrap();
    let names: Vec<_> = added.iter().map(|a| (&*a.name, a.footprint.as_deref())).collect();
    assert_eq!(names, [("My_Parts:Res", Some("My_Parts:Pad_One"))]);
    assert!(folder.libraries().footprint("My_Parts:Pad_One").is_ok());
}

/// A sensor in two packages, as a library of Eagle.
const EAGLE: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<!DOCTYPE eagle SYSTEM "eagle.dtd">
<eagle version="9.6.2"><drawing><layers>
<layer number="1" name="Top" color="4" fill="1" visible="yes" active="yes"/>
<layer number="94" name="Symbols" color="4" fill="1" visible="yes" active="yes"/>
</layers><library><packages>
<package name="WIDE"><smd name="1" x="-2" y="0" dx="1" dy="1" layer="1"/><smd name="2" x="2" y="0" dx="1" dy="1" layer="1"/></package>
<package name="SLIM"><smd name="1" x="-1" y="0" dx="1" dy="1" layer="1"/><smd name="2" x="1" y="0" dx="1" dy="1" layer="1"/></package>
</packages><symbols><symbol name="S">
<wire x1="-5.08" y1="0" x2="5.08" y2="0" width="0.254" layer="94"/>
<pin name="A" x="-10.16" y="0" length="middle"/><pin name="B" x="10.16" y="0" length="middle" rot="R180"/>
</symbol></symbols><devicesets><deviceset name="GAUGE-" prefix="U"><gates><gate name="G$1" symbol="S" x="0" y="0"/></gates><devices>
<device name="W" package="WIDE"><connects><connect gate="G$1" pin="A" pad="1"/><connect gate="G$1" pin="B" pad="2"/></connects><technologies><technology name=""/></technologies></device>
<device name="S" package="SLIM"><connects><connect gate="G$1" pin="A" pad="2"/><connect gate="G$1" pin="B" pad="1"/></connects><technologies><technology name=""/></technologies></device>
</devices></deviceset></devicesets></library></drawing></eagle>"#;

#[test]
fn libraries_of_eagle_become_parts() {
    let folder = Folder::new("eagle");
    let mut found = Found::default();
    found.add("sensors.lbr", EAGLE.as_bytes());
    assert!(found.left_out.is_empty(), "{:?}", found.left_out);
    let added = Store::at(&folder.0).add(&found, Same::KeepBoth).unwrap();
    let mut names: Vec<_> = added.iter().map(|a| (&*a.name, a.footprint.as_deref())).collect();
    names.sort();
    let all =
        [("My_Parts:GAUGE-S", Some("My_Parts:SLIM")), ("My_Parts:GAUGE-W", Some("My_Parts:WIDE"))];
    assert_eq!(names, all);
    assert!(folder.libraries().footprint("My_Parts:SLIM").is_ok());
}

/// Nothing is lost when two libraries have other parts of the same names.
#[test]
fn libraries_with_the_same_names_are_both_kept() {
    let folder = Folder::new("same-names");
    let mut found = Found::default();
    let other = EAGLE.replace("x=\"-1\" y=\"0\" dx=\"1\"", "x=\"-1.5\" y=\"0\" dx=\"1\"");
    found.add("sensors.lbr", EAGLE.as_bytes());
    found.add("others.lbr", other.as_bytes());
    found.add("copy.lbr", EAGLE.as_bytes());
    let added = Store::at(&folder.0).add(&found, Same::KeepBoth).unwrap();
    let mut names: Vec<_> = added.iter().map(|a| (&*a.name, a.footprint.as_deref())).collect();
    names.sort();
    let all = [
        ("My_Parts:GAUGE-S", Some("My_Parts:SLIM")),
        ("My_Parts:GAUGE-S_2", Some("My_Parts:SLIM_2")),
        ("My_Parts:GAUGE-W", Some("My_Parts:WIDE")),
    ];
    assert_eq!(names, all);
}

#[test]
fn files_of_kicad_in_a_zip_win_over_those_of_others() {
    let own = [
        ("KiCad/ABC.kicad_sym", symbol("ABC", "SOT95", &[1, 2]).into_bytes()),
        ("KiCad/SOT95.kicad_mod", footprint("SOT95", "").into_bytes()),
    ];
    let [symbols, footprints] = FOREIGN.map(|(name, bytes)| (name, bytes.to_vec()));
    let pack = |files: &[(&str, Vec<u8>)]| {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, bytes) in files {
            zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap().into_inner()
    };
    // Whatever comes first in it.
    let both = [symbols.clone(), own[0].clone(), own[1].clone(), footprints];
    let mut found = Found::default();
    found.add("both.zip", &pack(&both));
    assert!(found.symbols.keys().eq(["ABC"]) && found.footprints.keys().eq(["SOT95"]));
    // Another download has nothing to do with that one.
    found.add("other.zip", &pack(&[symbols]));
    assert!(found.symbols.keys().eq(["ABC", "Res"]));
}

#[test]
fn a_library_of_easyeda_pro_is_one_file() {
    let line = |kind: &str, id: &str, values: &str| {
        format!("{{\"type\":\"{kind}\",\"id\":\"{id}\"}}||{values}|\n")
    };
    let head = |kind: &str, id: &str, about: &str| {
        let document = format!("{{\"docType\":\"{kind}\",\"uuid\":\"{id}\"}}");
        line("DOCHEAD", "", &document) + &line("META", "META", about)
    };
    let pad = |number: u32, x: i32| {
        let shape = r#""defaultPad":{"padType":"RECT","width":30,"height":30}"#;
        let place = format!(r#""layerId":1,"num":"{number}","centerX":{x},"centerY":0"#);
        line("PAD", &format!("e{number}"), &format!("{{{place},{shape}}}"))
    };
    let parts = [
        head("DEVICE", "d", r#"{"title":"RC0603","attributes":{"Symbol":"s","Footprint":"f"}}"#),
        head("SYMBOL", "s", r#"{"title":"R","docType":2}"#),
        line("PART", "R.1", "{}"),
        line("PIN", "p", r#"{"x":0,"y":0,"length":10,"rotation":0}"#),
        line("ATTR", "n", r#"{"parentId":"p","key":"NUMBER","value":"1"}"#),
        head("FOOTPRINT", "f", r#"{"title":"R0603"}"#),
        pad(1, -30),
        pad(2, 30),
    ];
    let library = zip(&[("device2.json", "{}"), ("Mine.elibu", &parts.concat())]);
    let mut found = Found::default();
    found.add("Mine.elibz2", &library);
    let parts = found.parts();
    assert_eq!((parts.len(), parts[0].footprint.as_deref()), (1, Some("R0603")));
    assert_eq!(parts[0].symbol.as_deref(), Some("RC0603"));
    // The same in a zip with something else.
    let mut outer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let files = [("Read me.txt", b"Hello".to_vec()), ("Parts/Mine.elibz2", library)];
    for (name, content) in files {
        outer.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        outer.write_all(&content).unwrap();
    }
    let mut again = Found::default();
    again.add("all.zip", &outer.finish().unwrap().into_inner());
    assert!(again.symbols.keys().eq(["RC0603"]) && again.footprints.keys().eq(["R0603"]));
}
