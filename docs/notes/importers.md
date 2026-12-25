# Importing other PCB formats
Goal: every format, one click, nothing to clean up afterwards, better than other tools.

## State
- On main (2026-12-25): Altium boards (PR 66, window 78), schematics (93), whole projects (100), libraries (105). Eagle boards (118), schematics (129), libraries (132), today's XML and the old binary files. Autodesk ended Eagle on June 7, 2026.
- Crates `import` (model, project writer, report, `join` of schematic and board), `altium`, `eagle`, `formats` (knows files by content). Command `ecad import FILE [FOLDER]`; the window opens the files directly and shows the notes, which also stay in `import-notes.txt`. Libraries: `ecad_formats::read_library(name, bytes) -> Option<Library>`, used by `ecad-parts`.
- In work: EasyEDA, crate `easyeda`, on branch `claude/project-thread-4r9ofm` (not merged; its commit texts say what is missing). Format and plan: `easyeda-import.md`.

## Next
1. EasyEDA Standard boards, schematics (joined with the board), libraries through `read_library`; then EasyEDA Pro.
2. Own part libraries, and many projects in one go.
3. Other formats by how many people use them. KiCad 11 can read CADSTAR, PADS, P-CAD, OrCAD, DipTrace, LTspice, Easy-PC, Target 3001: its code is the start.
4. DXF board outlines in, STEP out (look first at what `space`, `solid` and `fab` have).
Left over for Altium: `.LibPkg`, `.DbLib`, libraries listed in a `.PrjPcb`, several files in one sheet symbol, Protel 99.

## Decisions
- Imports become KiCad 10 files, so KiCad 10 and 11 can open them. Nothing is dropped quietly: it goes into the report.
- Poured copper stays as the other program had it. Only zones without copper (planes) are poured with `ecad-fill`.
- Simple bodies become STEP files (`ecad_import::models`). KiCad leaves them out.
- Opening a board or sheet that a project file lists brings the whole project over.
- Nets get the names of the schematic. Designators are never changed; where schematic and board differ in the original, the report lists it.

## How it is checked
- Test designs: `qa/data/pcbnew/plugins` and `qa/data/eeschema` of KiCad's source. Some have licences that forbid commercial use, so none are in our repo.
- KiCad 11's design check of each result, KiCad's own import of the same file, and pictures. Damaged files must not crash it.
- Whole projects: `ecad update` must find 0 changes, and KiCad's `pcb drc --schematic-parity` 0 differences. KiCad's check stops counting at 199 findings per kind.
