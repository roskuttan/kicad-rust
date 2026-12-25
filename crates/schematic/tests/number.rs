use ecad_schematic::{Design, NumberOrder, NumberRange, NumberRules, Page, Renumber};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

/// Compares with what KiCad does. `ECAD_NUMBERS` is a folder with one file for each line of the
/// list in `ECAD_SCHEMATICS`, named by its index. Its lines have what was asked for, a sheet
/// path, the id of a symbol and its new reference. For `new`, symbols whose id ends with 0 to 5
/// had no number before.
#[test]
fn numbers_are_those_of_kicad() {
    let var = |name| std::env::var(name).ok();
    let (Some(list), Some(folder)) = (var("ECAD_SCHEMATICS"), var("ECAD_NUMBERS")) else { return };
    let mut counts: BTreeMap<String, [usize; 2]> = BTreeMap::new();
    for (i, path) in std::fs::read_to_string(list).unwrap().lines().enumerate() {
        let Ok(truth) = std::fs::read_to_string(Path::new(&folder).join(i.to_string())) else {
            continue;
        };
        let Ok(whole) = Design::load(Path::new(path)) else { continue };
        let mut asked: BTreeMap<&str, HashMap<(&str, &str), &str>> = BTreeMap::new();
        for line in truth.lines() {
            let c: Vec<&str> = line.split('\t').collect();
            let [ask, sheet, id, to] = c[..] else { panic!("{line}") };
            asked.entry(ask).or_default().insert((sheet, id), to);
        }
        for (ask, theirs) in asked {
            let mut design = whole.clone();
            let [which, order, range, after, reuse, scope] = ask.split(' ').collect::<Vec<_>>()[..]
            else {
                panic!("{ask}")
            };
            let mut rules =
                NumberRules { after: after.parse().unwrap(), ..NumberRules::default() };
            if order == "1" {
                rules.order = NumberOrder::TopToBottom;
            }
            rules.range = match range {
                "1" => NumberRange::Hundreds,
                "2" => NumberRange::Thousands,
                _ => NumberRange::Whole,
            };
            let which = match which {
                "new" => Renumber::New,
                "all" => Renumber::All,
                "regroup" => Renumber::AllAndRegroup,
                _ => Renumber::Copies,
            };
            let ours = (0..design.parts.len()).filter(|&i| {
                let is_first = scope != "sheet" || design.parts[i].sheet == 0;
                is_first && design.is_virtual(i) == (scope == "power")
            });
            let parts: Vec<usize> = ours.collect();
            design
                .edit_all("Number", |all| {
                    if which == Renumber::New {
                        for i in 0..all.design().parts.len() {
                            let p = &all.design().parts[i];
                            let id = &all.design().symbol(p).uuid;
                            let end = |c: char| c.is_ascii_digit() || c == '?';
                            let prefix = p.reference.trim_end_matches(end);
                            if id.ends_with(|c| ('0'..='5').contains(&c)) && !prefix.is_empty() {
                                let new = format!("{prefix}?");
                                all.name(i, &new)?;
                            }
                        }
                    }
                    if reuse == "0" {
                        // KiCad only knows what it had when the numbers were last looked at.
                        let names = all.refresh().parts.iter().map(|p| p.reference.clone());
                        rules.used = Some(names.collect());
                    }
                    all.refresh();
                    all.number(&parts, which, &rules)
                })
                .unwrap();
            let count = counts.entry(ask.to_owned()).or_default();
            for &i in &parts {
                let p = &design.parts[i];
                let key = (design.sheets[p.sheet].path.as_str(), design.symbol(p).uuid.as_str());
                let Some(to) = theirs.get(&key) else { continue };
                count[(p.reference == **to) as usize] += 1;
                if p.reference != **to && var("ECAD_TELL").is_some() {
                    let from = &whole.parts[i].reference;
                    println!("{ask}: {from} is {} and in KiCad {to}, {path}", p.reference);
                }
            }
        }
    }
    for (ask, [other, same]) in counts {
        println!("{ask}: {same} the same, {other} not");
    }
}

fn page(symbols: &[(&str, &str, u32, i32, i32)]) -> Design {
    let mut text = String::from(
        r#"(kicad_sch (version 20250114) (uuid "a") (paper "A4") (lib_symbols
        (symbol "L:R" (property "Reference" "R" (at 0 0 0)) (symbol "R_1_1"))
        (symbol "L:P" (power) (property "Reference" "\#PWR" (at 0 0 0)) (symbol "P_1_1"))
        (symbol "L:U" (property "Reference" "U" (at 0 0 0)) (symbol "U_1_1") (symbol "U_2_1")))"#,
    )
    .replace('\\', "");
    for (i, (lib, name, unit, x, y)) in symbols.iter().enumerate() {
        text.push_str(&format!(
            r#"(symbol (lib_id "L:{lib}") (at {x} {y} 0) (unit {unit}) (uuid "{i}")
            (property "Reference" "{name}" (at 0 0 0)) (property "Value" "V" (at 0 0 0))
            (instances (project "" (path "/a" (reference "{name}") (unit {unit})))))"#
        ));
    }
    Design::new(Path::new("/nowhere/x.kicad_sch"), Page::parse(text + ")").unwrap())
}

fn number(design: &mut Design, which: Renumber, rules: &NumberRules) -> String {
    let parts: Vec<usize> = (0..design.parts.len()).collect();
    design.edit_all("Number", |all| all.number(&parts, which, rules)).unwrap();
    names(design)
}

fn names(design: &Design) -> String {
    design.parts.iter().map(|p| p.reference.as_str()).collect::<Vec<_>>().join(" ")
}

#[test]
fn new_parts_fill_the_gaps() {
    let mut d = page(&[
        ("R", "R?", 1, 50, 10),
        ("R", "R1", 1, 0, 0),
        ("R", "R?", 1, 20, 30),
        ("R", "R3", 1, 90, 0),
        ("P", "#PWR?", 1, 0, 0),
        ("U", "U1", 1, 0, 0),
        ("U", "U?", 2, 0, 0),
        ("U", "U?", 2, 9, 0),
    ]);
    let before = names(&d);
    let after = number(&mut d, Renumber::New, &NumberRules::default());
    assert_eq!(after, "R4 R1 R2 R3 #PWR01 U1 U1 U2");
    d.undo();
    assert_eq!(names(&d), before);
}

#[test]
fn all_parts_by_rows_and_sheets() {
    let all = [
        ("R", "R9", 1, 0, 20),
        ("R", "R8", 1, 50, 10),
        ("U", "U7", 1, 0, 0),
        ("U", "U5", 1, 10, 0),
        ("U", "U5", 2, 20, 0),
        ("U", "U7", 2, 30, 0),
    ];
    let mut rules = NumberRules::default();
    assert_eq!(number(&mut page(&all), Renumber::All, &rules), "R1 R2 U1 U2 U2 U1");
    assert_eq!(number(&mut page(&all), Renumber::AllAndRegroup, &rules), "R1 R2 U1 U2 U1 U2");
    assert_eq!(number(&mut page(&all), Renumber::Copies, &rules), "R9 R8 U7 U5 U5 U7");
    (rules.order, rules.range) = (NumberOrder::TopToBottom, NumberRange::Hundreds);
    assert_eq!(number(&mut page(&all), Renumber::All, &rules), "R102 R101 U101 U102 U102 U101");
    rules.range = NumberRange::Whole;
    rules.used = Some(["U1".to_owned()].into());
    assert_eq!(number(&mut page(&all), Renumber::All, &rules), "R2 R1 U2 U3 U3 U2");
}

#[test]
fn a_sheet_without_a_name_of_its_own_keeps_what_it_showed() {
    let folder = std::env::temp_dir().join(format!("ecad-number-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let sheet = |id: &str, x: i32, page: i32| {
        format!(
            r#"(sheet (at {x} 0) (size 10 10) (uuid "{id}") (property "Sheetname" "{id}" (at 0 0 0))
            (property "Sheetfile" "part.kicad_sch" (at 0 0 0))
            (instances (project "main" (path "/a" (page "{page}")))))"#
        )
    };
    let head = r#"(kicad_sch (version 20250114) (paper "A4")"#;
    let main = format!(r#"{head} (uuid "a") {} {})"#, sheet("s", 0, 2), sheet("t", 50, 3));
    let part = format!(
        r#"{head} (uuid "b") (lib_symbols (symbol "L:R" (symbol "R_1_1")))
        (symbol (lib_id "L:R") (at 0 0 0) (unit 1) (uuid "r")
        (property "Reference" "R1" (at 0 0 0)) (property "Value" "1k" (at 0 0 0))
        (instances (project "main" (path "/a/t" (reference "R1") (unit 1))))))"#
    );
    std::fs::write(folder.join("main.kicad_sch"), main).unwrap();
    std::fs::write(folder.join("part.kicad_sch"), part).unwrap();
    let design = Design::load(&folder.join("main.kicad_sch"));
    std::fs::remove_dir_all(&folder).unwrap();
    let mut design = design.unwrap();
    assert_eq!(names(&design), "R1 R1");
    assert_eq!(number(&mut design, Renumber::All, &NumberRules::default()), "R1 R2");
}
