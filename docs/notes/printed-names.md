# Names and marks printed on the board
Why: a board can pass ERC and DRC and still be soldered wrong, because C1 is printed beside C5. KiCad and Altium do not check this.

## State (2026-12-26)
- `ecad_advice::names(board, roles)` (`crates/advice/src/names.rs`) gives tips, most with a fix. Used by `ecad names BOARD [--fix] [-o FILE]`, `ecad drc` (a wrong name or mark counts as an error for the exit code; JSON key `printed`), `ecad make`, and the window's tips for a board (`places`).

| Kind | Level | What | Fix |
| --- | --- | --- | --- |
| `wrong-name` | error | Text of a footprint, or loose text, that reads like a reference but is that of another part | Prints the true one, or takes it away |
| `same-name` | error | Two parts with one name | none, it is the schematic's |
| `mark-at-wrong-pin` | error | `+`, `-`, `K`, `A`, the bar of a diode or the dot of a chip at the other end | none, look at the datasheet |
| `name-beside-other` | tip | A name nearer to another part with the same letters than to its own | Moves it with `ecad_arrange`'s names |
| `no-name` | tip | Parts without a printed name, on boards where most have one | none |

- Few false alarms count more than every odd case. So left out: names beside parts with other letters, plus signs drawn as two lines, dots of packages whose pin 1 is in the middle of a side.
- How near counts as misleading is in `crates/arrange/src/labels.rs` (`seems_of`). The placement uses the same measure as a cost (`MISTAKEN`), so our own boards rarely have it.

## How to check
- `cargo run --release -p ecad-advice --example names -- [--fix] BOARDS`. On 81 finished boards: 3 marks at the wrong end, all in KiCad's demos and true (sonde xilinx D1 and D2, video D6), 15 boards with names beside others, 17 with missing names, 3 with names twice, no wrong name.
- After `--fix` 4 boards still have one or two strayed names, where there is no room.
- Never seen on a real board so far: `wrong-name`. Only the unit tests have it.
