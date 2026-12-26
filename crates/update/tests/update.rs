use ecad_board::{Board, Footprint};
use ecad_library::{Libraries, Places};
use ecad_schematic::{Audience, Component, Design, Nets, Setting, Vary};
use ecad_sexpr::{NodeId, Style};
use ecad_update::{Options, Report, What, apply, links, preview};
use std::fs;
use std::path::{Path, PathBuf};

const LIBRARY: &str = r#"(fp_lib_table (version 7)
  (lib (name "Parts")(type "KiCad")(uri "${KIPRJMOD}/parts.pretty")(options "")(descr "")))"#;

fn footprint(name: &str, pitch: &str) -> String {
    format!(
        r#"(footprint "{name}" (version 20241229) (generator "test") (layer "F.Cu")
  (property "Reference" "REF**" (at 0 -2 0) (layer "F.SilkS") (effects (font (size 1 1) (thickness 0.15))))
  (property "Value" "{name}" (at 0 2 0) (layer "F.Fab") (effects (font (size 1 1) (thickness 0.15))))
  (attr smd)
  (pad "1" smd rect (at -{pitch} 0) (size 1 1) (layers "F.Cu" "F.Mask"))
  (pad "2" smd rect (at {pitch} 0) (size 1 1) (layers "F.Cu" "F.Mask")))"#
    )
}

fn symbol(reference: &str, id: u32, x: u32, value: &str, footprint: &str) -> String {
    format!(
        r#"(symbol (lib_id "T:R") (at {x} 50 0) (unit 1) (exclude_from_sim no) (in_bom yes) (on_board yes) (dnp no)
    (uuid "00000000-0000-0000-0000-{id:012}")
    (property "Reference" "{reference}" (at {x} 48 0))
    (property "Value" "{value}" (at {x} 52 0))
    (property "Footprint" "{footprint}" (at {x} 50 0))
    (property "Maker" "Somebody" (at {x} 50 0))
    (instances (project "p" (path "/11111111-1111-1111-1111-111111111111" (reference "{reference}") (unit 1)))))"#
    )
}

/// R1 and R2 in a row, with a net between them and one on each end.
fn schematic(symbols: &[String], middle: &str) -> String {
    format!(
        r#"(kicad_sch (version 20250114) (generator "test") (uuid "11111111-1111-1111-1111-111111111111") (paper "A4")
  (lib_symbols (symbol "T:R" (exclude_from_sim no) (in_bom yes) (on_board yes)
    (property "Reference" "R" (at 0 0 0)) (property "Value" "R" (at 0 0 0))
    (symbol "R_1_1"
      (pin passive line (at -5.08 0 0) (length 2.54) (name "A") (number "1"))
      (pin passive line (at 5.08 0 180) (length 2.54) (name "B") (number "2")))))
  (wire (pts (xy 55.08 50) (xy 94.92 50)) (uuid "00000000-0000-0000-0000-000000000091"))
  (label "{middle}" (at 60 50 0) (uuid "00000000-0000-0000-0000-000000000092"))
  (label "IN" (at 44.92 50 0) (uuid "00000000-0000-0000-0000-000000000093"))
  (label "OUT" (at 105.08 50 0) (uuid "00000000-0000-0000-0000-000000000094"))
  {}
  (sheet_instances (path "/" (page "1"))))"#,
        symbols.join("\n  ")
    )
}

const EMPTY: &str = r#"(kicad_pcb (version 20241229) (generator "test") (general (thickness 1.6)) (paper "A4")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (5 "F.SilkS" user) (1 "F.Mask" user) (35 "F.Fab" user) (25 "Edge.Cuts" user))
  (net 0 "")
)
"#;

struct Project(PathBuf);

impl Project {
    fn new(name: &str) -> Project {
        let folder =
            std::env::temp_dir().join(format!("ecad-update-{name}-{}", std::process::id()));
        fs::create_dir_all(folder.join("parts.pretty")).unwrap();
        fs::write(folder.join("fp-lib-table"), LIBRARY).unwrap();
        for (name, pitch) in [("Small", "1"), ("Large", "3")] {
            fs::write(
                folder.join(format!("parts.pretty/{name}.kicad_mod")),
                footprint(name, pitch),
            )
            .unwrap();
        }
        Project(folder)
    }

    fn components(&self, symbols: &[String], middle: &str) -> Vec<Component> {
        let path = self.0.join("p.kicad_sch");
        fs::write(&path, schematic(symbols, middle)).unwrap();
        components(&path)
    }

    fn libraries(&self) -> Libraries {
        Libraries::with(&Places {
            project: self.0.clone(),
            settings: self.0.join("none"),
            installed: self.0.join("none"),
            ..Places::default()
        })
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn components(schematic: &Path) -> Vec<Component> {
    let design = Design::load(schematic).unwrap();
    design.components(&Nets::new(&design), Audience::Board)
}

fn part<'a>(board: &'a Board, reference: &str) -> &'a Footprint {
    board.footprints.iter().find(|f| f.reference() == reference).unwrap()
}

fn net<'a>(board: &'a Board, reference: &str, pad: usize) -> &'a str {
    &board.nets[part(board, reference).pads[pad].net.0 as usize]
}

fn text(board: &Board) -> String {
    board.doc.write(Style::Normal)
}

fn texts(report: &Report) -> Vec<String> {
    report.changes.iter().map(ToString::to_string).collect()
}

#[test]
fn a_schematic_becomes_a_board() {
    let p = Project::new("new");
    let parts =
        [symbol("R1", 1, 50, "10k", "Parts:Small"), symbol("R2", 2, 100, "22k", "Parts:Large")];
    let components = p.components(&parts, "MID");
    let mut board = Board::parse(EMPTY).unwrap();
    let before = text(&board);
    let options = Options::default();

    let planned = preview(&mut board, &components, &[], &p.libraries(), &options).unwrap();
    assert_eq!(text(&board), before, "a preview changes nothing");
    let report = apply(&mut board, &components, &[], &p.libraries(), &options).unwrap();
    assert_eq!(texts(&planned), texts(&report));
    assert_eq!(report.added.len(), 2);
    assert!(report.notes.is_empty(), "{:?}", report.notes);

    assert_eq!([net(&board, "R1", 0), net(&board, "R1", 1)], ["/IN", "/MID"]);
    assert_eq!([net(&board, "R2", 0), net(&board, "R2", 1)], ["/MID", "/OUT"]);
    assert_eq!(part(&board, "R2").lib_id, "Parts:Large");
    assert_ne!(
        part(&board, "R1").transform,
        part(&board, "R2").transform,
        "parts lie side by side"
    );
    assert!(text(&board).contains(r#""Maker" "Somebody""#));
    assert_eq!(links(&board, &components).len(), 2);

    // What was written can be read, and needs nothing more.
    let mut again = Board::parse(text(&board)).unwrap();
    let second = apply(&mut again, &components, &[], &p.libraries(), &options).unwrap();
    assert!(second.is_empty(), "{:?}", texts(&second));

    board.undo();
    assert_eq!(text(&board), before);
}

#[test]
fn copper_follows_a_renamed_net() {
    let p = Project::new("rename");
    let parts =
        [symbol("R1", 1, 50, "10k", "Parts:Small"), symbol("R2", 2, 100, "22k", "Parts:Small")];
    let options = Options::default();
    let mut board = Board::parse(EMPTY).unwrap();
    apply(&mut board, &p.components(&parts, "OLD"), &[], &p.libraries(), &options).unwrap();
    let from = part(&board, "R1").pads[1].position;
    let (x, y) = (from.x as f64 / 1e6, from.y as f64 / 1e6);
    let track = format!(
        r#"(segment (start {x} {y}) (end {x} {}) (width 0.2) (layer "F.Cu") (net "/OLD"))"#,
        y + 5.0
    );
    let added = board.edit("Track", |e| {
        let node = e.add(&track)?;
        e.set_net(node, "/OLD")
    });
    added.unwrap();

    apply(&mut board, &p.components(&parts, "NEW"), &[], &p.libraries(), &options).unwrap();
    assert_eq!(net(&board, "R1", 1), "/NEW");
    assert_eq!(board.nets[board.tracks[0].net.0 as usize], "/NEW");
}

#[test]
fn a_changed_footprint_takes_the_place_of_the_old() {
    let p = Project::new("replace");
    let options = Options::default();
    let mut board = Board::parse(EMPTY).unwrap();
    let small = [symbol("R1", 1, 50, "10k", "Parts:Small")];
    apply(&mut board, &p.components(&small, "MID"), &[], &p.libraries(), &options).unwrap();
    let old = (part(&board, "R1").transform, part(&board, "R1").node);

    // The reference changes too: the link is by the symbol, not by the name.
    let large = [symbol("R7", 1, 50, "11k", "Parts:Large")];
    let components = p.components(&large, "MID");
    let keep = Options { replace_footprints: false, ..Options::default() };
    let kept = preview(&mut board, &components, &[], &p.libraries(), &keep).unwrap();
    assert!(!kept.changes.iter().any(|c| matches!(c.what, What::Replaced { .. })));

    apply(&mut board, &components, &[], &p.libraries(), &options).unwrap();
    assert_eq!(board.footprints.len(), 1);
    let new = part(&board, "R7");
    assert_eq!((new.lib_id.as_str(), new.transform), ("Parts:Large", old.0));
    assert_eq!(net(&board, "R7", 1), "/MID");
}

#[test]
fn parts_without_a_symbol_go_only_when_asked() {
    let p = Project::new("extra");
    let mut board = Board::parse(EMPTY).unwrap();
    let two =
        [symbol("R1", 1, 50, "10k", "Parts:Small"), symbol("R2", 2, 100, "22k", "Parts:Small")];
    apply(&mut board, &p.components(&two, "MID"), &[], &p.libraries(), &Options::default())
        .unwrap();
    let one = p.components(&two[..1], "MID");
    let locked = part(&board, "R2").node;

    let delete = Options { delete_extra: true, ..Options::default() };
    preview(&mut board, &one, &[], &p.libraries(), &Options::default()).unwrap();
    assert_eq!(board.footprints.len(), 2);
    board.edit("Lock", |e| e.set_locked(locked, true)).unwrap();
    apply(&mut board, &one, &[], &p.libraries(), &delete).unwrap();
    assert_eq!(board.footprints.len(), 2, "locked parts stay");
    apply(&mut board, &one, &[], &p.libraries(), &Options { override_locks: true, ..delete })
        .unwrap();
    assert_eq!(board.footprints.len(), 1);
}

/// `ECAD_PROJECTS` lists root schematics that have a board beside them. Every board is updated, and
/// once more after all its footprints were taken off. With `ECAD_OUT` set to a word, that second
/// board is written beside the first with this word in its name.
#[test]
fn real_projects() {
    let Ok(list) = std::env::var("ECAD_PROJECTS") else { return };
    let mut failed = Vec::new();
    for path in fs::read_to_string(list).unwrap().lines().map(PathBuf::from) {
        let board_path = path.with_extension("kicad_pcb");
        let (Ok(mut board), Some(folder)) = (Board::open(&board_path), path.parent()) else {
            continue;
        };
        let (components, libraries) = (components(&path), Libraries::for_project(folder));
        let options = Options::default();
        let mut fail = |what: &str| failed.push(format!("{}: {what}", path.display()));
        let before = text(&board);
        preview(&mut board, &components, &[], &libraries, &options).unwrap();
        if text(&board) != before {
            fail("the preview left something");
        }
        apply(&mut board, &components, &[], &libraries, &options).unwrap();
        let second = preview(&mut board, &components, &[], &libraries, &options).unwrap();
        if !second.is_empty() {
            fail(&format!("the second time: {:?}", texts(&second)));
        }
        board.undo();
        if text(&board) != before {
            fail("undo left something");
        }
        let all: Vec<NodeId> = board.footprints.iter().map(|f| f.node).collect();
        board.edit("Clear", |e| e.delete(&all)).unwrap();
        apply(&mut board, &components, &[], &libraries, &options).unwrap();
        let second = preview(&mut board, &components, &[], &libraries, &options).unwrap();
        if !second.is_empty() {
            fail(&format!("the second time with new parts: {:?}", texts(&second)));
        }
        if let Ok(word) = std::env::var("ECAD_OUT") {
            fs::write(path.with_extension(format!("{word}.kicad_pcb")), text(&board)).unwrap();
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// Where the pads are that share their number with no other of the footprint.
fn pads(f: &Footprint) -> Vec<(String, ecad_geom::Pt)> {
    let alone = |n: &str| !n.is_empty() && f.pads.iter().filter(|p| p.number == n).count() == 1;
    let one = |p: &ecad_board::Pad| (p.number.clone(), p.position);
    let mut all: Vec<_> = f.pads.iter().filter(|p| alone(&p.number)).map(one).collect();
    all.sort_by(|a, b| a.0.cmp(&b.0));
    all
}

/// Puts the footprint from the library in the place of each one on the boards of `ECAD_PROJECTS`.
/// Libraries can have changed since, so this only shows how many pads are where they were.
#[test]
fn library_footprints_land_on_the_old_ones() {
    let Ok(list) = std::env::var("ECAD_PROJECTS") else { return };
    for path in fs::read_to_string(list).unwrap().lines().map(PathBuf::from) {
        let Ok(mut board) = Board::open(&path.with_extension("kicad_pcb")) else { continue };
        let libraries = Libraries::for_project(path.parent().unwrap());
        let find =
            |f: &Footprint| Some((f.node, libraries.footprint(&f.lib_id).ok()?, pads(f), f.side));
        let found: Vec<_> = board.footprints.iter().filter_map(find).collect();
        let before = text(&board);
        let new = board.edit("Replace", |e| {
            let one = |(old, source, ..): &(NodeId, ecad_library::Footprint, _, _)| {
                e.replace_footprint(*old, &source.doc, &source.id)
            };
            found.iter().map(one).collect::<Result<Vec<_>, _>>()
        });
        let new = new.unwrap();
        let (mut same, mut moved) = (0, Vec::new());
        for ((_, source, old, side), node) in found.iter().zip(new) {
            let now = board.footprints.iter().find(|f| f.node == node).unwrap();
            assert_eq!(now.side, *side);
            let close = |a: &ecad_geom::Pt, b: &ecad_geom::Pt| {
                (a.x - b.x).abs() <= 2 && (a.y - b.y).abs() <= 2
            };
            let new = pads(now);
            if new.len() == old.len()
                && new.iter().zip(old).all(|(a, b)| a.0 == b.0 && close(&a.1, &b.1))
            {
                same += 1;
            } else {
                moved.push(format!("{} {}", now.reference(), source.id));
            }
        }
        println!(
            "{}: {same} the same, {} moved {:?}",
            path.display(),
            moved.len(),
            &moved[..moved.len().min(6)]
        );
        board.undo();
        assert_eq!(text(&board), before);
    }
}

#[test]
fn variants_come_to_the_board() {
    let p = Project::new("variants");
    let parts =
        [symbol("R1", 1, 50, "10k", "Parts:Small"), symbol("R2", 2, 100, "22k", "Parts:Small")];
    let path = p.0.join("p.kicad_sch");
    fs::write(&path, schematic(&parts, "MID")).unwrap();
    let mut design = Design::load(&path).unwrap();
    let fitted = |on| Vary::Setting(Setting::Fitted, Some(on));
    design.describe_variant("Big", "");
    design
        .edit_all("Vary", |all| {
            all.vary("R1", "Big", Vary::Field("Footprint", Some("Parts:Large")))?;
            all.vary("R1", "Big", Vary::Field("Value", Some("1M")))?;
            all.vary("R1", "Less", fitted(false))?;
            all.vary("R2", "Less", Vary::Field("Value", Some("33k")))
        })
        .unwrap();
    let update = |board: &mut Board, design: &Design| {
        let components = design.components(&Nets::new(design), Audience::Board);
        let (all, options) = (design.variants(), Options::default());
        let planned = preview(board, &components, &all, &p.libraries(), &options).unwrap();
        let done = apply(board, &components, &all, &p.libraries(), &options).unwrap();
        assert_eq!(texts(&planned), texts(&done));
        texts(&done)
    };
    // What is on the board in a variant: the footprint and value of each part.
    let on_board = |board: &mut Board, variant: &str| {
        assert!(board.choose_variant(variant));
        let fitted = board.footprints.iter().filter(|f| !f.has_attribute("dnp"));
        let mut all: Vec<_> =
            fitted.map(|f| format!("{} {} {}", f.reference(), f.lib_id, f.value())).collect();
        all.sort();
        all.join(", ")
    };
    let mut board = Board::parse(EMPTY).unwrap();
    update(&mut board, &design);
    assert_eq!(board.footprints.len(), 3);
    let check = |board: &mut Board| {
        assert_eq!(on_board(board, ""), "R1 Parts:Small 10k, R2 Parts:Small 22k");
        assert_eq!(on_board(board, "Big"), "R1 Parts:Large 1M, R2 Parts:Small 22k");
        assert_eq!(on_board(board, "Less"), "R2 Parts:Small 33k");
    };
    check(&mut board);
    // The chosen variant is no reason to change anything.
    for variant in ["", "Big", "Less"] {
        assert!(board.choose_variant(variant));
        assert_eq!(update(&mut board, &design), [""; 0]);
    }
    let mut again = Board::parse(text(&board)).unwrap();
    assert_eq!(update(&mut again, &design), [""; 0]);
    check(&mut again);

    design.edit_all("Same", |all| all.vary("R1", "Big", Vary::Same)).unwrap();
    let changes = update(&mut board, &design);
    assert_eq!(
        changes,
        ["In Big, R1 is as usual", "Remove R1 (Parts:Large), which no variant uses"]
    );
    assert_eq!(on_board(&mut board, "Big"), "R1 Parts:Small 10k, R2 Parts:Small 22k");
    assert_eq!(on_board(&mut board, "Less"), "R2 Parts:Small 33k");
    design.delete_variant("Less").unwrap();
    design.delete_variant("Big").unwrap();
    update(&mut board, &design);
    assert!(board.variants().is_empty() && board.footprints.iter().all(|f| f.variants.is_empty()));
}

#[test]
fn holes_and_test_points_stay_out_of_the_position_files() {
    let p = Project::new("position");
    let hole = symbol("H1", 1, 50, "Hole", "Parts:Small").replace("(in_bom yes)", "(in_bom no)");
    let parts = [hole, symbol("R2", 2, 100, "22k", "Parts:Small")];
    let components = p.components(&parts, "MID");
    let options = Options::default();
    let mut board = Board::parse(EMPTY).unwrap();
    apply(&mut board, &components, &[], &p.libraries(), &options).unwrap();
    // As the library or a person has it, while the symbol says nothing.
    let hole = part(&board, "H1").node;
    let words = "(attr smd exclude_from_pos_files exclude_from_bom)";
    let with = text(&board).replace("(attr smd exclude_from_bom)", words);
    assert_ne!(with, text(&board), "{hole:?}");
    let mut board = Board::parse(&with).unwrap();
    let report = apply(&mut board, &components, &[], &p.libraries(), &options).unwrap();
    assert!(report.is_empty(), "{:?}", texts(&report));
    assert!(text(&board).contains(words));
}
