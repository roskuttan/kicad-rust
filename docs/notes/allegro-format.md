# Allegro files (code: `crates/cadence/src/allegro`)
Binary files of blocks with keys; the layout depends on the version (16.0 to 19). KiCad's reader (`pcbnew/pcb_io/allegro`) was the start; what follows was measured on the boards of KiCad's test data, and what is a guess says so. `cargo run -p ecad-cadence --example allegro -- FILE [blocks|on|groups|rules|dimensions]` shows what is in a file.

## Fields (`Block::Field`, by code)
- Component: 0x02 value, 0x03 tolerance, 0x05 part number, 0x17 height as text, 0x110 height, 0xc4 device type.
- Part of the netlist: 0x113 not fitted, 0x7f primary device, 0x103 number, 0x1a room. Its function: 0x37 and 0x19c logical path, 0x34 name, 0x35 gate, 0xea `pstchip.dat`, 0x6f0 place on the sheet.
- Footprint: 0x4d path of the library, 0x119 class, 0x345 3D model, 0x346 its place, 0x35d mapping.
- Areas: 0x10f height from, 0x110 height to, 0x3f fixed, 0x88 clip group. Keepouts: 0x153 vias allowed, 0x25b tracks allowed, 0x16a made by a boundary (flag 0x1000, class 0x18), 0x31e unknown. Vias: 0x4c test point.
- 0x3e80 + n is the user's own property n. Shape tables: 0x149 number of the dynamic shape, 0xc, 0xd, 0x8f, 0xf8 kinds of connection, 0x124, 0x125, 0xd9, 0xa oversizes, 0x168 smallest area (all guesses).

## Rules
- Fields of nets and tables: 0x1a0 physical set, 0x1a1 spacing set, 0x25f same-net set (the value is the key of the set's name; 0x03xxxxxx is an index into the names of definitions 0x03), 0x55 width, 0x5c neck, 0x173 most width, 0x1fb most neck length, 0x5b vias, 0x6f phase tolerance in a pair, 0x11e length `min:max` with a unit, 0x63 target of a match group, 0x27 voltage, 0x1a2 on classes: 2 physical, 4 spacing, 6 both.
- What holds, first to last: the net's own field, Xnet, pair, bus, interface, class, the set DEFAULT. In a region, the physical set DEFAULT means that nets keep their own.
- Physical sets, 14 numbers for each layer: 1 width, 2 neck, 3 neck length, 5 most width, 7 pair gap, 8 neck gap, 9 neck width of pairs, 10 least gap of pairs, 11 and 12 tolerances of the gap. Before 17.2 all indexes are one less, also in spacing sets.
- Spacing sets: through pin to through pin 2, SMD 3, via 4, line 5, shape 6; SMD to SMD 8, via 9, line 10, shape 11; via to via 13, line 14, shape 15; line to line 17, shape 18; shape to shape 19; blind via to blind 20, through pin 21, SMD 22, via 23, line 24, shape 25; test pins 29 to 37, test vias 38 to 43; hole to through pin 44, SMD 45, via 46, line 47, shape 48, hole 49 (75 from 17.5); microvia to line 52. The same distances as fields begin at 0x1ce.
- Hole to hole in files of 16.6 can be a value that was never checked. Poured copper keeps the distance of the nets where a region asks for more.

## Tables (`Block::Table`, by kind) and memberships
0x15 net class, 0x16 region, 0x06 match group, 0x102 Xnet, 0x103 pair, 0x104 bus, 0x11e and 0x117 interface, 0x05 pin pairs, 0x0c nets of shapes, 0x01 part groups and modules, 0x107 reports, 0x110 drill legends and groups of drawings, 0x11 groups of drawings, 0x20 layers of dynamic shapes, 0x23 dimensions.

## Other things
- Dimensions: a footprint called `*_DIMENSION` and a table 0x23 whose field 0x2f4 has 15 numbers for linear ones: 4, 5 first place, 6, 7 the way to its end, 8, 9 second place, 10, 11 the same, 12, 13 place of the text, 14 distance of the line. The footprint lies at the first place and its angle is the direction. The places can be those before it was moved; only their difference is right.
- Pin names: pad to `PinNumber` (0x11) to `PinName` (0x10).
- Flags of copper layers: 0x100 drawn as a negative, 0x200 and 0x400 pads of pins and vias left out where nothing connects (which is which is a guess). Films say what is manufactured.
- `.dra`: pins are blocks 0x29, their numbers are texts; the footprint is called like the file.
- `.brd` files before version 16 are of another kind. `.alg` files next to some test boards are exports as text, to compare with.
