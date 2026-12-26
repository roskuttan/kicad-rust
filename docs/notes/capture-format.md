# OrCAD Capture files (code: `crates/cadence/src/capture`)
Designs (`.DSN`) and libraries (`.OLB`) are compound files as those of old Office programs. KiCad's reader (`eeschema/sch_io/orcad`) was the start; what follows was measured on its three test designs. No `.OLB` and no design with variants was there to try: their readers follow KiCad's and are tested with files made by hand.

## Streams
- `Library`: head `OrCAD Windows Design` or `… Library`, version, fonts, page settings, the table of texts that all records share, the name of the top folder.
- `Cache`: copies of all symbols and packages in use, older versions too. In a library `Packages/<part>` and `Symbols/<sign>` instead.
- `Views/<folder>/Pages/<page>`, and in the top folder `Hierarchy/Hierarchy`: a tree of uses with the designators and net names of every use. `Views Directory` has the order of folders.
- `CIS/…`: variants, see below. `.OPJ` is text; quoted paths that end in `.dsn` are its designs.

## Records
- `[kind, length u32, 0 u32]` once or several times (the first length is that of the whole, the others lead to ends of parts of it), then `kind`, a count of properties (pairs of numbers in the table of texts), the mark `ff e4 5c 39`, a length, its bytes. Before version 3 there are no lengths and no mark.
- Kinds: 6 names of a part, 10 page, 12 block, 13 part, 16/17 pin of a placed part, 20/21 wire and bus, 23 port, 24 symbol of a part, 26/27 pin of a symbol, 29 bus entry, 31 package, 32 unit, 33 to 35 symbols of supplies, ports and off-page links, 37/38 placed supply and link, 39 shown property, 49 name on a wire, 55 to 62 and 88, 89 drawings, 64/65 title block, 75 to 78 check marks and bookmarks.
- Unit 10 mil, y down. A symbol's box starts at its corner; turned and mirrored parts keep the corner of the box, not a middle.
- Pin of a symbol, `look`: 2 clock, 4 dot, 0x80 hidden. Kinds of pins: 0 input, 1 both ways, 2 output, 3 open collector, 4 passive, 5 tri-state, 6 open emitter, 7 power. A hidden power pin is on the net that has its name.
- A pin on a page holds the number of its wire and of its net. Nets have the same numbers on all pages of a folder.

## Meaning
- Value: that of the use, else of the part, else the property, else the name of the package. Footprint: `PCB Footprint` of the use or part, else that of the package.
- Off-page links join pages of one folder, ports a folder with its block, supplies everything. Names of nets and buses are not case-sensitive. A bus and its members can be spelled differently on different pages.
- Capture sorts pages by name. `Page Number` in the title blocks counts if all pages have one.
- A block can name another file and a folder in it. Folders that nothing leads to become projects of their own.
- KiCad connects a pin that a wire runs over, Capture does not. Such pins are reported.

## Checks in the program
`nets.rs` compares the net of every pin with the one in the file, and says so in the report. A board belongs to a schematic if both have the same designators and net names (`pair.rs`: more than half of the parts with the same file name, else 70 % of the parts and half of the nets). It is looked for in the folder, those below, the one above and those beside.

## Variants (`CIS/VariantStore`)
- `BOM/BOMDataStream`: length, then `count ù name ù name` (0xf9 between them, a single 0xfb if there are none). `BOM/<name>/<name>`: its groups, written the same way.
- `Groups/<group>/<group>`: `flag ° use~1 ° use~0` (0xb0; 1 is fitted). `UpdateStorageGroupDataStream`: `use ° name^name À value^value ~` (0xc0). Groups in groups are `group_inner` in the list and `group-inner` on pages.
- `Views/<folder>/CISSchematic/SchematicInfoStorage/<page>`: values for each group by the number of the part on its page. `UNDEFINED` means no value.

## Results (2026-12-26)
SIGGEN 106 nets and CLAYR6 26 nets, all as in the file and as in KiCad's import. RR_MR3610 (20 sheets, 3,758 pins): as in the file but for two pins that a wire runs over; KiCad's import loses the four nets of a bus whose members are spelled differently.
