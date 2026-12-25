# EasyEDA import (crate `easyeda`)
Standard is on main (PR 140, 2026-12-25): boards, schematics, projects, libraries, several designs in one file. Pro is next, on branch `claude/project-thread-4r9ofm`.
Test files in KiCad's source: `qa/data/pcbnew/plugins/easyeda`, `qa/data/eeschema/io/easyeda`; Pro: `.../plugins/easyedapro` (4 projects of version 2, one `.epro2` of version 3, two `.elibz2`, one `.efoo`). KiCad's readers: `pcbnew/pcb_io/easyeda`, `eeschema/sch_io/easyeda`, `common/io/easyeda` and the same with `easyedapro`.

## Format (Standard)
- JSON. docType 1 sheet, 2 symbol, 3 board, 4 footprint, 5 list of sheets (`schematics[]`), 14 board module. Often inside `dataStr` (object or text), or as a zip.
- 1 unit = 10 mil, y down, zero at head `x`,`y`. Lines split by `~`, inside parts by `#@$`, part values by a backtick. What is in a part has absolute, already turned places.
- Holes give the radius. SOLIDREGION with two ids and flag 1 = teardrop; on layer 11 or type `npth` = cut-out; type `cutout` on copper = no poured copper there.
- COPPERAREA: 10 = poured copper as JSON of paths (`[[]]` = poured and nothing left, so it must not be poured again), 13 order (small first = stronger).
- Layer 19 SVGNODE = outline of the 3D model, `title` has the height as `-H1.1`. The models themselves are only on their servers.
- Angles of parts, pins and flags go against the clock, those of texts with it. Parts on the back: angle minus 180.

## Format (Pro)
- Zip. Version 2: `project.json` (boards name a schematic and a PCB; devices, symbols, footprints), `SHEET/<schematic>/<n>.esch`, `PCB/*.epcb`, `SYMBOL/*.esym`, `FOOTPRINT/*.efoo`, `POUR/*.ecop`, `BLOB`, `FONT`. A JSON list per line: `["WIRE",id,...]`. Version 3: `project2.json` and one `.epru`.
- symbolType: 2 part, 18 power, 19 port, 20 page frame, 22 short.

## Decisions
- Better than KiCad's import: a net name counts on all sheets (KiCad loses it), equal parts share one symbol (found by comparing drawings in all 8 orientations, `sheet/known.rs`), board joined with schematic, simple 3D bodies, a report.
- Several boards: each gets the schematic with most designators in common; the first design is the one with most parts, the others go into folders of its project (`Import.more`).
- `.json` and `.zip` can be designs or parts: `ecad_formats::is_design` decides in the window.

## Checks
Results: nets 105/105 and 15/15 as in KiCad; the smart watch zip has one difference in KiCad's parity check, C17, which is real.
