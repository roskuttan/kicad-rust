//! Measures how long it takes to look at the built-in libraries and to take parts out.

use ecad_library::{Libraries, Places, pack::built_in};
use std::time::Instant;

fn main() {
    let start = Instant::now();
    let pack = built_in();
    println!("index: {:?}, {} symbol libraries", start.elapsed(), pack.symbols.len());
    let libraries = Libraries::with(&Places { built_in: true, ..Places::default() });
    for id in std::env::args().skip(1) {
        let start = Instant::now();
        let symbol = libraries.symbol(&id).map(|s| s.doc.node_count());
        let found = symbol.or_else(|_| libraries.footprint(&id).map(|f| f.doc.node_count()));
        match found {
            Ok(nodes) => println!("{id}: {:?}, {nodes} nodes", start.elapsed()),
            Err(e) => println!("{id}: {e}"),
        }
    }
}
