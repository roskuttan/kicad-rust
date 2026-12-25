# Importing other PCB formats
Goal: every format, one click, nothing to clean up afterwards, better than other tools.

## State
- 2026-12-25: on main: Altium boards (PR 66, window PR 78), schematics (PR 93), whole projects (PR 100). Crates `import` (model, project writer, report, `join` of schematic and board), `altium`, `formats` (knows files by content). Command `ecad import FILE [FOLDER]`; the window opens the files directly and shows the notes, which also stay in `import-notes.txt`.
- Libraries (SchLib, PcbLib, IntLib) on main since PR 105: `ecad_formats::read_library(name, bytes) -> Option<Library>`. `ecad-parts` stores them.
- Eagle boards (crate `eagle`; XML of version 6+ and the binary files before it) on main since PR 118. Autodesk ended Eagle on June 7, 2026, so its users need a new home.
- Eagle schematics (XML and binary), joined with the board of the same name, on main since PR 129.
- Eagle libraries (.lbr, XML and binary) through `read_library`, on main since PR 132.
- Next: EasyEDA, others by use; then DXF in and STEP out.

## Decisions
- Imports become KiCad 10 files, so KiCad 10 and 11 can open them. Nothing is dropped quietly: it goes into the report.
- Poured copper stays as the other program had it. Only zones without copper (planes) are poured with `ecad-fill`.
- Simple bodies become STEP files (`ecad_import::models`). KiCad leaves them out.
- Opening a board or sheet that a project file lists brings the whole project over.
- Nets get the names of the schematic. Designators are never changed; where schematic and board differ in the original, the report lists it.

## How it is checked
- Test designs: `qa/data/pcbnew/plugins` and `qa/data/eeschema/plugins` of KiCad's source. Some have licences that forbid commercial use, so none are in our repo.
- KiCad 11's design check of each result, KiCad's own import of the same file, and pictures.
- Whole projects: `ecad update` must find 0 changes, and KiCad's `pcb drc --schematic-parity` 0 differences.
- KiCad's check stops counting at 199 findings per kind, so 199 means "199 or more".
- 2026-12-25: 10 of 10 Altium test boards import with no open connection; 326 of 326 models stand where KiCad's import puts them; 14 of 14 sheets have the nets of KiCad 11's import.
