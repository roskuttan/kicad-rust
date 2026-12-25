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
