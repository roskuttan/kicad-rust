# EasyEDA import (crate `easyeda`)
Branch `claude/project-thread-4r9ofm`, started 2026-12-25. Test files in KiCad's source: `qa/data/pcbnew/plugins/easyeda` (3 boards, 1 schematic, a zip with both), `qa/data/eeschema/io/easyeda`, Pro: `.../plugins/easyedapro`. KiCad's readers: `pcbnew/pcb_io/easyeda`, `eeschema/sch_io/easyeda`, `common/io/easyeda` and the same with `easyedapro`.

## Format (Standard)
- JSON. docType 1 sheet, 2 symbol, 3 board, 4 footprint, 5 list of sheets (`schematics[]`), 14 board module. Often inside `dataStr` (object or text), or as a zip.
- 1 unit = 10 mil, y down, zero at head `x`,`y`. Lines split by `~`, inside parts by `#@$`, part values by a backtick. What is in a part has absolute, already turned places.
- Holes give the radius. SOLIDREGION with two ids and flag 1 = teardrop; on layer 11 or type `npth` = cut-out; type `cutout` on copper = no poured copper there.
- COPPERAREA: 1 width, 2 layer, 3 net, 4 path, 5 clearance, 6 style, 8 thermal (direct/spoke), 9 keep islands, 10 poured copper as JSON of paths (`[[]]` = poured and nothing left, so it must not be poured again), 13 order (small first = stronger), 18 spoke width.
- Layer 19 SVGNODE = outline of the 3D model, `title` has the height as `-H1.1`; 99 body, 100 leads, 101 marks. The models themselves are only on their servers.
- Schematic: W wires, N net labels, F flags (`part_netLabel_netPort` = port, others power), J junctions, O no-connect, T text, PL PG PT A R E drawings, I pictures, LIB parts with P pins; package `NONE` = page frame, not on the board. DRCRULE.Default: trackWidth, clearance, viaHoleDiameter (via size), viaHoleD or viaHoleDrill.

## Plan
- Better than KiCad's import: nets with one name are the same on all sheets (KiCad keeps labels local and loses them), equal parts share one symbol and one footprint, board joined with schematic, all boards of a zip, simple 3D bodies, a report.
- Parts on the back: angle minus 180. Texts are sized and placed by the letter lines in the file.
- Several boards in one zip: the schematic goes to the one with most designators in common; the others become projects of their own.
- Then `read_library` for docTypes 2 and 4 and the parts of a design; then hook into `formats`, command help and window (`.json`, `.zip`); then Pro (`.epro`, `.epro2`, `.elibz2`, `.efoo`).
