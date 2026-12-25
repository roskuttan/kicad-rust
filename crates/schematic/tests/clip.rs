//! Copying a part of a page to another place or schematic.

use ecad_geom::pt;
use ecad_schematic::{Design, Nets, Page};
use ecad_sexpr::{NodeId, Style};
use std::collections::HashSet;
use std::path::PathBuf;

const PAGE: &str = include_str!("everything.kicad_sch");

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ecad-clip-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn design(name: &str, text: &str) -> Design {
    let path = folder(name).join("a.kicad_sch");
    std::fs::write(&path, text).unwrap();
    Design::load(&path).unwrap()
}

fn all(p: &Page) -> Vec<NodeId> {
    let symbols = p.symbols.iter().map(|s| s.node);
    symbols.chain(p.lines.iter().map(|l| l.node)).chain(p.labels.iter().map(|l| l.node)).collect()
}

fn nets(d: &Design) -> Vec<Vec<String>> {
    let pins = |n: &ecad_schematic::Net| {
        let mut all: Vec<_> =
            n.nodes.iter().map(|n| format!("{}.{}", n.reference, n.pin)).collect();
        all.sort();
        all
    };
    let mut all: Vec<_> = Nets::new(d).all.iter().map(pins).filter(|n| n.len() > 1).collect();
    all.sort();
    all
}

#[test]
fn an_empty_schematic_gets_all_of_it() {
    let from = design("from", PAGE);
    let text = from.excerpt(0, &all(from.page(0)));
    assert!(text.starts_with("(lib_symbols"), "{}", &text[..80]);
    let clip = Page::from_excerpt(&text).unwrap();
    for version in [20211123, 20230121, 20250114, 20260306] {
        let empty = format!(
            "(kicad_sch (version {version}) (generator \"x\") (uuid \"0a\") (paper \"A4\") \
             (lib_symbols) (sheet_instances (path \"/\" (page \"1\"))))"
        );
        let mut to = design(&format!("to-{version}"), &empty);
        let before = to.page(0).doc.write(Style::Normal);
        let nodes = to.edit(0, "Paste", |e| e.paste(&clip)).unwrap();
        assert_eq!(nodes.len(), all(&clip).len());
        let names = |d: &Design| {
            let mut all: Vec<_> = d.parts.iter().map(|p| (p.reference.clone(), p.unit)).collect();
            all.sort();
            all
        };
        let there: Vec<_> = names(&from);
        assert_eq!(names(&to), there, "version {version}");
        let text = to.page(0).doc.write(Style::Normal);
        let again = design(&format!("again-{version}"), &text);
        assert_eq!(names(&again), there, "version {version} after saving");
        assert_eq!(nets(&again), nets(&to), "version {version}");
        to.undo();
        assert_eq!(to.page(0).doc.write(Style::Normal), before);
    }
}

#[test]
fn the_same_page_gets_new_ids_and_no_second_library_symbol() {
    let mut d = design("same", PAGE);
    let library = |p: &Page| p.doc.write(Style::Normal).matches("(symbol \"").count();
    let known = library(d.page(0));
    let nodes: Vec<_> = d.page(0).symbols.iter().map(|s| s.node).collect();
    let clip = Page::from_excerpt(&d.excerpt(0, &nodes)).unwrap();
    let new = d.edit(0, "Paste", |e| {
        let new = e.paste(&clip)?;
        e.translate(&new, pt(254_000_000, 0))?;
        Ok(new)
    });
    assert_eq!(new.unwrap().len(), nodes.len());
    assert_eq!(library(d.page(0)), known);
    let ids: Vec<_> = d.page(0).symbols.iter().map(|s| s.uuid.clone()).collect();
    assert_eq!(ids.iter().collect::<HashSet<_>>().len(), ids.len());
}

/// Put the paths of schematics in a file and name it in `ECAD_SCHEMATICS`.
#[test]
#[ignore = "for lists of schematics"]
fn whole_pages_go_over() {
    let list = std::fs::read_to_string(std::env::var("ECAD_SCHEMATICS").unwrap()).unwrap();
    let mut wrong = 0;
    for path in list.lines() {
        let Ok(page) = Page::parse(std::fs::read_to_string(path).unwrap()) else { continue };
        if !page.sheets.is_empty() {
            continue;
        }
        // Without what other sheets know about it.
        let from = design("list-from", &page.doc.write(Style::Normal));
        let clip = Page::from_excerpt(&from.excerpt(0, &all(from.page(0)))).unwrap();
        for version in [20211123, 20260306] {
            let empty = format!(
                "(kicad_sch (version {version}) (generator \"x\") (uuid \"0a\") (paper \"A4\") \
                 (lib_symbols) (sheet_instances (path \"/\" (page \"1\"))))"
            );
            let mut to = design("list-to", &empty);
            if let Err(e) = to.edit(0, "Paste", |e| e.paste(&clip)) {
                println!("{path} {version}: {e}");
                wrong += 1;
                continue;
            }
            let again = design("list-again", &to.page(0).doc.write(Style::Normal));
            let (a, b) = (nets(&from), nets(&again));
            if a != b {
                wrong += 1;
                let first = a.iter().zip(&b).find(|(a, b)| a != b);
                println!("{path} {version}: {} {} {first:?}", a.len(), b.len());
            }
        }
    }
    assert_eq!(wrong, 0);
}
