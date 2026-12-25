# Schematic parts

- Libraries: `ecad_library::Libraries::for_project(folder)` reads both tables; `.footprint("Lib:Name")`, `.symbol("Lib:Name")`; `Library::read_symbols()` for choosers.
- Placing (crate schematic): `Edit::add_symbol(&symbol.doc, &symbol.id, at, unit)`, or `ecad place SCHEMATIC LIB:NAME X Y`. KiCad's ERC finds no difference to the libraries.
- Fields (crate scene, inside `Design::edit_all`): `place_fields(all, page, &nodes, avoid)` after placing, `keep_fields_beside` after turning. Same as KiCad 11 on 9,881 of 9,892 symbols.
- Numbering (crate schematic, inside `edit_all`): `all.number(&parts, Renumber::New | All | AllAndRegroup | Copies, &rules)`, `all.number_symbols(page, &nodes, which)` for new or pasted symbols, `Design::numbers` to preview; rules are in `Project::numbers`. Command: `ecad number SCHEMATIC`. Same as KiCad 11 on 230 projects, except for copies where KiCad itself gives one unit twice.
- Not done in numbering: suffixes for reused sheets (new in KiCad 11, off by default), writing `used_designators` back to the project.
- Parts of a schematic: `Design::components`. Board from schematic: `ecad_update::{links, preview, apply}`, or `ecad update SCHEMATIC BOARD`. Checked with KiCad's `pcb drc --schematic-parity` on 18 demo projects.
- KiCad's own answers for fields and numbers came from a private build of its `eeschema_jobs_handler.cpp` that prints them; env `ECAD_FIELDS`, `ECAD_NUMBERS` name the folders with them for the tests.
