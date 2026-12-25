# Old kicad files

- Crate `ecad-legacy`: `.sch` pages and `.lib`/`.dcm` libraries, given as the text of today's files (version 2025, so KiCad 9 and later read them).
- `Design::load("x.sch")` works. All pages then have `.kicad_sch` paths and `Design::is_converted` is true: nothing is on disk yet, so the first save must write every page and must not silently overwrite `.kicad_sch` files that are there.
- Command: `ecad convert FILE...` (`--replace` to overwrite). Commands that change schematics refuse `.sch` and name this one. `ecad_library` reads `.lib` libraries of the tables by itself.
- 2026-12-25 checks: 2,839 symbols, 7,032 items on 27 pages and 14 of 14 netlists as in KiCad 11. KiCad itself loses some symbols that we find (aliases, projects whose cache is lost).
- KiCad 11's `kicad-cli` cannot convert `.sch` files; the comparison files came from a private build with a patched `sch upgrade`. Env for the tests: `ECAD_OLD_LIBRARIES`, `ECAD_OLD_SCHEMATICS`.
- `ecad-parts` has a second, more lenient `.lib` reader for downloaded parts.
- Projects (`.pro`): `ecad_project::settings_beside(page)` gives the settings of `.kicad_pro` or else `.pro`, always use it for reading. `ecad convert x.sch` writes a `.kicad_pro` too, and so does the first change of a setting. Net classes of KiCad 5 are in the board file and are read from there (`ecad-rules`).
- Trap: `kicad-cli` ignores a `.pro`; copy it to `NAME.kicad_pro` (old content) and it takes it over as the window does. KiCad 11 then draws a `~` at pins without a name, we do not.
- Not done: footprint libraries and boards from before KiCad 4.
