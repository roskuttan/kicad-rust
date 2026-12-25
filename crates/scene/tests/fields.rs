use ecad_geom::{HAlign, pt};
use ecad_scene::field_places;
use ecad_schematic::Design;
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
        let Ok(truth) = std::fs::read_to_string(Path::new(&folder).join(i.to_string())) else { continue };
        let Ok(design) = Design::load(Path::new(path)) else { continue };
        let mut known: HashMap<(&str, &str, bool), Vec<(&str, [i32; 4])>> = HashMap::new();
        for line in truth.lines() {
            let c: Vec<&str> = line.split('\t').collect();
            let [sheet, id, avoid, name, rest @ ..] = &c[..] else { continue };
            let n: Vec<i32> = rest.iter().map(|v| v.parse().unwrap()).collect();
            known.entry((sheet, id, *avoid == "1")).or_default().push((name, [n[0], n[1], n[2], n[3]]));
        }
        for (i, part) in design.parts.iter().enumerate() {
            let s = design.symbol(part);
            if design.page(part.sheet).lib(s).is_none() {
                continue;
            }
            for avoid in [false, true] {
                let key = (design.sheets[part.sheet].path.as_str(), s.uuid.as_str(), avoid);
                let Some(theirs) = known.get(&key) else { continue };
                let ours: Vec<(&str, [i32; 4])> = field_places(&design, i, avoid)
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
                let same = ours.len() == theirs.len()
                    && ours.iter().zip(theirs).all(|(a, b)| a.1 == b.1);
                counts[avoid as usize][same as usize] += 1;
                if !same && tell.is_some() {
                    println!("## {avoid} {} {} {path} {:?}", part.reference, s.lib_id, s.turn);
                    for (a, b) in ours.iter().zip(theirs) {
                        let at = |v: [i32; 4]| pt(v[0] * 100, v[1] * 100) - s.at;
                        println!("   {:12} ours {:?} {:?}  KiCad {:?} {:?}", a.0, at(a.1), &a.1[2..], at(b.1), &b.1[2..]);
                    }
                }
            }
        }
    }
    for (name, [other, same]) in ["as when placed", "with things in the way"].iter().zip(counts) {
        println!("{name}: {same} the same, {other} not");
    }
}
