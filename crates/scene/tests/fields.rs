use ecad_geom::{HAlign, pt};
use ecad_scene::{field_places, keep_fields_beside, place_fields};
use ecad_schematic::Design;
use ecad_sexpr::Style;
use std::collections::HashMap;
use std::path::Path;

/// Compares with what KiCad does. `ECAD_FIELDS` is a folder with one file for each line of the
/// list in `ECAD_SCHEMATICS`, named by its index. Its lines have a sheet path, the id of a
/// symbol, 1 if KiCad was to avoid other things, a field's name, its place in units of 100 nm,
/// 1 if it is vertical, and -1, 0 or 1 for its alignment.
#[test]
fn fields_go_where_kicad_puts_them() {
    let var = |name| std::env::var(name).ok();
    let (Some(list), Some(folder)) = (var("ECAD_SCHEMATICS"), var("ECAD_FIELDS")) else { return };
    let tell = var("ECAD_TELL");
    let mut counts = [[0; 2]; 2];
    for (i, path) in std::fs::read_to_string(list).unwrap().lines().enumerate() {
        let Ok(truth) = std::fs::read_to_string(Path::new(&folder).join(i.to_string())) else {
            continue;
        };
        let Ok(design) = Design::load(Path::new(path)) else { continue };
        type Places<'a> = Vec<(&'a str, [i32; 4])>;
        let mut known: HashMap<(&str, &str, bool), Places> = HashMap::new();
        for line in truth.lines() {
            let c: Vec<&str> = line.split('\t').collect();
            let [sheet, id, avoid, name, rest @ ..] = &c[..] else { continue };
            let n: Vec<i32> = rest.iter().map(|v| v.parse().unwrap()).collect();
            known
                .entry((sheet, id, *avoid == "1"))
                .or_default()
                .push((name, [n[0], n[1], n[2], n[3]]));
        }
        for (i, part) in design.parts.iter().enumerate() {
            let s = design.symbol(part);
            if design.page(part.sheet).lib(s).is_none() {
                continue;
            }
            for avoid in [false, true] {
                let key = (design.sheets[part.sheet].path.as_str(), s.uuid.as_str(), avoid);
                let Some(theirs) = known.get(&key) else { continue };
                let ours: Places = field_places(&design, i, avoid)
                    .iter()
                    .map(|p| {
                        let f = s.fields.iter().find(|f| f.node == p.field).unwrap();
                        let side = match p.h_align {
                            HAlign::Left => -1,
                            HAlign::Center => 0,
                            HAlign::Right => 1,
                        };
                        (f.name.as_str(), [p.at.x / 100, p.at.y / 100, p.vertical as i32, side])
                    })
                    .collect();
                let same =
                    ours.len() == theirs.len() && ours.iter().zip(theirs).all(|(a, b)| a.1 == b.1);
                counts[avoid as usize][same as usize] += 1;
                if !same && tell.is_some() {
                    println!("## {avoid} {} {} {path} {:?}", part.reference, s.lib_id, s.turn);
                    for (a, b) in ours.iter().zip(theirs) {
                        let at = |v: [i32; 4]| pt(v[0] * 100, v[1] * 100) - s.at;
                        println!(
                            "   {:12} ours {:?} {:?}  KiCad {:?} {:?}",
                            a.0,
                            at(a.1),
                            &a.1[2..],
                            at(b.1),
                            &b.1[2..]
                        );
                    }
                }
            }
        }
    }
    for (name, [other, same]) in ["as when placed", "with things in the way"].iter().zip(counts) {
        println!("{name}: {same} the same, {other} not");
    }
}

const PAGE: &str = r#"(kicad_sch (version 20261130) (uuid "a") (paper "A4")
  (lib_symbols (symbol "L:R" (pin_numbers (hide yes)) (pin_names (offset 0))
    (property "Reference" "R" (at 0 0 0)) (property "Value" "R" (at 0 0 0))
    (symbol "R_0_1" (rectangle (start -1.016 -2.54) (end 1.016 2.54) (stroke (width 0.254) (type default)) (fill (type none))))
    (symbol "R_1_1"
      (pin passive line (at 0 3.81 270) (length 1.27) (name "" (effects (font (size 1.27 1.27)))) (number "1" (effects (font (size 1.27 1.27)))))
      (pin passive line (at 0 -3.81 90) (length 1.27) (name "" (effects (font (size 1.27 1.27)))) (number "2" (effects (font (size 1.27 1.27))))))))
  (symbol (lib_id "L:R") (at 50.8 50.8 0) (unit 1) (uuid "b")
    (property "Reference" "R1" (at 51.8 51.8 0) (effects (font (size 1.27 1.27))))
    (property "Value" "10k" (at 51.8 51.8 0) (effects (font (size 1.27 1.27))))))"#;

#[test]
fn fields_stay_beside_a_symbol_that_turns() {
    let folder = std::env::temp_dir().join(format!("ecad-fields-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("test.kicad_sch");
    std::fs::write(&file, PAGE).unwrap();
    let mut design = Design::load(&file).unwrap();
    std::fs::remove_dir_all(&folder).unwrap();
    let node = design.pages[0].1.symbols[0].node;
    let before = design.pages[0].1.doc.write(Style::Normal);
    let center = pt(50_800_000, 50_800_000);
    let places = |d: &Design| -> Vec<_> {
        let s = &d.pages[0].1.symbols[0];
        s.fields.iter().map(|f| (f.at - center, f.vertical, f.style.h_align)).collect()
    };
    let turn = |d: &mut Design| {
        d.edit_all("Turn", |all| {
            all.page(0).rotate(&[node], center, true)?;
            keep_fields_beside(all, 0, &[node])
        })
        .unwrap();
    };

    // A person put these fields where they are, so they only turn with the symbol.
    turn(&mut design);
    assert_eq!(places(&design)[0].0, pt(1_000_000, -1_000_000));
    design.undo();

    design.edit_all("Place", |all| place_fields(all, 0, &[node], false)).unwrap();
    let beside = places(&design);
    let left = HAlign::Left;
    assert_eq!(
        beside,
        [(pt(2_540_000, -1_270_100), false, left), (pt(2_540_000, 1_269_900), false, left)]
    );
    // As KiCad has it: above the body, and stored turned.
    turn(&mut design);
    let above = places(&design);
    let middle = HAlign::Center;
    assert_eq!(above, [(pt(0, -6_350_000), true, middle), (pt(0, -3_810_000), true, middle)]);
    design.undo();
    assert_eq!(places(&design), beside);
    design.undo();
    assert_eq!(design.pages[0].1.doc.write(Style::Normal), before);
}
