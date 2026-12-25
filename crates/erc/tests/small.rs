use ecad_erc::{Finding, Kind, Settings, Severity, check};
use ecad_schematic::Design;
use serde_json::json;

/// Two outputs on one wire, an input on nothing, and a wire that leads nowhere.
const PAGE: &str = r#"(kicad_sch (version 20250610) (generator "test")
  (uuid "00000000-0000-0000-0000-000000000001") (paper "A4")
  (lib_symbols
    (symbol "Test:Gate" (pin_names (offset 1)) (in_bom yes) (on_board yes)
      (property "Reference" "U" (at 0 0 0)) (property "Value" "Gate" (at 0 0 0))
      (symbol "Gate_1_1"
        (pin input line (at -5.08 0 0) (length 2.54) (name "A") (number "1"))
        (pin output line (at 5.08 0 180) (length 2.54) (name "Y") (number "2")))))
  (wire (pts (xy 55.88 50.8) (xy 55.88 63.5)) (uuid "00000000-0000-0000-0000-000000000002"))
  (wire (pts (xy 45.72 50.8) (xy 45.72 63.5)) (uuid "00000000-0000-0000-0000-000000000003"))
  (wire (pts (xy 101.6 101.6) (xy 111.76 101.6)) (uuid "00000000-0000-0000-0000-000000000004"))
  GATES)"#;

fn gate(number: u32, y: &str) -> String {
    format!(
        r#"(symbol (lib_id "Test:Gate") (at 50.8 {y} 0) (unit 1) (in_bom yes) (on_board yes)
          (uuid "00000000-0000-0000-0000-00000000001{number}")
          (property "Reference" "U{number}" (at 0 0 0)) (property "Value" "Gate" (at 0 0 0))
          (pin "2" (uuid "00000000-0000-0000-0000-00000000002{number}"))
          (instances (project "test" (path "/00000000-0000-0000-0000-000000000001"
            (reference "U{number}") (unit 1)))))"#
    )
}

fn design() -> Design {
    let folder = std::env::temp_dir().join(format!("ecad-erc-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join(format!("{:?}.kicad_sch", std::thread::current().id()));
    let gates = gate(1, "50.8") + &gate(2, "63.5");
    std::fs::write(&path, PAGE.replace("GATES", &gates)).unwrap();
    let design = Design::load(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    design
}

fn of_kind(found: &[Finding<Kind>], kind: Kind) -> Vec<&Finding<Kind>> {
    found.iter().filter(|f| f.kind == kind).collect()
}

#[test]
fn mistakes_are_found() {
    let found = check(&design(), &Settings::default(), None);
    let [short] = of_kind(&found, Kind::PinToPin)[..] else { panic!("{found:#?}") };
    assert_eq!(short.severity, Severity::Error);
    assert_eq!(short.message, "Pins of type Output and Output are connected");
    assert_eq!(short.items[0].name, "Symbol U1 Pin 2 [Y, Output, Line]");
    assert_eq!(short.items[1].name, "Symbol U2 Pin 2 [Y, Output, Line]");
    assert_eq!(of_kind(&found, Kind::PinNotDriven).len(), 1);
    assert_eq!(of_kind(&found, Kind::WireDangling).len(), 1);
}

#[test]
fn the_project_decides() {
    let ids = ["00000000-0000-0000-0000-000000000021", "00000000-0000-0000-0000-000000000022"];
    let old = json!([format!("pin_to_pin|558800|508000|{}|{}|||", ids[0], ids[1]), "on purpose"]);
    let new = json!({
        "marker": {
            "error_type": "ERCET_PIN_TO_PIN_ERROR",
            "position": { "x_nm": "55880000", "y_nm": "50800000" },
            "items": [{ "value": ids[0] }, { "value": ids[1] }],
        },
        "comment": "on purpose",
    });
    for exclusion in [old, new] {
        let settings = json!({ "erc": {
            "rule_severities": { "wire_dangling": "ignore", "pin_not_driven": "warning" },
            "erc_exclusions": [exclusion],
        } });
        let found = check(&design(), &Settings::read(&settings), None);
        assert!(of_kind(&found, Kind::WireDangling).is_empty());
        assert_eq!(of_kind(&found, Kind::PinNotDriven)[0].severity, Severity::Warning);
        assert_eq!(of_kind(&found, Kind::PinToPin)[0].excluded.as_deref(), Some("on purpose"));
    }
}

/// What is decided in the program is in the project file afterwards, in the form that the version
/// of the file asks for, and the rest of the file stays.
#[test]
fn decisions_are_saved() {
    let design = design();
    for version in [0, 1] {
        let strange = json!({ "from": "a later version" });
        let mut file = json!({
            "board": { "kept": 0.15 },
            "erc": { "meta": { "version": version }, "erc_exclusions": [strange] },
        });
        let mut settings = Settings::read(&file);
        let found = check(&design, &settings, None);
        let short = of_kind(&found, Kind::PinToPin)[0];
        settings.exclude(&design, short, "on purpose");
        settings.set_severity(Kind::WireDangling, Severity::Ignore);
        settings.write(&mut file);
        assert_eq!(file["board"]["kept"], 0.15);
        let all = file["erc"]["erc_exclusions"].as_array().unwrap();
        assert_eq!((all.len(), all[0].is_object(), &all[1]), (2, version == 1, &strange));

        let mut settings = Settings::read(&file);
        let found = check(&design, &settings, None);
        assert!(of_kind(&found, Kind::WireDangling).is_empty());
        let short = of_kind(&found, Kind::PinToPin)[0];
        assert_eq!(short.excluded.as_deref(), Some("on purpose"));
        settings.include(&design, short);
        settings.write(&mut file);
        assert_eq!(file["erc"]["erc_exclusions"], json!([strange]));
    }
}
