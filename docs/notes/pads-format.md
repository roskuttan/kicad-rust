# Boards of PADS

What was measured on the test files of KiCad's source (`qa/data/pcbnew/plugins/pads`, 42 `.asc`,
nine of them with a `.pcb` twin). The reader for text files is `crates/pads/src/text`, the model
it fills `crates/pads/src/design.rs`, and `cargo run -p ecad-pads --example look -- [-l] [-p] FILE`
prints what is in a file.

## Text files (`.asc`)

- Head: `!PADS-POWERPCB-V9.5-MILS! DESIGN DATABASE ASCII FILE 1.0`. Units: BASIC (1/38100 mil, or
  2/3 nm), MILS, METRIC, INCHES. `250L` after the version is the mode with 250 layers (EasyEDA
  writes it, with layers 121 to 134). Text is UTF-8 or Windows 1252.
- Libraries: `*PADS-LIBRARY-PCB-DECALS-V9*`, `-PART-TYPES-`, `-LINE-ITEMS-`, `-SCH-DECALS-`.
- Files of Pulsonix have `*SIG*`, no table of layers and no films. Their labels lie on layer 10
  (front) and 11 (back), and are given as they are seen on the board.
- Items: `NAME TYPE X Y PIECES [FLAGS] [TEXTS] [SIGNAL]`. Pieces have a line style from version
  9.4 on; the remark line above tells. The corner of an arc has 8 numbers: place, begin and sweep
  in tenths of a degree, box. It ends at the next corner.
- Pads: only the first row of a stack has the drill, then `P` or `N`, then a slot (`angle length
  offset`). Layers -2, -1 and 0 are the side of the part, all inside and the other side.
  Thermals: `RT angle outer spoke spokes` in decals, `RT outer angle spoke spokes` in vias.
- Labels of parts are in the frame of the part before it is turned over: on the back, the first
  and the last layer change places and `M` toggles. A label of a part replaces that of its decal
  for the same attribute; those missing come from the decal. `NONE` is not shown, `ORTHO` stays
  upright.
- `UP` hangs below its point, `DOWN` stands on it. The height of a text counts the room around
  the letters: KiCad measured 0.64 (width) and 0.69 (height) of it for the letters.
- Parts on the back are turned first and then mirrored left to right.
- Routes: layer and width of a point are those of the way to the next one, 0 is unrouted, 65 the
  last. A point with CW or CCW is the center of an arc from the point before to the one after.
  Trunks that ways share are there several times. `TEARDROP P w l` and `N w l` are hundredths of
  the pad, always 90 90 here.
- Poured copper: `HATOUT` minus `VOIDOUT`, then larger by half the width of its line, and the
  spokes `PADTHERM` and `VIATHERM` (those without a width are placeholders). `POUROUT` is the
  border. The lowest priority is the strongest. Some files have borders only.
- Rules: `LAYER DATA` and `RULES_SECTION PARENT` use the unit of the file, `MILS` and `METRIC`
  say their own. Values nobody set: MAX_LENGTH 50000 mil.
- Values of the stackup nobody set: 10 mil between layers, copper 51435 nm, 4.3.
- Films (`CAM`) say what the factory gets: which layers, pads, vias, texts, outlines of parts, and
  how much larger pads are (a quarter of a millimetre and so on; half of it on each side). Vias are
  almost never on the films of the solder mask, so they are tented.
- `Geometry.Height` is the height of a part: `0.5mm`, `50.00mil` or `900000dbunit` (2/3 nm).
- Test points: side 0 is the back, 1 the front.

## Files of the program itself (`.pcb`), not read yet

From KiCad's `pads_binary_parser.cpp`; read it again when writing this.

- `00 FF`, version (u16 at 2: 0x2017, 0x2019, 0x2021, 0x2022, 0x2024 to 0x2027), a directory of
  16 bytes for each section from 6 on, and 42 bytes at the end. Lengths are BASIC units moved by an
  origin (head +60, +64), angles 1/1,800,000 degree. Many records are stored rotated.
- Sections: 1 setup, 4 padstacks, 5 their layers, 8 texts, 9 strings, 10 owners of drawings, 11
  pieces, 12 corners, 13 arcs, 14 decals, 15 pins, 17 part types, 19 their pins, 22 parts, 23 nets,
  24 connections, 41 distances, 48 pairs, 49 rules, 52 to 55 pours, 60 vias, 62 to 64 routes, 66
  classes, 67 rules between classes, 68 clusters, 69 stackup.

## How a design becomes a board

In `crates/pads/src/board`, along `crates/cadence/src/allegro/board`; `import` in `lib.rs` does the last
steps. All 42 text files of KiCad 11.0.0 (`qa/data/pcbnew/plugins/pads`) become projects.

- `layers.rs`: the films say which of our layers something is on. What no film shows goes to a user
  layer. `turned` is the layer that takes the place of another when a part is turned over.
- `pads.rs`: pads, vias, solder mask and paste, also from the films. For parts on the back, the
  settings of the film are those of the back and the layers of the padstack those of the front.
- `mod.rs`: nets, routes without what is there twice, vias, items, texts, test points, groups.
- `parts.rs`: a footprint is built as on the front, then `flip`; its angle is then 180 minus that in
  the file. Pins that a net has and the footprint does not are in the report.
- `zones.rs`: one zone for each border with the copper as it was poured, cut-outs, planes, teardrops.
- `dims.rs`, `stackup.rs`, `rules.rs`: dimensions, layers and every distance by kind of thing, class,
  pair of classes and layer. The weakest rule comes first, as the last one that fits wins in KiCad.

## What the checks showed

Checked with KiCad 11.0.0: its own import of the same files, its design check, and pictures of both on
top of each other. `cargo run -p ecad-pads --example against -- OURS KICADS` compares two boards. Places
and sizes of pads, vias and tracks are the same but for what follows, where the design check and the
copper in the files say that KiCad's import is wrong:

- Rows of padstacks: -1 is for the layers inside, 0 for the other side. With both exchanged (as in
  KiCad's import), square first pins short tracks inside, and poured copper is too near.
- Part types can give pins other names (`K A` after the gates, by the order of the footprint). KiCad
  loses the nets of such pins. Pulsonix writes joined pins there (`1,2,3`); nets have the numbers.
- Filled copper (`COPCLS`, `COPCIR`) ends at its outline; the pen stays inside. With half the pen
  around it, two boards get shorts. Poured copper (`HATOUT`) does get half the pen around it.
- `UP` and `DOWN`: KiCad has them the other way round. On every larger board fewer labels lie on pads
  as we have them, such as 46 instead of 294 on MC4_PLUS_CSHAPE.
- KiCad 11 drops the drill of pads whose copper differs by layer.
- Poured copper keeps the distances of the rules to a few thousandths of a millimetre, so the zones are
  right as they come, without a refill. Exceptions are in the files: parts moved after pouring
  (Pulsonix), a rule for a net that came later (Dexter), teardrops, which PADS pours around as if they
  were not there.

Not sure: how long teardrops are (nothing here shows it; hundredths of the pad, from its middle), and
how far labels start from their point (KiCad moves them by 0.35 mm; that would fit a little better).
`COPPER` with a 2 in the place of the flags (two boards, never with a net) lies on several nets; it is
kept as it is.

Left over: files of the program itself (`.pcb`), schematics, libraries, and wire bridges, which the
report names as lost.
