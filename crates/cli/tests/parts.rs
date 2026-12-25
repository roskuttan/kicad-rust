//! Adds, makes and finds parts from the command line.

use std::path::{Path, PathBuf};
use std::process::Command;

struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// What `ecad parts` prints, and what it says beside that.
fn parts(home: &Path, words: &[&str]) -> (bool, String, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ecad"));
    command.arg("parts").args(words).current_dir(home);
    // Where own parts are kept on each system.
    command.env("HOME", home).env("XDG_DATA_HOME", home).env("APPDATA", home);
    let out = command.output().unwrap();
    let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
    (out.status.success(), text(&out.stdout), text(&out.stderr))
}

#[test]
fn a_part_from_a_datasheet_is_found_again() {
    let home = std::env::temp_dir().join(format!("ecad-cli-parts-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    let home = Folder(home);
    let home = home.0.as_path();
    let table = "Pin\tName\tType\n1\tVIN\tP\n2\tGND\tP\n3\tFLUX\tI\n4\tOUT\tO\nEP\tGND\tP\n";
    std::fs::write(home.join("pins.txt"), table).unwrap();
    let made = [
        "make",
        "ZQX4711",
        "--pins",
        "pins.txt",
        "--description",
        "Flux gate",
        "--package",
        "WSON",
        "pins=4",
        "body=2x2",
        "lead=0.3",
        "width=0.25",
        "pitch=0.65",
        "pad=1x1.2",
        "height=0.8",
    ];
    let (ok, out, err) = parts(home, &made);
    assert!(ok && err.is_empty(), "{err}");
    assert!(out.starts_with("My_Parts:ZQX4711  with My_Parts:WSON-4-1EP_2x2mm"), "{out}");
    assert!(!out.contains("without"), "{out}");

    let (ok, out, _) = parts(home, &["find", "zqx4711"]);
    assert!(ok);
    assert_eq!(out, "My_Parts:ZQX4711\tFlux gate\n");
    // From inside the program.
    let (_, out, _) = parts(home, &["find", "ne555p"]);
    assert!(out.starts_with("Timer:NE555P\t"), "{out}");
    let (_, out, _) = parts(home, &["find", "--footprints", "soic-8_3.9x4.9"]);
    assert!(out.starts_with("Package_SO:SOIC-8_3.9x4.9mm_P1.27mm\t"), "{out}");

    let (ok, _, err) = parts(home, &["make", "X", "--package", "QFN", "pins=50"]);
    assert!(!ok && err.starts_with("error: pins: Four equal sides"), "{err}");
    // Three pins, one of them alone at its side.
    let sizes = "pins=3 body=1.6x2.9 span=2.8 lead=0.3..0.6 width=0.3..0.5 pitch=0.95";
    let mut three = vec!["make", "X", "--package", "SOT-23"];
    three.extend(sizes.split(' '));
    let (ok, out, err) = parts(home, &three);
    assert!(ok && out.contains("SOT-23-3_1.6x2.9mm_P0.95mm"), "{out}{err}");
    let (ok, _, err) = parts(home, &["add", "pins.txt"]);
    assert!(!ok && err.contains("no part in it"), "{err}");
}
