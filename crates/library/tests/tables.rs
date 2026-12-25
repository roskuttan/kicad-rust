use ecad_library::{Libraries, LibraryError, Places, Scope};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let path = std::env::temp_dir().join(format!("ecad-library-{name}-{}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        Folder(path)
    }

    fn write(&self, name: &str, text: &str) {
        let path = self.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn places(&self) -> Places {
        Places {
            project: self.0.join("project"),
            settings: self.0.join("settings"),
            installed: self.0.join("share"),
            variables: HashMap::from([(
                "MY_PARTS".to_owned(),
                self.0.join("mine").display().to_string(),
            )]),
            own: PathBuf::new(),
            built_in: false,
        }
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn the_project_comes_before_the_user() {
    let f = Folder::new("order");
    f.write(
        "project/fp-lib-table",
        r#"(fp_lib_table (version 7)
          (lib (name "A")(type "KiCad")(uri "$(KIPRJMOD)/a.pretty")(options "")(descr "ours"))
          (lib (name "Off")(type "KiCad")(uri "${KIPRJMOD}/a.pretty")(options "")(descr "")(disabled))
          (lib (name "Lost")(type "KiCad")(uri "${NOBODY_KNOWS}/a.pretty")(options "")(descr "")))"#,
    );
    f.write(
        "settings/fp-lib-table",
        r#"(fp_lib_table (version 7)
          (lib (name "A")(type "KiCad")(uri "/nowhere")(options "")(descr "theirs"))
          (lib (name "More")(type "Table")(uri "${MY_PARTS}/table")(options "")(descr ""))
          (lib (name "Std")(type "KiCad")(uri "${KICAD6_FOOTPRINT_DIR}/Std.pretty")(options "")(descr ""))
          (lib (name "Bird")(type "Eagle")(uri "/bird.lbr")(options "")(descr "")))"#,
    );
    f.write(
        "mine/table",
        r#"(fp_lib_table (lib (name "Mine")(type "KiCad")(uri "${MY_PARTS}/m.pretty")(options "")(descr "")))"#,
    );
    f.write("project/a.pretty/R 1.kicad_mod", r#"(footprint "R 1" (layer "F.Cu"))"#);
    f.write("project/a.pretty/bad.kicad_mod", "(footprint");
    f.write("project/a.pretty/notes.txt", "");
    f.write("mine/m.pretty/C.kicad_mod", "(module C (layer F.Cu))");
    f.write("share/footprints/Std.pretty/D.kicad_mod", r#"(footprint "D" (layer "F.Cu"))"#);

    let l = Libraries::with(&f.places());
    assert!(l.warnings.is_empty(), "{:?}", l.warnings);
    let names: Vec<_> = l.footprints.iter().map(|l| (l.name.as_str(), l.scope)).collect();
    use Scope::{Project, User};
    assert_eq!(
        names,
        [
            ("A", Project),
            ("Off", Project),
            ("Lost", Project),
            ("Mine", User),
            ("Std", User),
            ("Bird", User)
        ]
    );
    assert_eq!(l.footprints[0].footprint_names().unwrap(), ["R 1", "bad"]);
    for id in ["A:R 1", "Mine:C", "Std:D"] {
        assert_eq!(l.footprint(id).unwrap().id, id);
    }
    let fails = |id: &str| l.footprint(id).unwrap_err();
    assert!(matches!(fails("R 1"), LibraryError::NoLibrary(_)));
    assert!(matches!(fails("Z:R 1"), LibraryError::UnknownLibrary(_)));
    assert!(matches!(fails("Off:R 1"), LibraryError::Disabled(_)));
    assert!(matches!(fails("Lost:R 1"), LibraryError::File(..)));
    assert!(matches!(fails("A:R 2"), LibraryError::NotFound { .. }));
    assert!(matches!(fails("A:../a.pretty/R 1"), LibraryError::NotFound { .. }));
    assert!(matches!(fails("A:bad"), LibraryError::Syntax(..)));
    assert!(matches!(fails("Bird:R 1"), LibraryError::Unsupported { .. }));
}

#[test]
fn a_circle_of_tables_ends() {
    let f = Folder::new("circle");
    f.write(
        "project/fp-lib-table",
        r#"(fp_lib_table (lib (name "Me")(type "Table")(uri "${KIPRJMOD}/fp-lib-table")(options "")(descr "")))"#,
    );
    let l = Libraries::with(&f.places());
    assert!(l.footprints.is_empty());
    assert_eq!(l.warnings.len(), 1);
}

const SYMBOLS: &str = r#"(kicad_symbol_lib (version 20241209) (generator "test")
  (symbol "Base" (exclude_from_sim no) (in_bom yes) (on_board yes)
    (property "Reference" "U" (at 0 0 0)) (property "Value" "Base" (at 0 0 0))
    (property "Footprint" "Lib:Old" (at 0 0 0)) (property "Datasheet" "~" (at 0 0 0))
    (property "Description" "The first" (at 0 0 0)) (property "ki_fp_filters" "SO*" (at 0 0 0))
    (symbol "Base_1_1" (pin input line (at 0 0 0) (length 1) (name "A") (number "1")))
    (symbol "Base_2_1" (pin input line (at 0 0 0) (length 1) (name "B") (number "2"))))
  (symbol "Middle" (extends "Base")
    (property "Value" "Middle" (at 1 0 0)) (property "Footprint" "" (at 0 0 0)) (property "Maker" "M" (at 0 0 0)))
  (symbol "Top{slash}1" (extends "Middle")
    (property "Value" "Top" (at 2 0 0)) (property "Description" "The last" (at 0 0 0)))
  (symbol "Lost" (extends "Nobody") (property "Value" "Lost" (at 0 0 0))))"#;

#[test]
fn symbols_take_what_they_lack_from_others() {
    let f = Folder::new("symbols");
    f.write(
        "project/sym-lib-table",
        r#"(sym_lib_table (version 7)
          (lib (name "One")(type "KiCad")(uri "${KIPRJMOD}/one.kicad_sym")(options "")(descr ""))
          (lib (name "Many")(type "KiCad")(uri "${KIPRJMOD}/many")(options "")(descr "")))"#,
    );
    f.write("project/one.kicad_sym", SYMBOLS);
    let (base, rest) = SYMBOLS.split_once("  (symbol \"Middle\"").unwrap();
    f.write("project/many/Base.kicad_sym", &format!("{base})"));
    let head = "(kicad_symbol_lib (version 20241209) (generator \"test\")\n  (symbol \"Middle\"";
    f.write("project/many/rest.kicad_sym", &format!("{head}{rest}"));
    let libraries = Libraries::with(&f.places());
    for library in ["One", "Many"] {
        let s = libraries.symbol(&format!("{library}:Top{{slash}}1")).unwrap();
        let doc = &s.doc;
        let symbol = doc.find(doc.root(), "symbol").unwrap();
        let fields: Vec<(String, String)> = doc
            .find_all(symbol, "property")
            .map(|p| [0, 1].map(|i| doc.text(doc.arg(p, i).unwrap()).into_owned()).into())
            .collect();
        let value = |name: &str| fields.iter().find(|f| f.0 == name).map(|f| f.1.as_str());
        assert_eq!(value("Reference"), Some("U"));
        assert_eq!(value("Value"), Some("Top"));
        assert_eq!(value("Footprint"), Some("Lib:Old"));
        assert_eq!(value("Maker"), Some("M"));
        assert_eq!(value("Description"), Some("The last"));
        let parts: Vec<_> = doc
            .find_all(symbol, "symbol")
            .map(|p| doc.text(doc.arg(p, 0).unwrap()).into_owned())
            .collect();
        assert_eq!(parts, ["Top{slash}1_1_1", "Top{slash}1_2_1"]);
        assert!(doc.find(symbol, "extends").is_none());

        let all =
            libraries.symbols.iter().find(|l| l.name == library).unwrap().read_symbols().unwrap();
        assert_eq!(all.names().count(), 4);
        let info = all.info("Top/1").unwrap();
        assert_eq!((info.name.as_str(), info.units, info.pins), ("Top/1", 2, 2));
        assert_eq!((info.based_on.as_deref(), info.datasheet.as_str()), (Some("Middle"), ""));
        assert_eq!(info.footprint_filters, ["SO*"]);
        assert!(
            matches!(all.symbol("Lost"), Err(LibraryError::NotFound { name, .. }) if name == "Nobody")
        );
    }
}

#[test]
fn a_file_named_without_a_folder_is_in_this_one() {
    let here = std::path::absolute(".").unwrap();
    assert_eq!(Places::of_user("".as_ref()).project, here);
}

#[test]
fn own_libraries_stand_in_for_those_of_kicad() {
    let f = Folder::new("built-in");
    f.write(
        "project/fp-lib-table",
        r#"(fp_lib_table (version 7)
          (lib (name "Package_SO")(type "KiCad")(uri "${KICAD9_FOOTPRINT_DIR}/Package_SO.pretty")(options "")(descr ""))
          (lib (name "Package_DIP")(type "KiCad")(uri "${KIPRJMOD}/a.pretty")(options "")(descr ""))
          (lib (name "LED_SMD")(type "KiCad")(uri "${KICAD9_FOOTPRINT_DIR}/LED_SMD.pretty")(options "")(descr "")(disabled)))"#,
    );
    f.write("project/a.pretty/Mine.kicad_mod", r#"(footprint "Mine" (layer "F.Cu"))"#);
    f.write(
        "share/footprints/Package_SO.pretty/Old.kicad_mod",
        r#"(footprint "Old" (layer "F.Cu"))"#,
    );
    let l = Libraries::with(&Places { built_in: true, ..f.places() });
    assert!(l.footprint("Package_SO:SOIC-8_3.9x4.9mm_P1.27mm").is_ok());
    // One that the project changed stays its own, and what is turned off stays off.
    assert!(l.footprint("Package_DIP:Mine").is_ok());
    assert!(matches!(l.footprint("LED_SMD:LED_0603_1608Metric"), Err(LibraryError::Disabled(_))));
    // Without a table, everything is there.
    assert!(l.symbol("Device:R").is_ok());
}

/// A folder is read file by file, with the same result as all at once.
#[test]
fn folders_of_symbols_are_read_in_pieces() {
    let f = Folder::new("pieces");
    let own = f.0.join("own").join("My_Parts.kicad_symdir");
    std::fs::create_dir_all(&own).unwrap();
    let file = |name: &str, inside: &str| {
        let text = format!("(kicad_symbol_lib (version 20241209) (symbol \"{name}\" {inside}))");
        std::fs::write(own.join(format!("{name}.kicad_sym")), text).unwrap();
    };
    let field = |name: &str, text: &str| format!("(property \"{name}\" \"{text}\" (at 0 0 0))");
    let pin =
        "(symbol \"BASE_1_1\" (pin input line (at 0 0 0) (length 1) (name \"A\") (number \"1\")))";
    file("BASE", &format!("{} {pin}", field("Reference", "U")));
    file("SECOND", &format!("(extends \"BASE\") {}", field("Description", "Second")));
    file("THIRD", &format!("(extends \"SECOND\") {}", field("Datasheet", "http://a.b")));
    file("ORPHAN", "(extends \"NOBODY\")");
    let l = Libraries::with(&Places { own: f.0.join("own"), ..f.places() });
    let library = l.symbols.iter().find(|l| l.name == "My_Parts").unwrap();
    let infos = library.symbol_infos().unwrap();
    let names: Vec<&str> = infos.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["BASE", "SECOND", "THIRD"]);
    let whole = library.read_symbols().unwrap();
    for (name, info) in &infos {
        assert_eq!(*info, whole.info(name).unwrap());
        let (one, all) = (library.symbol(name).unwrap(), whole.symbol(name).unwrap());
        assert!(one.doc.same_tokens(&all.doc), "{name}");
        assert_eq!(one.id, all.id);
    }
    assert_eq!((infos[2].1.pins, infos[2].1.description.as_str()), (1, "Second"));
    assert!(library.symbol("ORPHAN").is_err());
    assert!(library.symbol("NOBODY").is_err());
}
