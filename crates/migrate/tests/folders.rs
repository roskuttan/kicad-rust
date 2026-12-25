//! Folders as people have them: projects, loose files, libraries, and things that are no use here.

use ecad_import::Compound;
use ecad_library::{Libraries, Places};
use ecad_migrate::{Done, Plan};
use ecad_parts::Store;
use std::fs;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let path = std::env::temp_dir().join(format!("ecad-migrate-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(path.join("old")).unwrap();
        Folder(path)
    }

    /// Writes a file of the old program.
    fn has(&self, path: &str, content: impl AsRef<[u8]>) {
        let path = self.0.join("old").join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    fn look(&self) -> Plan {
        Plan::look(&self.0.join("old"), &|_| true).unwrap()
    }

    fn run(&self) -> Done {
        let store = Store::at(self.0.join("own"));
        self.look().run(&self.0.join("new"), Some(&store), &|_| true).unwrap()
    }

    fn there(&self, path: &str) -> bool {
        self.0.join("new").join(path).is_file()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A sheet of Altium with one resistor, and boxes that lead to other sheets.
fn sheet(part: &str, below: &[&str]) -> String {
    let mut out = "|HEADER=Protel for Windows - Schematic Capture Ascii File Version 5.0\n\
        |RECORD=31|SHEETSTYLE=5\n"
        .to_owned();
    out += &format!(
        "|RECORD=1|LIBREFERENCE=Res|LOCATION.X=300|LOCATION.Y=300|PARTCOUNT=2|CURRENTPARTID=1|UNIQUEID={part}\n\
         |RECORD=2|OWNERINDEX=1|OWNERPARTID=1|PINCONGLOMERATE=26|PINLENGTH=20|LOCATION.X=280|LOCATION.Y=300|DESIGNATOR=1\n\
         |RECORD=34|OWNERINDEX=1|LOCATION.X=300|LOCATION.Y=320|TEXT={part}\n"
    );
    for (i, file) in below.iter().enumerate() {
        out += &format!(
            "|RECORD=15|LOCATION.X=200|LOCATION.Y={}|XSIZE=100|YSIZE=50|UNIQUEID=BOX{i}\n\
             |RECORD=33|OWNERINDEX={}|TEXT={file}\n",
            400 + 60 * i,
            4 + 2 * i
        );
    }
    out
}

/// A board of Altium with one part, which comes from a sheet.
fn board(part: &str, sheet: &str) -> Vec<u8> {
    let record = |text: String| {
        let mut out = (text.len() as u32 + 1).to_le_bytes().to_vec();
        out.extend(text.as_bytes());
        out.push(0);
        out
    };
    let part = format!(
        "|LAYER=TOP|X=500mil|Y=500mil|ROTATION=0|PATTERN=SOT23|SOURCEDESIGNATOR={part}|UNIQUEID=ABCDEFGH|\
         SOURCEHIERARCHICALPATH={sheet}"
    );
    let streams = [
        ("Board6/Header", 1u32.to_le_bytes().to_vec()),
        ("Board6/Data", record("|RECORD=Board|ORIGINX=0mil|ORIGINY=0mil".to_owned())),
        ("Components6/Header", 1u32.to_le_bytes().to_vec()),
        ("Components6/Data", record(part)),
    ];
    Compound::new(streams.map(|(path, data)| (path.to_owned(), data))).write().unwrap()
}

fn project(files: &[&str]) -> String {
    let one = |(i, f): (usize, &&str)| format!("[Document{}]\nDocumentPath={f}\n", i + 1);
    let files: String = files.iter().enumerate().map(one).collect();
    format!("[Design]\nHierarchyMode=0\n{files}")
}

const EAGLE: &str = r#"<?xml version="1.0"?><eagle version="9.6.2"><drawing><layers/>"#;

fn eagle(what: &str) -> String {
    format!("{EAGLE}<{what}></{what}></drawing></eagle>")
}

fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, content) in files {
        zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(content).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn shown(plan: &Plan) -> Vec<(&str, &str)> {
    let designs = plan.designs.iter();
    designs.map(|d| (d.shown.to_str().unwrap(), d.goal.to_str().unwrap())).collect()
}

#[test]
fn every_design_is_there_once() {
    let f = Folder::new("once");
    f.has("Lamp/Lamp.PrjPcb", project(&["Sheets\\Top.SchDoc", "Lamp.PcbDoc", "Panel.PcbDoc"]));
    f.has("Lamp/Lamp.PcbDoc", board("R1", "Top"));
    f.has("Lamp/Panel.PcbDoc", board("R1", "Top"));
    f.has("Lamp/Sheets/Top.SchDoc", sheet("R1", &["Below.SchDoc"]));
    f.has("Lamp/Sheets/Below.SchDoc", sheet("R2", &[]));
    // Sheets without a project. The top one brings the other, and the circle ends somewhere.
    f.has("Loose/Main.SchDoc", sheet("R1", &["A.SchDoc"]));
    f.has("Loose/A.SchDoc", sheet("R2", &["B.SchDoc"]));
    f.has("Loose/B.SchDoc", sheet("R3", &["A.SchDoc"]));
    f.has("Loose/Board.PcbDoc", board("R9", "Other"));
    f.has("clock.brd", eagle("board"));
    f.has("clock.sch", eagle("schematic"));
    f.has("own.sch", "EESchema Schematic File Version 4");
    f.has(".hidden/x.brd", eagle("board"));
    f.has("Radio.dip", "?");
    f.has("Empty.PrjPcb", project(&["Gone.SchDoc"]));
    let plan = f.look();
    assert_eq!(
        shown(&plan),
        [
            ("Lamp/Lamp.PrjPcb", "Lamp"),
            ("Loose/Board.PcbDoc", "Loose/Board"),
            ("Loose/Main.SchDoc", "Loose/Main"),
            ("clock.brd", "clock"),
        ]
    );
    assert_eq!((plan.own.len(), plan.unreadable.len()), (1, 1));
    assert_eq!(plan.others["DipTrace"], [Path::new("Radio.dip")]);

    let done = f.run();
    assert_eq!(done.projects().count(), 4, "{done}");
    for file in ["Lamp/Lamp.kicad_pcb", "Lamp/Panel/Panel.kicad_pcb", "Lamp/Panel/Panel.kicad_sch"]
    {
        assert!(f.there(file), "{file}: {done}");
    }
    assert!(f.there("Loose/Main/Main.kicad_sch") && f.there("clock/clock.kicad_pcb"));
    let notes = fs::read_to_string(f.0.join("new/import-notes.txt")).unwrap();
    assert!(notes.contains("Files of DipTrace, which cannot be brought over yet: Radio.dip"));
    assert!(notes.contains("Lamp/Lamp.kicad_pro, from Lamp/Lamp.PrjPcb (Altium Designer)"));
    assert!(notes.contains("names is there: Empty.PrjPcb"), "{notes}");
}

#[test]
fn a_damaged_design_does_not_end_the_others() {
    let f = Folder::new("damaged");
    f.has("a/Good.SchDoc", sheet("R1", &[]));
    f.has("b/Bad.PcbDoc", "nothing");
    let done = f.run();
    let results: Vec<bool> = done.designs.iter().map(|(_, r)| r.is_ok()).collect();
    assert_eq!(results, [true, false]);
    assert!(!f.0.join("new/b").exists());
    assert!(format!("{done}").contains("The file cannot be read"), "{done}");
    // The folder with the results is not used twice.
    assert!(f.look().run(&f.0.join("new"), None, &|_| true).is_err());
}

#[test]
fn a_zip_is_like_a_folder() {
    let f = Folder::new("zip");
    let list = project(&["Top.SchDoc"]);
    let top = sheet("R1", &[]);
    let files = [("Lamp/Lamp.PrjPcb", list.as_bytes()), ("Lamp/Top.SchDoc", top.as_bytes())];
    let outside = [files[0], files[1], ("../../evil.brd", b"x".as_slice())];
    f.has("backup/2019.zip", zip(&outside));
    f.has("pictures.zip", zip(&[("a.png", b"x")]));
    let plan = f.look();
    assert_eq!(shown(&plan), [("backup/2019/Lamp/Lamp.PrjPcb", "backup/2019/Lamp")]);
    assert!(!f.0.join("evil.brd").exists());
    let unpacked = plan.designs[0].file.clone();
    assert!(unpacked.is_file());
    drop(plan);
    assert!(!unpacked.exists());

    // By itself.
    let file = f.0.join("old/backup/2019.zip");
    assert!(
        ecad_migrate::is_packed(&file) && !ecad_migrate::is_packed(&f.0.join("old/pictures.zip"))
    );
    let plan = Plan::look(&file, &|_| true).unwrap();
    assert_eq!(shown(&plan), [("Lamp/Lamp.PrjPcb", "Lamp")]);
    let place = ecad_migrate::place_for(&file, None);
    assert_eq!(place, f.0.canonicalize().unwrap().join("old/backup/2019 (imported)"));
    assert_eq!(plan.run(&place, None, &|_| true).unwrap().projects().count(), 1);
}

const RES: &[u8] = include_bytes!("../../parts/tests/data/Res.SchLib");
const PAD: &[u8] = include_bytes!("../../parts/tests/data/Res.PcbLib");

#[test]
fn libraries_keep_their_names_and_find_each_other() {
    let f = Folder::new("libraries");
    f.has("Lib/Symbols.SchLib", RES);
    f.has("Lib/Footprints.PcbLib", PAD);
    // The same once more, and one that is called like a library that everybody has.
    f.has("Output/Symbols.SchLib", RES);
    f.has("Other/Device.SchLib", RES);
    // A file for each part.
    for name in ["A", "B", "C"] {
        f.has(&format!("Single/{name}.SchLib"), RES);
    }
    let done = f.run();
    let names: Vec<(&str, usize, usize)> =
        done.new_libraries().map(|l| (&*l.name, l.symbols, l.footprints)).collect();
    let all = [("Footprints", 0, 1), ("Symbols", 1, 0), ("My_Device", 1, 0), ("Single", 1, 0)];
    assert_eq!(names, all, "{done}");
    let copy = done.libraries.iter().find(|l| l.copy_of.is_some()).unwrap();
    assert_eq!(copy.copy_of.as_deref(), Some(Path::new("Lib/Symbols.SchLib")));

    let places = Places { own: f.0.join("own"), built_in: true, ..Places::default() };
    let there = Libraries::with(&places);
    for name in ["Symbols:Res", "My_Device:Res", "Single:Res"] {
        let symbol = there.symbol(name).unwrap().doc.write(Default::default());
        assert!(symbol.contains("\"Footprints:Pad_One\""), "{name}: {symbol}");
    }
    assert!(there.footprint("Footprints:Pad_One").is_ok());
    // Those of the program are still there.
    assert!(there.symbol("Device:R").is_ok());

    // Once more, nothing is there twice.
    let store = Store::at(f.0.join("own"));
    f.look().run(&f.0.join("again"), Some(&store), &|_| true).unwrap();
    let files = fs::read_dir(f.0.join("own/Symbols.kicad_symdir")).unwrap().count();
    assert_eq!((files, Libraries::with(&places).symbols.len()), (1, there.symbols.len()));
}

/// EasyEDA exports the schematic and the board one by one.
#[test]
fn halves_of_a_design_find_each_other() {
    let f = Folder::new("halves");
    let part = |name: &str| {
        format!(
            "LIB~400~300~package`R`~0~0~g~1~0~0#@$TEXT~P~400~290~0.6~0~none~3~~5~{name}~M 0 0~~t"
        )
    };
    let sch = |name: &str| {
        let part = format!(
            "LIB~400~300~package`R`~0~0~g~1~0~0#@$T~P~400~290~0~#000080~Arial~~~~~comment~{name}~1~start~t~0~"
        );
        format!(
            r#"{{"editorVersion": "6.5", "docType": "5", "title": "Lamp", "schematics": [{{"docType": "1", "title": "Sheet_1",
            "dataStr": {{"head": {{"docType": "1"}}, "shape": ["{part}"]}}}}]}}"#
        )
    };
    let pcb = |name: &str| {
        format!(
            r#"{{"head": {{"docType": "3"}}, "shape": ["{}", "HOLE~10~10~3~h~0"]}}"#,
            part(name)
        )
    };
    f.has("PCB_PCB_Lamp_2023-09-02.json", pcb("R1"));
    f.has("SCH_Lamp_2023-09-02.json", sch("R1"));
    // Of the same name, but not the same parts.
    f.has("PCB_Clock_2023-09-02.json", pcb("R1"));
    f.has("SCH_Clock_2023-09-02.json", sch("U7"));
    f.has("package.json", r#"{"name": "something else"}"#);
    let plan = f.look();
    assert_eq!(
        shown(&plan),
        [
            ("PCB_Clock_2023-09-02.json", "Clock"),
            ("PCB_PCB_Lamp_2023-09-02.json", "Lamp"),
            ("SCH_Clock_2023-09-02.json", "Clock 2"),
        ]
    );
    f.run();
    assert!(f.there("Lamp/Lamp.kicad_pcb") && f.there("Lamp/Lamp.kicad_sch"));
}

#[test]
fn it_can_be_stopped() {
    let f = Folder::new("stop");
    f.has("a.SchDoc", sheet("R1", &[]));
    let stopped = Plan::look(&f.0.join("old"), &|_| false).unwrap_err();
    assert_eq!(stopped.kind(), std::io::ErrorKind::Interrupted);
    let stopped = f.look().run(&f.0.join("new"), None, &|_| false).unwrap_err();
    assert_eq!(stopped.kind(), std::io::ErrorKind::Interrupted);
}
