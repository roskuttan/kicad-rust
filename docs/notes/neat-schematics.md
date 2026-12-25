# Neat schematics

Base: hierarchical blocks, plus views on top. Order: tidy-up, one signal through the design, chip helper, join whole interfaces, mistakes while drawing, own blocks, ready blocks with calculated values.

## State, 2026-12-25
- `ecad-neat` (PR 64): `tidy(&mut design, sheet)`; `ecad tidy SCHEMATIC [--try]`; Shift T in the window.
- `ecad-trace` (PR 73): one signal through all sheets. 
- `ecad-helper` (PR 98): parts a chip needs, with value, reason, how sure, source. `Helper::built_in().missing(design, nets, among)`, then `ecad_helper::add(design, &advice)` (one undo step). `ecad around SCHEMATIC [CHIP...] [--add]`. Not in the window yet.
- Whole interfaces (PR 106): `ecad_helper::join::{links, connect}`, `ecad join SCHEMATIC CHIP CHIP [INTERFACE] [--add]`. Pin tables for ESP32-C6/H2/P4 are missing.
- Mistakes (PR 110): `join::slips` (swapped lines, missing I2C pull-ups, too high levels), `ecad mistakes SCHEMATIC`. Speaks up in 7 of 305 finished designs.
- The downloaded designs hold many copies: count each design once before naming a number.

## Chip helper
- Counts from 168 open GitLab designs (`crates/helper/data/`), plus rules in `rules.rs`, weighed by a small fitted model. Only designs with an open licence are counted, each is credited, nothing is copied.
- Learning and measuring again: example `measure` (folder of projects, then `--` and test files; env `OUT` writes the table). The downloaded designs are not kept.
- Measured on 35 KiCad demos with supporting parts removed: at 50% sure or more, 27% come back and 64% of offers are right; at 80%, 16% and 79%. Supply capacitors are best, much else is a choice of the designer.
- KiCad 11: 333 parts added to the demos, no old net changed, none left loose.

## Own blocks (PR 117, crate `ecad-blocks`)
- `make(design, sheet, &nodes, title)`, `put(design, sheet, page, title, near)`, `Shelf::{usual, list, keep, put}` (folder in the form of KiCad's design blocks). Each one undo step; refused if a connection would change. `ecad block SCHEMATIC make|again|keep|put`.
- `EditAll::add_page` adds a page; undo leaves it in `Design::pages`, so saving must skip pages where `Design::is_used` is false.
- 35 demos: 134 of 139 blocks made, 5 refused as the page is full; KiCad 11: no net changed. Check again with example `carve` (env `AGAIN` also uses each twice).
- Not there: taking a block apart (only undo).

## Ready blocks (PR 120, `ecad_blocks::ready`)
- `usb_c`, `supply`, then `add`. `ecad block SCHEMATIC ready usb-c|supply ...`. Chip numbers are in `ready/chips.rs`, all from datasheets (AP2112K; AP63200/203/205). A new chip is a new entry there.
- Unconfirmed: USB's 10 uF limit on VBUS (the specification could not be read here); the page says so. Not built or measured in real life. No step-up converters.

## Rules that came out of testing
- A tidy-up must never change a connection. Our own netlist is not enough as a check: wires of two nets that overlap count as apart for us, but KiCad joins them on opening. `touch.rs` checks that; also compare netlists exported by KiCad 11 before and after.
- Our score for faults is our own measure, so don't tell people pages are "better than the engineers'".

## How tidy is checked
- `--example tidy -- [-o FOLDER] FILES`: faults before and after. 35 demos: all netlists the same in KiCad 11.
- `--example shake`: drags parts about, tidies, compares: 622 as drawn, 5653 shaken, 518 tidied.
- Buses stay where they are; pages with rule areas change little.
