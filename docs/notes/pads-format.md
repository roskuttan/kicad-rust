# Boards of PADS

What was measured on the test files of KiCad's source (`qa/data/pcbnew/plugins/pads`, 41 `.asc`,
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
  offset`). Layers -2, -1 and 0 are the side of the part, the other side and all between.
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

Plan for `crates/pads/src/board`, along `crates/cadence/src/allegro/board`:

- `layers.rs` (written): the films say which of our layers something is on. What no film shows goes
  to a user layer.
- `pads.rs` (written): pads, vias, solder mask and paste, also from the films. For parts on the
  back, the settings of the film are those of the back and the layers of the padstack those of the
  front.
- `mod.rs`: nets, routes without what is there twice, vias, items (board outline to the edge,
  `COPCUT` to an area without copper, keepouts on layer 0 for all copper), texts, test points,
  jumpers, clusters and items with several pieces as groups, then the last steps as in `board()` of
  `crates/cadence/src/lib.rs`.
- `parts.rs`: footprints in their own frame, `flip` for the back, then the angle is 180 minus that
  in the file (check it by the ends of tracks at pads). The first label with the reference on the
  silkscreen is the field, the others are texts. Layer 20 is the courtyard. Heights give bodies.
  Attributes become fields, but not `Rules.`, `DFT.`, `Routing.` and `Strategy.`.
- `zones.rs`: one zone for each border with the copper as it was poured; `merge_zones`,
  `rank_zones`. `dims.rs`: items with arrows become dimensions. `stackup.rs`, `rules.rs`: every
  distance by kind of thing, class, pair of classes and layer.
- Where KiCad's import is weak: distances by things and layers, spokes of poured copper, copper in
  decals that belongs to pads, keepouts in decals, pads that differ by layer, texts, stackup,
  attributes, jumpers, clusters, the solder mask.
