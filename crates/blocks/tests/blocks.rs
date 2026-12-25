use ecad_blocks::{Refusal, Shelf, make, put};
use ecad_geom::pt;
use ecad_library::pack;
use ecad_schematic::{Design, EditError, Nets, Page, Renumber, Setting, Vary};
use ecad_sexpr::{Doc, NodeId};
use std::collections::BTreeSet;
use std::path::PathBuf;

const MM: i32 = 1_000_000;

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let path = std::env::temp_dir().join(format!("ecad-blocks-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        Folder(path.canonicalize().unwrap())
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Four resistors in a row, with labels at the ends and ground on the last.
fn row(folder: &Folder) -> Design {
    let page = Page::parse(include_str!("empty.kicad_sch")).unwrap();
    let mut design = Design::new(&folder.0.join("top.kicad_sch"), page);
    let pack = pack::built_in();
    let find = |library: &str, name: &str| {
        let part = pack.symbols.iter().find(|l| l.name == library).unwrap().find(name).unwrap();
        Doc::parse(pack.text(part).unwrap()).unwrap()
    };
    let (r, gnd) = (find("Device", "R"), find("power", "GND"));
    let added = design.edit_all("Parts", |all| {
        let mut e = all.page(0);
        let mut new = Vec::new();
        for i in 0..4 {
            let at = pt((101_600 + 20_320 * i) * 1000, 101_600_000);
            let node = e.add_symbol(&r, "Device:R", at, 1)?;
            e.rotate(&[node], at, true)?;
            new.push(node);
        }
        for i in 0..3 {
            let x = (105_410 + 20_320 * i) * 1000;
            e.add_wire(&[pt(x, 101_600_000), pt(x + 12_700_000, 101_600_000)], false)?;
        }
        e.add("(label \"IN\" (at 97.79 101.6 180) (effects (font (size 1.27 1.27)) (justify right bottom)))")?;
        let ground = e.add_symbol(&gnd, "power:GND", pt(166_370_000, 101_600_000), 1)?;
        new.push(ground);
        all.number_symbols(0, &new, Renumber::New)?;
        Ok::<_, EditError>(())
    });
    added.unwrap();
    design
}

fn node(design: &Design, reference: &str) -> NodeId {
    design.symbol(design.parts.iter().find(|p| p.reference == reference).unwrap()).node
}

/// The pins that are connected.
fn nets(design: &Design) -> BTreeSet<Vec<String>> {
    let all = Nets::new(design).all.into_iter().map(|n| {
        let mut pins: Vec<String> =
            n.nodes.iter().map(|n| format!("{}.{}", n.reference, n.pin)).collect();
        pins.sort();
        pins
    });
    all.filter(|n| n.len() > 1).collect()
}

#[test]
fn a_block_keeps_nets_and_numbers_and_is_one_step() {
    let folder = Folder::new("make");
    let mut design = row(&folder);
    let before = nets(&design);
    assert_eq!(before.len(), 3);
    let start = design.pages[0].1.doc.write(Default::default()).to_string();
    let chosen = [node(&design, "R2"), node(&design, "R3")];
    let made = make(&mut design, 0, &chosen, "Middle").unwrap();
    assert_eq!(nets(&design), before);
    assert_eq!(design.sheets.len(), 2);
    assert_eq!(made.pins.len(), 2);
    assert_eq!(made.changed, [0]);
    assert_eq!(design.pages[made.page].0, folder.0.join("Middle.kicad_sch"));
    assert_eq!(design.page(1).symbols.len(), 2);
    // The wires lead right to the box.
    assert_eq!(design.page(0).labels.len(), 1);

    // The files say the same.
    for (path, page) in &design.pages {
        std::fs::write(path, page.doc.write(Default::default())).unwrap();
    }
    let read = Design::load(&design.pages[0].0).unwrap();
    assert_eq!(nets(&read), before);
    for (path, _) in &design.pages {
        std::fs::remove_file(path).unwrap();
    }

    design.undo().unwrap();
    assert_eq!(design.sheets.len(), 1);
    assert_eq!(nets(&design), before);
    assert_eq!(design.pages[0].1.doc.write(Default::default()).to_string(), start);
    assert!(!design.is_used(made.page));
    design.redo().unwrap();
    assert_eq!((design.sheets.len(), nets(&design)), (2, before.clone()));
    // The name is free again once its page is gone, but not before.
    let r1 = [node(&design, "R1")];
    assert!(matches!(make(&mut design, 0, &r1, "Middle"), Err(Refusal::No(_))));
    design.undo().unwrap();
    let again = make(&mut design, 0, &r1, "Middle").unwrap();
    assert_eq!((again.page, nets(&design)), (made.page, before));
}

#[test]
fn ground_needs_no_pin() {
    let folder = Folder::new("ground");
    let mut design = row(&folder);
    let r4 = [node(&design, "R4")];
    let made = make(&mut design, 0, &r4, "End").unwrap();
    assert_eq!(made.pins.len(), 1);
    assert!(made.shared.is_empty());
    let ground = design.parts.iter().filter(|p| p.value == "GND").count();
    assert_eq!(ground, 1);
}

#[test]
fn a_refused_block_changes_nothing() {
    let folder = Folder::new("refused");
    let mut design = row(&folder);
    let r1 = [node(&design, "R1")];
    std::fs::write(folder.0.join("Taken.kicad_sch"), "x").unwrap();
    assert!(matches!(make(&mut design, 0, &r1, "Taken"), Err(Refusal::Exists(_))));
    assert!(make(&mut design, 0, &[], "Nothing").is_err());
    assert_eq!((design.pages.len(), design.next_undo()), (1, Some("Parts")));
}

#[test]
fn blocks_are_used_again_here_and_elsewhere() {
    let folder = Folder::new("again");
    let mut design = row(&folder);
    let before = nets(&design);
    let chosen = [node(&design, "R2"), node(&design, "R3")];
    let made = make(&mut design, 0, &chosen, "Pair").unwrap();
    let new = put(&mut design, 0, made.page, "Pair", Some(pt(100 * MM, 160 * MM))).unwrap();
    assert_eq!(new.parts, ["R5", "R6"]);
    assert_eq!(
        design.sheets.iter().map(|s| s.own_name.as_str()).collect::<Vec<_>>()[1..],
        ["Pair", "Pair 2"]
    );
    let now = nets(&design);
    assert!(before.is_subset(&now));
    assert_eq!(now.len(), before.len() + 1);

    // A block cannot be in itself.
    let inside = design.sheets.iter().position(|s| s.page == made.page).unwrap();
    assert!(put(&mut design, inside, made.page, "Loop", None).is_err());

    let shelf = Shelf::new(folder.0.join("Mine.kicad_blocks"));
    let kept = shelf.keep(&design, inside, "Pair", "two \"resistors\"", false).unwrap();
    assert!(matches!(shelf.keep(&design, inside, "Pair", "", false), Err(Refusal::Exists(_))));
    assert_eq!(shelf.list(), std::slice::from_ref(&kept));
    assert_eq!(kept.description, "two \"resistors\"");

    let other = Folder::new("other");
    let mut other_design = row(&other);
    let first = shelf.put(&mut other_design, 0, &kept, None).unwrap();
    assert_eq!(first.parts, ["R5", "R6"]);
    let second = shelf.put(&mut other_design, 0, &kept, None).unwrap();
    assert_eq!(second.parts, ["R7", "R8"]);
    // Both show the same page.
    assert_eq!((other_design.pages.len(), other_design.sheets.len()), (2, 3));
    assert_eq!(other_design.pages[1].0, other.0.join("Pair.kicad_sch"));
}

#[test]
fn variants_go_along() {
    let folder = Folder::new("variants");
    let mut design = row(&folder);
    design
        .edit_all("Vary", |all| all.vary("R2", "Lite", Vary::Setting(Setting::Fitted, Some(false))))
        .unwrap();
    let left_out = |design: &Design| -> Vec<String> {
        let lite = |p: &&ecad_schematic::Part| design.difference(p, "Lite").is_some();
        design.parts.iter().filter(lite).map(|p| p.reference.clone()).collect()
    };
    assert_eq!(left_out(&design), ["R2"]);
    let chosen = [node(&design, "R2"), node(&design, "R3")];
    make(&mut design, 0, &chosen, "Inner").unwrap();
    assert_eq!(left_out(&design), ["R2"]);
    // Also when the block goes into another one.
    let inner = design.page(0).sheets[0].node;
    let r1 = node(&design, "R1");
    make(&mut design, 0, &[inner, r1], "Outer").unwrap();
    assert_eq!(design.sheets.iter().map(|s| s.name.as_str()).max(), Some("/Outer/Inner/"));
    assert_eq!(left_out(&design), ["R2"]);
}
