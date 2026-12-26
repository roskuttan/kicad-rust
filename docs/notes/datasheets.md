# Parts from data sheets

- Goal: our own parts, made by reading the maker's data sheet, each thing read twice in ways that share nothing. What was read only once, or does not fit, is told to the person.
- Crate `ecad-datasheet`. Pure Rust: `hayro` reads the PDF (needs Rust 1.92). About 0.05 s for a sheet.
- `page.rs`: words with places, lines, shapes; a line over a name gives `~{RESET}`. `table.rs`: tables by their lines, or by empty room. `pins.rs`: tables of pins (`lists`), and tables with names but no numbers (`told`). `pinout.rs`: the drawing of the part from above, found as rows of numbers that count on around a box. `part.rs`: both together, a `Sure` for each pin. `outline.rs`: tables of sizes by the letters of JEDEC. `labels.rs`: sizes at the arrows of drawings. `make.rs`: symbol, footprint and body, and the list `open` of what to look at.
- Command: `ecad parts read SHEET.pdf --look`. Window: drop the PDF; the notes come in the window about new parts.
- When table and drawing differ, the drawing counts: a list such as `15-20, 1, 2` is easily read in the wrong order, a number beside a pin is not.
- Names are compared without signs, but `+` and `-` at an end count as `P` and `N`: `IN+` is not `IN-`.
- Sizes: `D` is along the pins with leads, but makers differ for parts without leads, so the way round follows from what fits (rows of pins, metal area against contacts). Every outline has `doubts`.
- Checks (the sheets are not ours, so they are not in the repository): example `against_kicad` compares with KiCad's symbols that name the same sheet. On 46 Renesas sheets, 82 symbols, 26 Dec 2026: 72 found; the other 10 are symbols that leave out pins. Where names differ it is mostly another spelling (`RESET` and `RST`). Found wrong in KiCad's own library: `HIP2100_QFN` and `HIP2101_QFN` have VDD at pin 16, the sheet has it at 15.
- 149 Renesas sheets, half of them transistors: 232 parts, 118 with sizes, 54 with nothing left to look at.
- Not read yet: sizes when text is drawn as shapes, tables with one column for each number of pins, QFP and BGA drawings without a table, NEC's letters (`A` is the length), TO packages, transistors and diodes (their pins are in a small drawing, `1. Gate 2. Drain 3. Source`).
- Sources: ask the maker's service or read its rules before any program fetches sheets. Some makers forbid it: their sheets are only read when a person saved them.
