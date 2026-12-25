use ecad_geom::{Pt, parse_mm};
use ecad_library::Libraries;
use ecad_schematic::Renumber;
use std::path::Path;
use std::process::ExitCode;

/// Puts a symbol on the first page. With `*` for the name, all of the library in rows.
pub fn run(schematic: &str, id: &str, place: &[&str]) -> crate::Outcome {
    let mm = |i: usize| {
        place.get(i).map_or(Some(50_800_000), |s| parse_mm(s)).ok_or("expected X Y in mm")
    };
    let start = Pt { x: mm(0)?, y: mm(1)? };
    if start.x.abs().max(start.y.abs()) > 2_000_000_000 {
        return Err("a page ends at 2000 mm".into());
    }
    let mut design = crate::convert::load_to_change(schematic.as_ref())?;
    let folder = Path::new(schematic).parent().unwrap_or(Path::new(""));
    let libraries = Libraries::for_project(folder);
    let symbols = match id.strip_suffix(":*") {
        Some(library) => {
            let found = libraries.symbols.iter().find(|l| l.name == library);
            let all = found.ok_or("there is no such library")?.read_symbols()?;
            all.names().map(|n| all.symbol(n)).collect::<Result<Vec<_>, _>>()?
        }
        None => vec![libraries.symbol(id)?],
    };
    let page = design.sheets[0].page;
    design.edit_all("Place", |all| {
        let mut new = Vec::new();
        let mut e = all.page(page);
        for (i, s) in symbols.iter().enumerate() {
            let (column, row) = (i as i32 % 10, i as i32 / 10);
            let at = start + Pt { x: column * 50_800_000, y: row * 50_800_000 };
            new.push(e.add_symbol(&s.doc, &s.id, at, 1)?);
        }
        all.number_symbols(page, &new, Renumber::New)?;
        ecad_scene::place_fields(all, page, &new, false)
    })?;
    let (path, page) = &design.pages[page];
    std::fs::write(path, page.doc.write(Default::default()))?;
    eprintln!("{} symbols placed", symbols.len());
    Ok(ExitCode::SUCCESS)
}
