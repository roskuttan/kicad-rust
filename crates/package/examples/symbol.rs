//! Makes a symbol from a table of pins: `symbol NAME < table.txt > NAME.kicad_sym`

use ecad_package::{PinTable, Symbol};
use std::io::Read;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut text = String::new();
    std::io::stdin().read_to_string(&mut text)?;
    let table = PinTable::read(&text, 0);
    for (line, text) in &table.left_out {
        eprintln!("line {line} has no pin: {text}");
    }
    let name = std::env::args().nth(1).ok_or("symbol NAME < table.txt")?;
    let made = Symbol { name, pins: table.pins, ..Symbol::default() }.make()?;
    print!("{}", made.text);
    Ok(())
}
