# Part library

- Goal: a very large library inside the app, no service of another company, fast search or an easy way to add everything missing. Only ship data whose licence allows it.
- On main 2026-12-25 (kicad-rust pull request 65): `crates/library/data/parts.pack`, 22,946 symbols and 15,476 footprints of KiCad's libraries (CC-BY-SA 4.0 with exception; licence and credits beside it). KiCad need not be installed. Not in the pack: 3D models, `Simulation_SPICE.sp`, ids inside footprints.
- Code: `ecad_library::pack::built_in()`; `Libraries::for_project` includes it (`Places.built_in`); search in `search.rs` (`Searchable`, `Query`). A wrong digit is never accepted as a typing error.
- Our own parts, made from data sheets: `crates/library/data/sheets.pack`, see [datasheets](datasheets.md). `pack::built_in()` has both, `pack::of_kicad()` only KiCad's, which is what to compare with.
- Rebuild the pack: `cargo run --release -p xtask --features pack -- pack SYMBOLS FOOTPRINTS` with clones of gitlab.com/kicad/libraries. It compares every part with its source.
- Crate `ecad-package`: datasheet dimensions to a footprint (PR 68). Check: `ECAD_PACKAGE_DATA=<kicad-footprint-generator>/data/package`, ignored test `against_kicad`; 522 of 533 have the same pads as KiCad's.
- Same crate, PR 74: pasted pin table to a symbol (`PinTable::read`, `Symbol{..}.make()`). Pin kinds come from names learned from KiCad's own parts (`examples/learn.rs`): with half the libraries held back, 58 % of pins had a known name and 92 % of those were right. Unknown ones must be shown to the user.
- Crate `ecad-parts`, PR 81: downloaded zip or files, KiCad 5 `.lib` included, into the user's own library `My_Parts` in `~/.local/share/ecad/parts` (`Found::open`, `Store::of_user().add`). Check: ignored test `symbols_are_those_of_kicad` with `ECAD_OLD_SYMBOLS`, `ECAD_NEW_SYMBOLS`; 16,147 of 16,348 equal KiCad 11's conversion.
- PR 85: "4k7 0603 1%" in the chooser gives value, footprint, order number (`ecad_library::passive`). Order numbers only for Yageo RC_L resistors, 0201 to 1210, 1 % and 5 %; no rule for capacitors or inductors was checked, so they get none. Stock is not known.
- Libraries that are folders are read file by file: 22,839 own symbols took 0.95 s and 334 MB.
- Crate `ecad-models`: 7,255 of KiCad's 3D models in 14.7 MB (`crates/models/data/models.pack`). Rebuild: `cargo run --release -p xtask --features pack -- models <kicad-packages3D>`, about 17 min on 4 cores; a few large Würth coils take minutes each.
- Crate `ecad-casing`: true 3D bodies for parts made from dimensions, see [board-3d](board-3d.md). The form asks for the gap below the body and the thickness of the leads too; without them usual ones are taken.
- `crates/space/src/made.rs`: estimated bodies for footprints without a model. Check: `cargo run --release -p ecad-space --example made -- 12` (74 % of heights within 10 %).
- `ecad_schematic::Pairing`: pins without a pad; 78 of KiCad's 18,242 symbols with a footprint have some. The chooser warns.
- PR 113, 119: `ecad parts find|add|make|packages`; in the window `add_parts.rs` (dropped files) and `make_part.rs` (form). Questions per package: `ecad_package::Form`. Altium and Eagle libraries work (tested end to end), EasyEDA Standard since PR 140; EasyEDA Pro since PR 147, all through `ecad_formats::read_library`.
- PR 151: the own folder can hold several libraries besides `My_Parts` (`Store::library(name)`); imported folders of other programs land there.
- Plan: one place to manage own parts (all own libraries, not only `My_Parts`); more open sources. PR 121: sides with places without a pin (SOT-23 with 3 or 5 pins); 529 of 541 now equal KiCad's. From 2026-12-26 `Form::Tab` (TO-252, TO-263, SOT-223, SOT-89) and `Form::Upright` (TO-220, TO-247, TO-92); compared by hand with KiCad's nine: same places, leads a little narrower (IPC). `Form::Joined` is for power MOSFETs of 5 × 6 mm (PowerPAK, TDSON, WPAK): the metal is one with the second row of contacts and has the first number of that row, or all have the number in `joined`. Cannot be made yet: leads of different widths (SOT-143).
- Pictures without a window (`shot`) need the apt package `mesa-vulkan-drivers`.

## Electrical figures
- `crates/library/data/facts.txt` holds what data sheets say in numbers, one line for each part, in the form that its head explains. `ecad_library::facts(names)` finds the line with the longest start of a name that fits. The field `Figures` of a symbol or footprint has the same form and counts first (`facts_of`), so parts made from a PDF bring their figures along and a person can change them.
- Only what a sheet says goes there, with the sheet and the page. `ecad-bench` takes its models from it, and calls all other figures not checked.

## From an order number to a part
- Most makers forbid programs to fetch their data sheets, but everyone may read them. So `ecad parts get TPS54331DR`, and "Find its datasheet" where one chooses a part, open the page in the browser of the person. They save the PDF as always, the program sees it in their folder for downloads and makes the part. The program itself fetches nothing: keep it so.
- `ecad_parts::sheet`: the address (`page`: DuckDuckGo among PDFs, at the maker's site where the start of the number names only one maker), `is_order`, `downloads`, `Awaited` (gives a file once it has stopped growing). A sheet about something else is told and the wait goes on.
- Tested with folders and a small PDF written in the test. Not tried with a real browser, nor on Windows or macOS.
- `ecad_datasheet::make::ordered` takes the parts that the order number means: by the name, then by the package and number of pins in the row of the sheet where that number stands. Several come if the sheet doesn't tell them apart, and the person picks one. Example `orders` compares it with a maker's list.

## Plan: a small program, parts on demand (26 Dec 2026)
- Aim: the library may grow without end while the program stays small. Common parts are in the program, all others are in packs outside. The search shows both, and a part that one picks is fetched by itself, without a question or any setup.
- Measured: symbols, footprints and 3D bodies in the program take 22 MB together (KiCad's parts 6.7, its 3D models 14.7, our 1,962 parts 0.5). Our parts need about 250 bytes each, of which 17 are for the search. So a million parts would be about 250 MB, and what the search needs of them 17 MB.
- The form of `pack.rs` fits already: the index comes first, and each piece (about 80 KB) is compressed by itself. A program can ask a server for only the index, later for one piece.
- Where: files of a GitHub release (at most 2 GiB each and 1,000 in a release, no limit for traffic by its documentation); one answered a request for a part of a file in 0.4 s. GitHub Pages is smaller: 1 GB, 100 GB a month.
- Whole packs can be loaded for work without a network, and people can make packs of their own. Parts in use are kept with the project, so a board opens anywhere.
- KiCad's parts stay in a pack of their own, with licence and credits in the same file (CC-BY-SA 4.0 with its exception): a collection handed on must keep both. Ours never go into the same pack.
- A pack needs a check sum per piece, a version, and an address that can be changed. Nothing about the person or the project is sent, only which piece is wanted.
