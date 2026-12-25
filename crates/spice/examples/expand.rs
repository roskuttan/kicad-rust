//! Expands netlists and says what they contain: `cargo run --example expand -- FILE...`

use ecad_spice::{Dialect, Netlist};

fn main() {
    for path in std::env::args().skip(1) {
        let read = Netlist::open(path.as_ref(), Dialect::LTSPICE_PSPICE);
        match read.and_then(|netlist| netlist.circuit(netlist.temperature())) {
            Ok(circuit) => {
                println!(
                    "{path}: {} nodes, {} elements, {} models",
                    circuit.nodes.len(),
                    circuit.elements.len(),
                    circuit.models.len()
                );
                if std::env::var_os("ECAD_LIST").is_some() {
                    for element in &circuit.elements {
                        let nodes: Vec<_> =
                            element.nodes.iter().map(|&n| circuit.nodes[n].as_str()).collect();
                        println!("  {} ({}) {:?}", element.name, nodes.join(" "), element.kind);
                        println!("    {:?}", element.settings.0);
                    }
                    for model in &circuit.models {
                        println!("  {} {} {:?}", model.name, model.kind, model.settings.0);
                    }
                }
            }
            Err(error) => println!("{path}: {error}"),
        }
    }
}
