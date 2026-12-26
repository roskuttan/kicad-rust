//! Part files that are dropped on the window.

use crate::person::Person;
use ecad_app::app::Request;
use ecad_app::facts::Unit;
use ecad_app::input::{Event, Key};
use ecad_app::settings::Setting;
use ecad_library::SymbolLibrary;
use ecad_library::outside::Outside;
use ecad_library::pack::{About, Packer, compress};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::Duration;

pub fn symbol(name: &str) -> String {
    let font = "(effects (font (size 1.27 1.27)))";
    format!(
        "(kicad_symbol_lib (version 20231120) (generator \"site\") (symbol \"{name}\" (in_bom yes) (on_board yes)
          (property \"Reference\" \"U\" (at 0 2.54 0) {font}) (property \"Value\" \"{name}\" (at 0 -2.54 0) {font})
          (property \"Footprint\" \"Two\" (at 0 0 0) {font})
          (symbol \"{name}_1_1\"
            (pin input line (at -5.08 0 0) (length 2.54) (name \"A\" {font}) (number \"1\" {font}))
            (pin input line (at 5.08 0 180) (length 2.54) (name \"B\" {font}) (number \"2\" {font})))))"
    )
}

pub const FOOTPRINT: &str = r#"(footprint "Two" (version 20240108) (generator "site") (layer "F.Cu")
  (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu")) (pad "2" smd rect (at 2 0) (size 1 1) (layers "F.Cu")))"#;

/// Drops them in one go, and waits until they are in the library.
pub fn drops(p: &mut Person, files: &[PathBuf]) {
    p.now += 0.01;
    p.app.update(files.iter().cloned().map(Event::File), p.now);
    while p.app.is_adding_parts() {
        std::thread::sleep(Duration::from_millis(2));
        p.wait(0.01);
    }
}

pub fn file(dir: &Path, name: &str, text: &str) -> PathBuf {
    std::fs::write(dir.join(name), text).unwrap();
    dir.join(name)
}

pub fn notice(p: &Person) -> &str {
    p.app.notice.as_ref().map_or("", |n| &n.text)
}

#[test]
fn a_dropped_part_hangs_on_the_pointer() {
    let (mut p, dir) = Person::with_schematic("drop-part");
    p.app.own_parts = Some(dir.join("own"));
    let before = p.doc().pages.as_ref().unwrap().design.parts.len();
    p.points(100.0, 100.0);
    // Two files that belong together.
    let files =
        [file(&dir, "Gauge.kicad_sym", &symbol("Gauge")), file(&dir, "Two.kicad_mod", FOOTPRINT)];
    drops(&mut p, &files);
    assert_eq!(notice(&p), "Gauge is in your library");
    p.clicks(101.6, 101.6);
    let design = &p.doc().pages.as_ref().unwrap().design;
    assert_eq!(design.parts.len(), before + 1);
    assert!(design.parts.iter().any(|p| p.value == "Gauge"));
    let page = design.pages[0].1.doc.write(Default::default());
    assert!(page.contains("\"My_Parts:Two\""), "it knows its footprint");
    p.presses(Key::Escape);

    drops(&mut p, &files);
    assert_eq!(notice(&p), "Gauge was in your library already");
}

#[test]
fn several_parts_are_listed_with_what_to_know() {
    let (mut p, dir) = Person::with_schematic("drop-parts");
    p.app.own_parts = Some(dir.join("own"));
    let bare = FOOTPRINT.replace("(pad \"2\"", "(pad \"3\"");
    let files = [
        file(&dir, "a.kicad_sym", &symbol("Dial")),
        file(&dir, "b.kicad_sym", &symbol("Gauge")),
        file(&dir, "Two.kicad_mod", &bare),
        file(&dir, "old.olb", "?"),
    ];
    drops(&mut p, &files);
    let (names, notes) = p.app.added_parts().unwrap();
    assert_eq!(names, ["My_Parts:Dial", "My_Parts:Gauge"]);
    assert_eq!(notes.len(), 3, "{notes:?}");
    assert!(notes[2].starts_with("Gauge: these pins have no pad"), "{notes:?}");
    p.presses(Key::Escape);
    assert!(p.app.added_parts().is_none());
}

#[test]
fn a_file_without_a_part_says_why() {
    let (mut p, dir) = Person::with_schematic("drop-nothing");
    p.app.own_parts = Some(dir.join("own"));
    drops(&mut p, &[file(&dir, "x.step", "ISO-10303-21;")]);
    assert!(notice(&p).starts_with("No part was added. Only a 3D model"), "{}", notice(&p));
    drops(&mut p, &[file(&dir, "x.zip", "no zip")]);
    assert!(notice(&p).starts_with("No part was added."), "{}", notice(&p));
}

#[test]
fn nothing_hangs_on_the_pointer_where_one_only_looks() {
    let (mut p, dir) = Person::with_schematic("drop-looking");
    p.app.own_parts = Some(dir.join("own"));
    p.app.run(ecad_app::app::Command::Look);
    let before = p.doc().pages.as_ref().unwrap().design.parts.len();
    drops(&mut p, &[file(&dir, "Gauge.kicad_sym", &symbol("Gauge"))]);
    assert_eq!(notice(&p), "Gauge is in your library");
    p.clicks(101.6, 101.6);
    assert_eq!(p.doc().pages.as_ref().unwrap().design.parts.len(), before);
}

/// A page of a data sheet: words with their places from the left and from the bottom.
fn sheet(words: &[(i32, i32, &str)]) -> Vec<u8> {
    let place = |(x, y, text): &(i32, i32, &str)| format!("1 0 0 1 {x} {y} Tm ({text}) Tj\n");
    let text: String = words.iter().map(place).collect();
    let text = format!("BT /F1 10 Tf\n{text}ET");
    let parts = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 800] /Contents 4 0 R \
         /Resources << /Font << /F1 5 0 R >> >> >>"
            .to_owned(),
        format!("<< /Length {} >>\nstream\n{text}\nendstream", text.len()),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_owned(),
    ];
    let (mut out, mut places) = ("%PDF-1.4\n".to_owned(), String::new());
    for (i, part) in parts.iter().enumerate() {
        places += &format!("{:010} 00000 n \n", out.len());
        out += &format!("{} 0 obj\n{part}\nendobj\n", i + 1);
    }
    let table = out.len();
    out += &format!("xref\n0 6\n0000000000 65535 f \n{places}");
    out += &format!("trailer << /Size 6 /Root 1 0 R >>\nstartxref\n{table}\n%%EOF\n");
    out.into_bytes()
}

const ROWS: [(i32, i32, &str); 24] = [
    (60, 760, "ZQX54331"),
    (60, 740, "3A Step Down Converter"),
    (60, 700, "Pin Descriptions"),
    (60, 680, "PIN NUMBER"),
    (160, 680, "PIN NAME"),
    (260, 680, "DESCRIPTION"),
    (60, 660, "1"),
    (160, 660, "VIN"),
    (260, 660, "Input supply"),
    (60, 640, "2"),
    (160, 640, "GND"),
    (260, 640, "Ground"),
    (60, 620, "3"),
    (160, 620, "EN"),
    (260, 620, "Enable input"),
    (60, 600, "4"),
    (160, 600, "FB"),
    (260, 600, "Feedback input"),
    (60, 580, "5"),
    (160, 580, "SW"),
    (260, 580, "Switch node"),
    (60, 560, "6"),
    (160, 560, "PG"),
    (260, 560, "Power good output"),
];

#[test]
fn an_order_number_becomes_a_part_by_its_saved_sheet() {
    let (mut p, dir) = Person::with_schematic("get-sheet");
    p.app.own_parts = Some(dir.join("own"));
    let saved = dir.join("saved");
    std::fs::create_dir_all(&saved).unwrap();
    p.app.downloads = Some(saved.clone());
    p.points(100.0, 100.0);
    p.presses(Key::Letter('a'));
    while p.app.is_reading_libraries() {
        std::thread::sleep(Duration::from_millis(5));
        p.wait(0.01);
    }
    p.types("ZQX54331DR");
    assert_eq!(p.app.offered_parts(), [""; 0]);
    p.presses(Key::Enter);
    let is_page = |r: &Request| matches!(r, Request::Show(at) if at.to_string_lossy().contains("q=ZQX54331DR+datasheet"));
    assert!(p.app.requests.iter().any(is_page), "{:?}", p.app.requests);
    assert!(notice(&p).starts_with("Save the datasheet of ZQX54331DR in saved"), "{}", notice(&p));

    let waits = |p: &mut Person, until: &str| {
        for _ in 0..800 {
            std::thread::sleep(Duration::from_millis(10));
            p.wait(0.01);
            if notice(p).contains(until) || p.app.added_parts().is_some() {
                return;
            }
        }
        panic!("{until} never comes: {}", notice(p));
    };
    // Another data sheet comes first.
    let other = ROWS.map(|(x, y, t)| (x, y, if t == "ZQX54331" { "ABC1234" } else { t }));
    std::fs::write(saved.join("other.pdf"), sheet(&other)).unwrap();
    waits(&mut p, "other.pdf isn't about ZQX54331DR");
    std::fs::write(saved.join("right.pdf"), sheet(&ROWS)).unwrap();
    waits(&mut p, "nothing says this");
    let (names, notes) = p.app.added_parts().unwrap();
    assert_eq!(names, ["My_Parts:ZQX54331"]);
    // The sheet has no drawing of a package.
    assert!(!notes.is_empty());
}

/// A pack with one part and its footprint.
pub fn pack() -> Vec<u8> {
    let about = About { name: "Gauges".into(), licence: "CC0".into(), credits: String::new() };
    let mut packer = Packer::new(about);
    let part = symbol("Gauge").replace("\"Two\"", "\"Gauges:Two\"");
    let library = SymbolLibrary::parse("Gauges", Path::new(""), part).unwrap();
    packer.add_symbol_library("Gauges", "", &library).unwrap();
    let footprint = Ok(("Two".to_owned(), FOOTPRINT.to_owned()));
    packer.add_footprint_texts("Gauges", "", [footprint]).unwrap();
    packer.write(compress)
}

/// Types into the window for parts, once the libraries are read.
fn looks_for(p: &mut Person, text: &str) {
    p.app.run(ecad_app::app::Command::Part);
    while p.app.is_reading_libraries() {
        std::thread::sleep(Duration::from_millis(2));
        p.wait(0.01);
    }
    p.does(Event::Text(text.to_owned()));
}

#[test]
fn a_dropped_pack_is_found_and_stays() {
    let (mut p, dir) = Person::with_schematic("drop-pack");
    p.app.own_parts = Some(dir.join("own"));
    let file = dir.join("gauges.pack");
    std::fs::write(&file, pack()).unwrap();
    drops(&mut p, std::slice::from_ref(&file));
    assert_eq!(notice(&p), "1 part of Gauges can be found now. Licence: CC0");
    // It was copied.
    std::fs::remove_file(&file).unwrap();
    looks_for(&mut p, "Gauge");
    assert!(p.app.offered_parts().contains(&"Gauges:Gauge".to_owned()));

    std::fs::write(&file, "no pack").unwrap();
    drops(&mut p, &[file]);
    assert!(notice(&p).starts_with("gauges.pack was not added:"), "{}", notice(&p));
}

/// Sends a pack in parts, and nothing any more once it is off.
pub fn server(bytes: Vec<u8>) -> (String, Arc<AtomicBool>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}/gauges.pack", listener.local_addr().unwrap());
    let is_off = Arc::new(AtomicBool::new(false));
    let off = is_off.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let lines = BufReader::new(stream.try_clone().unwrap()).lines();
            let head: Vec<String> =
                lines.map_while(Result::ok).take_while(|l| !l.is_empty()).collect();
            let head = head.join("\n").to_lowercase();
            let range = head.split_once("range: bytes=").unwrap().1.lines().next().unwrap();
            let (from, to) = range.split_once('-').unwrap();
            let (from, to): (usize, usize) = (from.parse().unwrap(), to.parse().unwrap());
            let part = &bytes[from..=to.min(bytes.len() - 1)];
            let (status, part) = match off.load(Relaxed) {
                true => ("503 Service Unavailable", &[][..]),
                false => ("206 Partial Content", part),
            };
            let length = part.len();
            let head = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n"
            );
            let _ = stream.write_all(head.as_bytes()).and_then(|()| stream.write_all(part));
        }
    });
    (address, is_off)
}

#[test]
fn a_part_is_loaded_from_an_address_when_it_is_taken() {
    let (mut p, dir) = Person::with_schematic("far-pack");
    p.app.own_parts = Some(dir.join("own"));
    let (address, is_off) = server(pack());
    looks_for(&mut p, &address);
    p.presses(Key::Enter);
    while p.app.is_adding_parts() {
        std::thread::sleep(Duration::from_millis(2));
        p.wait(0.01);
    }
    assert_eq!(notice(&p), "1 part of Gauges can be found now. Licence: CC0");

    // Without a network it says so, and the part can be asked for again.
    let waits = |p: &mut Person, until: &dyn Fn(&Person) -> bool| {
        for _ in 0..5000 {
            if until(p) {
                return;
            }
            std::thread::sleep(Duration::from_millis(2));
            p.wait(0.01);
        }
        panic!("it never came: {}", notice(p));
    };
    is_off.store(true, Relaxed);
    looks_for(&mut p, "Gauge");
    assert_eq!(p.app.offered_parts()[0], "Gauges:Gauge");
    p.presses(Key::Enter);
    waits(&mut p, &|p| notice(p).starts_with("This part cannot be loaded:"));
    assert!(p.app.is_choosing_part());
    is_off.store(false, Relaxed);
    p.presses(Key::Enter);
    waits(&mut p, &|p| !p.app.is_choosing_part());
    let before = p.doc().pages.as_ref().unwrap().design.parts.len();
    p.clicks(101.6, 101.6);
    let design = &p.doc().pages.as_ref().unwrap().design;
    assert_eq!(design.parts.len(), before + 1);
    assert!(design.parts.iter().any(|p| p.value == "Gauge"));
}

#[test]
fn what_a_design_uses_is_saved_with_it() {
    let (mut p, dir) = Person::with_schematic("carry");
    p.app.own_parts = Some(dir.join("own"));
    drops(
        &mut p,
        &[file(&dir, "Gauge.kicad_sym", &symbol("Gauge")), file(&dir, "Two.kicad_mod", FOOTPRINT)],
    );
    p.clicks(101.6, 101.6);
    p.presses(Key::Escape);
    let saves = |p: &mut Person| {
        p.command('s');
        while p.app.is_keeping_parts() {
            std::thread::sleep(Duration::from_millis(2));
            p.wait(0.01);
        }
    };
    p.app.prefs.keep_parts = false;
    saves(&mut p);
    assert!(!dir.join("parts").exists());
    p.app.prefs.keep_parts = true;
    saves(&mut p);
    assert_eq!(notice(&p), "Saved, with its parts in the project");
    assert!(dir.join("parts/My_Parts.pretty/Two.kicad_mod").exists());
    assert!(dir.join("parts/My_Parts.kicad_symdir/Gauge.kicad_sym").exists());
    let table = std::fs::read_to_string(dir.join("fp-lib-table")).unwrap();
    assert!(table.contains("${KIPRJMOD}/parts/My_Parts.pretty"), "{table}");
}

#[test]
fn the_board_waits_for_footprints_from_elsewhere() {
    let (mut p, dir) = Person::with_schematic("fetch");
    p.app.own_parts = Some(dir.join("own"));
    let (address, is_off) = server(pack());
    Outside::in_own(&dir.join("own")).add(&address).unwrap();
    p.clicks(50.8, 50.8);
    let doc = p.app.doc.as_mut().unwrap();
    let (all, footprint) = (doc.selection.clone(), Setting::Field("Footprint".into()));
    doc.set(&all, &footprint, "Gauges:Two", Unit::default()).unwrap();
    let updates = |p: &mut Person| {
        p.presses(Key::F8);
        assert_eq!(notice(p), "Loading a footprint from its pack");
        while p.app.review.is_none() {
            std::thread::sleep(Duration::from_millis(2));
            p.wait(0.01);
        }
        let said = p.app.review.as_ref().unwrap().report.notes.iter().map(|n| n.to_string());
        let said = said.collect::<Vec<_>>().join("\n");
        p.presses(Key::Escape);
        said
    };
    // Without a network, the review tells which part is concerned.
    is_off.store(true, Relaxed);
    let said = updates(&mut p);
    assert!(said.contains("refuses it (code 503)"), "{said}");
    is_off.store(false, Relaxed);
    let said = updates(&mut p);
    assert!(!said.contains("503"), "{said}");
}
