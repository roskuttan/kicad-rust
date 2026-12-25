//! Jobs that turn parts of KiCad's source into data files for this project.
//!
//!     cargo run -p xtask -- stroke-font ../kicad

use std::error::Error;
use std::path::Path;

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["stroke-font", kicad] => stroke_font(Path::new(kicad)),
        _ => Err("usage: xtask stroke-font KICAD_SOURCE".into()),
    }
}

/// Writes one line per glyph, starting at the space character, in the Hershey-like code of the
/// original: two letters per point, relative to 'R'.
fn stroke_font(kicad: &Path) -> Result<(), Box<dyn Error>> {
    let source = std::fs::read_to_string(kicad.join("common/newstroke_font.cpp"))?;
    let table = source
        .split_once("newstroke_font[] =")
        .ok_or("glyph table not found")?
        .1;
    let mut out = String::new();
    let mut count = 0;
    for line in table.lines() {
        let line = line.trim();
        if line.starts_with("};") {
            break;
        }
        let Some(rest) = line.strip_prefix('"') else {
            continue;
        };
        let mut chars = rest.chars();
        loop {
            match chars
                .next()
                .ok_or_else(|| format!("unterminated glyph: {line}"))?
            {
                '"' => break,
                '\\' => out.push(chars.next().ok_or("dangling escape")?),
                c => out.push(c),
            }
        }
        out.push('\n');
        count += 1;
    }
    let to = Path::new(env!("CARGO_MANIFEST_DIR")).join("../text/data/newstroke.txt");
    std::fs::write(&to, out)?;
    println!("{count} glyphs written to {}", to.display());
    Ok(())
}
