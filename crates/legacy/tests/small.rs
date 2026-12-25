//! A small schematic with a page that is used twice.

use std::path::{Path, PathBuf};

fn data(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data").join(name)
}

#[test]
fn pages_come_with_symbols_and_numbers() {
    let pages = ecad_legacy::schematic(&data("small.sch")).unwrap();
    let names: Vec<_> = pages.iter().map(|(p, _)| p.file_name().unwrap().to_owned()).collect();
    assert_eq!(names, ["small.kicad_sch", "small_part.kicad_sch"]);
    let has = |i: usize, part: &str| {
        let text: &str = &pages[i].1;
        assert!(text.contains(part), "{part} is not in\n{text}");
    };
    ecad_sexpr::Doc::parse(pages[0].1.clone()).unwrap();
    has(0, "(title \"A \\\"small\\\" one\") (comment 2 \"Two\")");
    has(0, "(symbol \"Device:R\"");
    has(0, "(at 50.8 50.8 270) (unit 1)");
    has(0, "(property \"Maker\" \"ACME\"");
    // The hidden pin names the net, whatever the value said.
    has(0, "(property \"Value\" \"VCC\"");
    has(0, "(pin \"~{IN}\" input (at 76.2 50.8 180)");
    has(0, "(property \"Sheetfile\" \"small_part.kicad_sch\"");
    has(0, "(stroke (width 0.508) (type dot) (color 150 40 191 1))");
    has(0, "(label \"A@B\"");
    has(0, "(text \"two\\nlines\"");
    // Both symbols had the same id.
    assert_eq!(pages[0].1.matches("00005c000001").count(), 1);
    has(1, "(paper \"A4\" portrait)");
    has(1, "(reference \"R2\")");
    has(1, "(reference \"R3\")");
    assert!(!pages[0].1.contains('@') || pages[0].1.matches('@').count() == 1);
}

#[test]
fn cut_files_give_errors() {
    let text = std::fs::read_to_string(data("small.sch")).unwrap();
    let folder = std::env::temp_dir().join(format!("ecad-legacy-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("cut.sch");
    for end in (0..text.trim_end().len()).step_by(7) {
        std::fs::write(&file, &text[..end]).unwrap();
        assert!(ecad_legacy::schematic(&file).is_err(), "cut at {end}");
    }
    std::fs::remove_dir_all(&folder).unwrap();
}
