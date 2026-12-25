use ecad_geom::pt;
use ecad_schematic::{Design, Page};
use ecad_sexpr::{Doc, Style};
use std::path::{Path, PathBuf};

const LIBRARY: &str = r#"(kicad_symbol_lib (version 20251024) (generator "test")
  (symbol "R{slash}2" (pin_numbers (hide yes)) (exclude_from_sim no) (in_bom yes) (on_board no) (in_pos_files yes)
    (property "Reference" "R" (at 2.54 1.27 90) (show_name no) (do_not_autoplace no) (effects (font (size 1.27 1.27))))
    (property "Value" "R{slash}2" (at 0 -2.54 0) (effects (font (size 1.27 1.27))))
    (property "Footprint" "" (at 0 0 0) (hide yes) (effects (font (size 1.27 1.27))))
    (property "Datasheet" "" (at 0 0 0) (hide yes) (effects (font (size 1.27 1.27))))
    (property "Description" "Resistor" (at 0 0 0) (hide yes) (effects (font (size 1.27 1.27))))
    (property "ki_keywords" "res" (at 0 0 0) (hide yes) (effects (font (size 1.27 1.27))))
    (symbol "R{slash}2_0_1" (circle (center 0 0) (radius 1.5) (stroke (width 0) (type default)) (fill (type none))))
    (symbol "R{slash}2_1_1"
      (pin passive line (at 0 3.81 270) (length 1.27) (name "" (effects (font (size 1.27 1.27)))) (number "1" (effects (font (size 1.27 1.27)))))
      (pin passive line (at 0 -3.81 90) (length 1.27) (name "" (effects (font (size 1.27 1.27)))) (number "2" (effects (font (size 1.27 1.27))))))))"#;

fn page(version: u32) -> Page {
    let uuid = "(uuid \"11111111-1111-1111-1111-111111111111\")";
    Page::parse(format!(
        "(kicad_sch (version {version}) (generator \"test\") {uuid} (paper \"A4\"))"
    ))
    .unwrap()
}

fn doc(s: &str) -> Doc {
    Doc::parse(s).unwrap()
}

#[test]
fn a_library_symbol_is_put_on_a_page() {
    for version in [20211123, 20230121, 20231120, 20250114, 20251028, 20261130] {
        let mut page = page(version);
        let before = page.doc.write(Style::Normal);
        let at = pt(50_800_000, 25_400_000);
        let node =
            page.edit("Place", |e| e.add_symbol(&doc(LIBRARY), "Lib:R{slash}2", at, 1)).unwrap();
        let s = &page.symbols[0];
        assert_eq!((s.node, s.at, s.unit), (node, at, 1));
        assert!(s.lib.is_some() && !s.on_board && s.in_bom);
        assert_eq!(s.field("Reference"), Some("R?"));
        assert_eq!(s.field("Value"), Some("R/2"));
        assert_eq!(s.field("ki_keywords"), None);
        assert_eq!(s.fields[0].at, pt(53_340_000, 24_130_000));
        let hidden: Vec<bool> = s.fields.iter().map(|f| f.style.hidden).collect();
        assert_eq!(hidden[..4], [false, false, true, true], "{version}");
        assert_eq!((page.library[0].pins.len(), page.library[0].drawings.len()), (2, 1));
        let written = page.doc.write(Style::Normal);
        assert_eq!(Page::parse(written).unwrap().symbols.len(), 1);
        page.undo();
        assert_eq!(page.doc.write(Style::Normal), before);
    }
}

#[test]
fn the_page_keeps_one_copy_of_each_symbol() {
    let mut page = page(20260101);
    let changed = LIBRARY.replace("(length 1.27)", "(length 2.54)");
    let mut place = |source: &str| {
        page.edit("Place", |e| e.add_symbol(&doc(source), "Lib:R{slash}2", pt(0, 0), 1)).unwrap();
        let names = page.library.iter().map(|l| l.name.clone()).collect::<Vec<_>>();
        (names, page.symbols.last().unwrap().lib)
    };
    assert_eq!(place(LIBRARY), (vec!["Lib:R/2".to_owned()], Some(0)));
    assert_eq!(place(LIBRARY).0.len(), 1);
    // The library changed since: what is on the page stays as it is.
    let both = vec!["Lib:R/2".to_owned(), "R/2_1".to_owned()];
    assert_eq!(place(&changed), (both.clone(), Some(1)));
    assert_eq!(place(&changed), (both.clone(), Some(1)));
    assert_eq!(place(LIBRARY), (both, Some(0)));
}

/// Puts the symbols in the file `ECAD_SYMBOLS` on the pages in `ECAD_SCHEMATICS`, and writes them
/// to the folder `ECAD_OUT` for KiCad to read.
#[test]
fn pages_of_every_version() {
    let var = |name| std::env::var(name).ok();
    let (Some(pages), Some(symbols)) = (var("ECAD_SCHEMATICS"), var("ECAD_SYMBOLS")) else {
        return;
    };
    let Some(out) = var("ECAD_OUT").map(PathBuf::from) else { return };
    let source = doc(&std::fs::read_to_string(symbols).unwrap());
    let singles: Vec<(String, Doc)> = source
        .find_all(source.root(), "symbol")
        .filter(|&n| source.find(n, "extends").is_none())
        .map(|n| {
            let version =
                source.raw(source.arg(source.find(source.root(), "version").unwrap(), 0).unwrap());
            let mut one = doc(&format!("(kicad_symbol_lib (version {version}))"));
            let new = one.import(&source, n);
            one.append(one.root(), new);
            (source.text(source.arg(n, 0).unwrap()).into_owned(), one)
        })
        .collect();
    for path in std::fs::read_to_string(pages).unwrap().lines().map(Path::new) {
        let mut design = Design::load(path).unwrap();
        let version = design.version();
        let done = design.edit(0, "Place", |e| {
            for (i, (name, source)) in singles.iter().enumerate() {
                let at = pt(1_270_000 * (i as i32 * 20 + 20), 25_400_000);
                e.add_symbol(source, &format!("Lib:{name}"), at, 1)?;
            }
            Ok(())
        });
        done.unwrap();
        let parts = design.parts.iter().filter(|p| p.reference.ends_with('?')).count();
        assert!(parts >= singles.len(), "{version}: {parts}");
        std::fs::write(
            out.join(format!("{version}.kicad_sch")),
            design.pages[0].1.doc.write(Style::Normal),
        )
        .unwrap();
    }
}

#[test]
fn fields_at_the_last_coordinate_stay_there() {
    let mut page = page(20260101);
    let end = pt(i32::MAX, i32::MAX);
    page.edit("Place", |e| e.add_symbol(&doc(LIBRARY), "Lib:R{slash}2", end, 1)).unwrap();
    // Pages have a grid of 100 nm.
    let at = page.symbols[0].fields[1].at;
    assert!(at.x > end.x - 100 && at.y > end.y - 100, "{at:?}");
}
