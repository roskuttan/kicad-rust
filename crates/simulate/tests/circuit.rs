//! Whole schematics.

use ecad_schematic::{Design, Nets};
use ecad_sim::Samples;
use ecad_simulate::{Circuit, Curve, Sources, Study, Unit, Workbook};
use std::fmt::Write;
use std::path::{Path, PathBuf};

/// A folder that is gone after the test.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let path = std::env::temp_dir().join(format!("ecad-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        Folder(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The reference, the fields, and the net of each pin.
type Part<'a> = (&'a str, &'a [(&'a str, &'a str)], &'a [&'a str]);

fn page(parts: &[Part], texts: &str) -> String {
    let (mut library, mut symbols) = (String::new(), String::new());
    for (i, (reference, fields, nets)) in parts.iter().enumerate() {
        let x = 25.4 * (i + 1) as f64;
        let mut pins = String::new();
        for (k, net) in nets.iter().enumerate() {
            let y = 2.54 * k as f64;
            let _ = write!(
                pins,
                "(pin passive line (at 0 -{y} 0) (length 1.27) (name \"~\") (number \"{}\"))",
                k + 1
            );
            let _ =
                write!(symbols, "(global_label \"{net}\" (shape input) (at {x} {} 0))", 50.0 + y);
        }
        let _ = write!(library, "(symbol \"L:P{i}\" (symbol \"P{i}_1_1\" {pins}))");
        let field = |(name, value): &(&str, &str)| {
            let value = value.replace('\\', "\\\\").replace('"', "\\\"");
            format!("(property \"{name}\" \"{value}\" (at 0 0 0))")
        };
        let fields: String = fields.iter().map(field).collect();
        let _ = write!(
            symbols,
            "(symbol (lib_id \"L:P{i}\") (at {x} 50 0) (unit 1) (exclude_from_sim no)
             (in_bom yes) (on_board yes) (uuid \"{i:08}-0000-0000-0000-000000000000\")
             (property \"Reference\" \"{reference}\" (at 0 0 0)) {fields}
             (instances (project \"t\" (path \"/a\" (reference \"{reference}\") (unit 1)))))"
        );
    }
    format!(
        "(kicad_sch (version 20250114) (generator \"eeschema\") (uuid \"a\") (paper \"A4\")
         (lib_symbols {library}) {symbols} {texts}
         (sheet_instances (path \"/\" (page \"1\"))))"
    )
}

fn circuit(folder: &Path, page: &str) -> Circuit {
    let path = folder.join("t.kicad_sch");
    std::fs::write(&path, page).unwrap();
    let design = Design::load(&path).unwrap();
    Circuit::new(&design, &Nets::new(&design), &Sources::of(&design))
}

#[test]
fn writes_a_netlist() {
    let folder = Folder::new("simulate");
    let library = ".subckt amp in out vcc params: gain=10\nE1 out 0 in 0 {gain}\n.ends\n\
                   .model fast D (is=1p cjo=4p)\n";
    std::fs::write(folder.0.join("parts.lib"), library).unwrap();
    let of_library = |name| [("Sim.Library", "parts.lib"), ("Sim.Name", name)];
    let amplifier = [&of_library("amp")[..], &[("Sim.Params", "gain=1M")]].concat();
    let diode = [&of_library("fast")[..], &[("Sim.Params", "rs=2"), ("Sim.Pins", "1=K 2=A")]];
    let sine = [
        ("Sim.Device", "V"),
        ("Sim.Type", "SIN"),
        ("Sim.Params", "ampl=1 f=1k"),
        ("Value", "${SIM.PARAMS}"),
    ];
    let old = [
        ("Spice_Primitive", "D"),
        ("Spice_Model", "fast"),
        ("Spice_Lib_File", "parts.lib"),
        ("Value", "x"),
    ];
    let parts: [Part; 8] = [
        ("R1", &[("Value", "4k7")], &["in", "GND"]),
        ("V1", &sine, &["in", "GND"]),
        ("U1", &amplifier, &["in", "out", "+5V"]),
        ("D1", &diode.concat(), &["out", "~{EN}"]),
        ("D2", &old, &["out", "GND"]),
        ("C1", &[("Value", "100nF")], &["~{EN}", "GND"]),
        ("J1", &[("Value", "Plug")], &["in", "out"]),
        ("U2", &of_library("other"), &["in", "out", "+5V"]),
    ];
    let texts = "(text \".tran 1u 10m\" (exclude_from_sim no) (at 10 10 0))
                 (text \".ac dec 10 1 1k\" (exclude_from_sim yes) (at 10 20 0))
                 (text \"Some notes\" (exclude_from_sim no) (at 10 30 0))";
    let circuit = circuit(&folder.0, &page(&parts, texts));
    let start = format!(".title KiCad schematic\n.include \"{}/parts.lib\"\n", folder.0.display());
    let wanted = start
        + ".model D1.fast D\n+              is=1p\n+              rs=2\n\
           +              cjo=4p\n.tran 1u 10m\n\
           R1 in GND 4.7k\nV1 in GND DC 0 SIN( 0 1 1k )\nXU1 in out +5V amp gain=1Meg\n\
           D1 _EN out D1.fast\nD2 out GND fast\nC1 _EN GND 100n\n.end\n";
    assert_eq!(circuit.to_spice(), wanted);
    let problems: Vec<&str> = circuit.problems.iter().map(|p| p.text.as_str()).collect();
    assert_eq!(
        problems,
        ["J1: it has no simulation model", "U2: `parts.lib` has no model `other`"]
    );
    assert_eq!(circuit.find("u1").unwrap().model.get("gain"), "1M");
}

/// `ECAD_SCHEMATICS` has the paths of schematics, one on each line.
#[test]
fn reads_real_schematics() {
    let Ok(list) = std::env::var("ECAD_SCHEMATICS") else { return };
    let list = std::fs::read_to_string(list).unwrap();
    let (mut items, mut left_out) = (0, 0);
    for path in list.lines() {
        let Ok(design) = Design::load(Path::new(path)) else { continue };
        let circuit = Circuit::new(&design, &Nets::new(&design), &Sources::of(&design));
        assert!(circuit.to_spice().ends_with(".end\n"), "{path}");
        items += circuit.items.len();
        left_out += circuit.problems.iter().filter(|p| p.is_left_out).count();
    }
    println!("{items} parts, {left_out} are left out");
}

/// Runs a circuit and gives the last value of each signal.
fn last(circuit: &Circuit, folder: &Path, command: &str, signals: &[&str]) -> Vec<(f64, Unit)> {
    let design = Design::load(&folder.join("t.kicad_sch")).unwrap();
    let study = Study::new(circuit, &Sources::of(&design), Some(command)).unwrap();
    let signals: Vec<String> = signals.iter().map(|signal| (*signal).to_owned()).collect();
    let record = study.run(&study.commands[0], &signals, &mut |_| true).unwrap();
    assert_eq!(record.problems, Vec::<String>::new());
    let value = |curve: &Curve| match &curve.samples {
        Samples::Real(values) => (*values.last().unwrap(), curve.unit),
        Samples::Complex(values) => (values.last().unwrap().magnitude(), curve.unit),
    };
    record.curves.iter().map(value).collect()
}

#[test]
fn shows_signals() {
    let folder = Folder::new("signals");
    // The load inside is on two pins and on ground, which is no pin.
    let library = ".subckt load a b c\nR1 a m 1k\nR2 m b 1k\nR3 m 0 1k\nX1 c inner\n.ends\n\
                   .subckt inner c\nR1 c 0 1k\n.ends\n";
    std::fs::write(folder.0.join("parts.lib"), library).unwrap();
    let load = [("Sim.Library", "parts.lib"), ("Sim.Name", "load")];
    let source = [("Sim.Device", "V"), ("Sim.Type", "DC"), ("Sim.Params", "dc=3 ac=1")];
    let parts: [Part; 4] = [
        ("V1", &source, &["/supply+", "GND"]),
        ("R1", &[("Value", "1k")], &["/supply+", "/a{slash}b"]),
        ("R2", &[("Value", "2k")], &["/a{slash}b", "GND"]),
        // Two pins on the same net, which share the current.
        ("U1", &load, &["/supply+", "GND", "/supply+"]),
    ];
    let circuit = circuit(&folder.0, &page(&parts, ""));
    let design = Design::load(&folder.0.join("t.kicad_sch")).unwrap();
    let study = Study::new(&circuit, &Sources::of(&design), Some(".op")).unwrap();
    let all =
        "V(/a/b) V(/supply+) I(R1) I(R2) I(U1:a) I(U1:b) I(U1:c) I(V1) P(R1) P(R2) P(U1) P(V1)";
    assert_eq!(study.signals(".op").unwrap().join(" "), all);
    assert!(!study.signals(".ac dec 1 1 10").unwrap().join(" ").contains("P("));

    let (volt, ampere, watt) = (Unit::VOLT, Unit::AMPERE, Unit::WATT);
    let checks = [
        ("V(/supply+)", 3.0, volt),
        ("v(\"supply+\")", 3.0, volt),
        ("V(/a{slash}b)", 2.0, volt),
        ("V(/supply+, /a/b)", 1.0, volt),
        ("V(R1)", 1.0, volt),
        ("V(U1:a)", 3.0, volt),
        ("I(R1)", 1e-3, ampere),
        ("I(U1:a)", 2e-3, ampere),
        ("i(xu1:B)", -1e-3, ampere),
        ("I(U1:3)", 3e-3, ampere),
        ("I(xu1.r3)", 1e-3, ampere),
        ("I(V1)", -6e-3, ampere),
        ("P(R1)", 1e-3, watt),
        ("P(U1)", 15e-3, watt),
        ("P(U1) + P(V1) + P(R1) + P(R2)", 0.0, watt),
        ("V(R1)/I(R1)", 1e3, Unit::OHM),
        ("2*V(/a/b)-1.5e0", 2.5, volt),
        ("abs(v1:power)", 18e-3, watt),
        ("db(V(/supply+)/V(/a/b))", 20.0 * 1.5f64.log10(), Unit::Decibel),
        ("V(R1) > 0.5 ? 1 : 0", 1.0, Unit::NONE),
        ("max(V(R1), V(R2))", 2.0, volt),
    ];
    let signals = checks.map(|(signal, ..)| signal);
    let found = last(&circuit, &folder.0, ".op", &signals);
    for ((signal, value, unit), found) in checks.iter().zip(found) {
        assert!((found.0 - value).abs() < 1e-9 && found.1 == *unit, "{signal}: {found:?}");
    }
    let small = ["V(/a/b)", "vdb(/a/b)", "V(/a/b)/V(/supply+)", "I(U1:a)"];
    let small = last(&circuit, &folder.0, ".ac lin 1 1k 1k", &small);
    let expected = [2.0 / 3.0, 20.0 * (2.0f64 / 3.0).log10(), 2.0 / 3.0, 2e-3 / 3.0];
    for (found, value) in small.iter().zip(expected) {
        assert!((found.0 - value).abs() < 1e-9, "{found:?} {value}");
    }
}

#[test]
fn follows_a_transient() {
    let folder = Folder::new("transient");
    let parts: [Part; 3] = [
        (
            "V1",
            &[
                ("Sim.Device", "V"),
                ("Sim.Type", "PULSE"),
                ("Sim.Params", "y1=0 y2=1 tr=1n tf=1n tw=1"),
            ],
            &["/in", "GND"],
        ),
        ("R1", &[("Value", "1k")], &["/in", "/out"]),
        ("C1", &[("Value", "1u")], &["/out", "GND"]),
    ];
    let texts = "(text \".meas tran tau WHEN V(/out)=0.632120559\\n.tran 10u 5m\" (at 0 0 0))";
    let circuit = circuit(&folder.0, &page(&parts, texts));
    let design = Design::load(&folder.0.join("t.kicad_sch")).unwrap();
    let study = Study::new(&circuit, &Sources::of(&design), None).unwrap();
    assert_eq!(study.commands, [".tran 10u 5m"]);
    let energy = "integ(P(C1))";
    let signals = ["V(/out)", "1u*deriv(V(/out))", "I(C1)", energy, "nothing(1)", "V(/none)"];
    let mut done = 0.0;
    let mut progress = |part| {
        done = part;
        true
    };
    let signals = signals.map(str::to_owned);
    let record = study.run(&study.commands[0], &signals, &mut progress).unwrap();
    assert_eq!((record.problems.len(), done), (2, 1.0));
    let (tau, unit) = study.measures[0].take(&record).unwrap();
    assert!((tau - 1e-3).abs() < 2e-6 && unit == Unit::SECOND, "{tau}");
    let middle = record.axis.len() / 2;
    let value = |curve: usize, at: usize| match &record.curves[curve].samples {
        Samples::Real(values) => values[at],
        Samples::Complex(_) => f64::NAN,
    };
    assert!((value(1, middle) / value(2, middle) - 1.0).abs() < 1e-3);
    // Half a microjoule is in the capacitor when it is full.
    let end = value(0, record.axis.len() - 1);
    assert!((value(3, record.axis.len() - 1) / (0.5e-6 * end * end) - 1.0).abs() < 1e-3);
    assert_eq!(record.curve(energy).unwrap().unit.symbol(), "J");
}

#[test]
fn finds_the_workbook() {
    let folder = Folder::new("workbook");
    let load = |name: &str| {
        let path = folder.0.join(name);
        std::fs::write(&path, page(&[], "")).unwrap();
        Workbook::of(&Design::load(&path).unwrap()).map(|workbook| workbook.tabs[0].command.clone())
    };
    let tab = |command: &str| format!("{{\"tabs\": [{{\"commands\": [\"{command}\"]}}]}}");
    std::fs::write(folder.0.join("a.wbk"), tab(".op")).unwrap();
    std::fs::write(folder.0.join("other.wbk"), tab(".tran 1u 1m")).unwrap();
    let project = "{\"schematic\": {\"ngspice\": {\"workbook_filename\": \"other.wbk\"}}}";
    std::fs::write(folder.0.join("b.kicad_pro"), project).unwrap();
    assert_eq!(load("a.kicad_sch").as_deref(), Some(".op"));
    assert_eq!(load("b.kicad_sch").as_deref(), Some(".tran 1u 1m"));
    assert_eq!(load("c.kicad_sch"), None);
}
