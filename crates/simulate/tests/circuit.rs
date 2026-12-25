//! Whole schematics.

use ecad_schematic::{Design, Nets};
use ecad_simulate::{Circuit, Sources};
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
