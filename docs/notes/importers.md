# Importing other PCB formats
Goal: every format, one click, nothing to clean up afterwards, better than other tools.

## State
- On main (2026-12-25): Altium boards (PR 66, window 78), schematics (93), whole projects (100), libraries (105). Eagle boards (118), schematics (129), libraries (132), today's XML and the old binary files. Autodesk ended Eagle on June 7, 2026. EasyEDA Standard (140) and Pro (147), all of it: `easyeda-import.md`, `easyeda-pro-format.md`.
- Allegro and OrCAD's board program, from version 16 on: boards with their rules, groups and dimensions, and footprints (`.dra`), crate `cadence`. Its format: `allegro-format.md`.
- PADS: boards from its text files (`.asc`, also those of Pulsonix and EasyEDA), crate `pads`. Its format, and where KiCad reads it wrong: `pads-format.md`.
- OrCAD Capture: schematics (`.DSN`, `.OPJ`), joined with the Allegro board that has the same parts and nets, variants, and symbol libraries (`.OLB`), also in `cadence`. Its format: `capture-format.md`.
- Whole folders and zips (PR 151): crate `migrate` (`Plan::look`, `Plan::run`), command `ecad import FOLDER`, in the window by dropping a folder or "Bring over a folder" (`app/src/bring.rs`).
- Crates `import` (model, project writer, report, `join` of schematic and board), `altium`, `eagle`, `easyeda`, `formats` (knows files by content; `kind(path)` says what a file is and which others it brings along, also for formats we cannot read yet). Command `ecad import FILE [FOLDER]`; the window opens the files directly and shows the notes, which also stay in `import-notes.txt`. Libraries: `ecad_formats::read_library(name, bytes) -> Option<Library>`, used by `ecad-parts`.

## A new format needs
A crate that gives `ecad_import::Import` (and a `Library`), a line each in `formats/src/lib.rs` `read`, `ENDINGS`, `kind.rs` and `library.rs`, and in `parts/src/found.rs` and `app/src/add_parts.rs` for libraries.

## Next
1. The rest of PADS: files of the program itself (`.pcb`), schematics, libraries. Then DipTrace, CADSTAR, P-CAD, LTspice, Sprint-Layout, gEDA, Easy-PC, Target 3001. KiCad 11's readers are the start (`pcbnew/pcb_io`, `eeschema/sch_io`).
2. DXF board outlines in, STEP out (look first at what `space`, `solid` and `fab` have).
Left over for Allegro: files before version 16, thermal settings of areas, the title. On KiCad's largest test board (VCU118) its design check still finds many small distances between vias and poured copper (0.1016 mm where a rule says 0.127) and pair gaps; whether the original has them too is not known.
Left over for Capture: no real `.OLB`, no design with variants and no real pair of schematic and board was there to try.
Left over for Altium: `.LibPkg`, `.DbLib`, several files in one sheet symbol, Protel 99.

## Decisions
- Imports become KiCad 10 files, so KiCad 10 and 11 can open them. Nothing is dropped quietly: it goes into the report.
- Poured copper stays as the other program had it. Only zones without copper (planes) are poured with `ecad-fill`.
- Simple bodies become STEP files (`ecad_import::models`). KiCad leaves them out.
- Opening a board or sheet that a project file lists brings the whole project over. A file or project with several designs or boards gives a project each.
- Nets get the names of the schematic. Designators are never changed; where schematic and board differ in the original, the report lists it.
- Folders: the old files are never touched; libraries keep their names (`My_` in front if a built-in one is called so) in the folder of own parts.

## How it is checked
- Test designs: `qa/data/pcbnew/plugins` and `qa/data/eeschema` of KiCad's source. Some have licences that forbid commercial use, so none are in our repo.
- KiCad 11's design check of each result, KiCad's own import of the same file, and pictures. Damaged files must not crash it. The same file must give the same result every time.
- Whole projects: `ecad update` must find 0 changes, and KiCad's `pcb drc --schematic-parity` 0 differences. KiCad's check stops counting at 199 findings per kind.
