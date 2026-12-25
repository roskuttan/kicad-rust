use ecad_schematic::{Audience, Design, Nets, Setting, Vary};

/// A page of KiCad 8 with two resistors.
fn page() -> String {
    let part = |name: &str, x: u32| {
        format!(
            r#"(symbol (lib_id "T:R") (at {x} 50 0) (unit 1) (exclude_from_sim no) (in_bom yes) (on_board yes) (dnp no)
 (uuid "00000000-0000-0000-0000-0000000000{x}")
 (property "Reference" "{name}" (at {x} 48 0)) (property "Value" "1k" (at {x} 52 0))
 (instances (project "p" (path "/11111111-1111-1111-1111-111111111111" (reference "{name}") (unit 1)))))"#
        )
    };
    format!(
        r#"(kicad_sch (version 20231120) (generator "eeschema") (generator_version "8.0")
(uuid "11111111-1111-1111-1111-111111111111") (paper "A4")
(lib_symbols (symbol "T:R" (exclude_from_sim no) (in_bom yes) (on_board yes)
 (property "Reference" "R" (at 0 0 0)) (property "Value" "R" (at 0 0 0))
 (symbol "R_1_1" (pin passive line (at -5.08 0 0) (length 2.54) (name "A") (number "1")))))
{} {} (sheet_instances (path "/" (page "1"))))"#,
        part("R1", 50),
        part("R2", 90)
    )
}

fn list(design: &Design) -> String {
    let all = design.components(&Nets::new(design), Audience::PartsList);
    all.iter().map(|c| format!("{} {} {} ", c.reference, c.value, c.dnp)).collect()
}

#[test]
fn a_variant_changes_the_parts() {
    let folder = std::env::temp_dir().join(format!("ecad-variants-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("p.kicad_sch");
    std::fs::write(&path, page()).unwrap();
    std::fs::write(folder.join("p.kicad_pro"), "{\"other\": 1}").unwrap();
    let mut design = Design::load(&path).unwrap();
    let before = design.pages[0].1.doc.write(Default::default());
    design
        .edit_all("Vary", |all| {
            all.vary("R1", "Lite", Vary::Setting(Setting::Fitted, Some(false)))?;
            all.vary("r2", "Lite", Vary::Field("Value", Some("2k")))?;
            all.vary("R2", "Lite", Vary::Setting(Setting::InPartsList, Some(false)))
        })
        .unwrap();
    assert!(design.edit_all("None", |all| all.vary("R9", "Lite", Vary::Same)).is_err());
    let after = design.pages[0].1.doc.write(Default::default());
    assert_eq!(list(&design), "R1 1k false R2 1k false ");
    assert!(!design.choose_variant("Full") && design.choose_variant("Lite"));
    // R2 is not in the parts list of this one.
    assert_eq!(list(&design), "R1 1k true ");

    design.undo();
    assert_eq!(design.pages[0].1.doc.write(Default::default()), before);
    assert_eq!(design.pages[0].1.version, 20231120);
    design.redo();
    assert_eq!(design.pages[0].1.doc.write(Default::default()), after);
    assert_eq!(list(&design), "R1 1k true ");

    design.copy_variant("Lite", "Two").unwrap();
    assert!(design.copy_variant("Lite", "two").is_err());
    design.rename_variant("Lite", "One").unwrap();
    assert_eq!(design.variant(), "One");
    design.describe_variant("One", "The first");
    let (path, page) = &design.pages[0];
    std::fs::write(path, page.doc.write(Default::default())).unwrap();
    design.save_variants().unwrap();

    let mut design = Design::load(&path.clone()).unwrap();
    let names: Vec<_> = design.variants().into_iter().map(|v| (v.name, v.description)).collect();
    assert_eq!(names, [("One".into(), "The first".into()), ("Two".into(), String::new())]);
    assert!(design.choose_variant("Two"));
    assert_eq!(list(&design), "R1 1k true ");
    assert!(std::fs::read_to_string(folder.join("p.kicad_pro")).unwrap().contains("\"other\": 1"));
    design.delete_variant("Two").unwrap();
    assert_eq!((design.variants().len(), design.variant()), (1, ""));
    std::fs::remove_dir_all(&folder).unwrap();
}
