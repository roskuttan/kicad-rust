# Schematic to factory

- State 2026-12-25.
- `ecad make SCHEMATIC` goes the whole way: electrical check, board (new or existing), placing, routing, filling, checks, factory files. It writes no factory files while something is unfinished, unless `--anyway`. On an existing board parts and tracks stay, only new parts are placed. Engine: crate `ecad-finish` (`build`, `doubts`, `files`); the window's page with the factory files uses the last two.
- `build_with` takes a `Wish`: options of the update, `anew` (place all parts, also those that are there) and `show`, which gets to see the board on its way. The window uses it.
- Several finished boards of one schematic to choose from: [layouts](layouts.md).
- New boards get ground on front and back (`ecad_finish::add_ground`, net with the most pads among the grounds, at least 3) before their tracks are laid, and on inner layers ground and the supplies with the most pads.
- Layers of new boards: see [stackups](stackups.md). `ecad make` says why.
- Boards that have more layers but no copper yet: names such as "L2 GND" or "PWR" and the kind "power" say which layers are planes, else the usual order (`planned` in `ecad-stackup`). Planes are marked as "power" in the file, as the autorouter keeps tracks out of those.
- `ecad update --write` makes the board if there is none.
- `ecad fab` and `ecad make` also write a `.d356` file (IPC-D-356A, electrical test of bare boards, `ecad_fab::test_points`): same as KiCad 11 on 468 of 471 boards, the other 3 are one degree of rounding. Unlike KiCad it takes the origin of the Gerbers.
- `ecad print FILE OUT.pdf|.svg` (crate `ecad-paper`): schematics with searchable text, page list and links between sheets; boards one layer per page in true size, back layers seen from behind, or `--layers A,B` on one page.
- Checked with KiCad's demos, made from the schematic alone: StickHub (94 parts, 48 s), ecc83 and complex_hierarchy come out complete, without copper errors in KiCad 11. RoyalBlue54L-Feather (7) and tinytapeout-demo (18) left connections open. KiCad finds silkscreen overlaps on some, which our checks do not look for yet.
- Trap: `target/debug` grows to 36 GB; run tests with `CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0`.
- Printed boards lie on their page with frame and title block (`pages::framed`, off with `--no-frame`): same as KiCad 11 on 466 of 470 boards (`ecad-compare --page-frames`). The window does it too, except when the drawing fills the page.
- `ecad fab` and `ecad make` name parts without an order number (`ecad_fab::without_order_number`: a field such as `MPN`, `LCSC`, `Part Number`). It is a hint, not a doubt. The window does not say it yet.
- Drill map `NAME-drill-map.pdf` comes with the factory files (`ecad_paper::drill_map`, from `ecad_fab::drill_runs`): a page per drill run, KiCad's marks, a table. Counts as in KiCad 11 on 4 boards. None for boards without holes.
- Text variables (2026-12-25): dates, git hash, facts about symbols, `${R1:VALUE}`: compared with KiCad 11. Not done: `${NET_NAME(1)}` and `${NET_CLASS(1)}` on schematics, `${NET_CLASS(1)}` and `${DRILL_...}` counts on boards.
- All of this is on main, nothing unmerged. Next: IPC-2581, then ODB++, searchable text on boards.
- Not done: searchable text on boards, IPC-2581, ODB++, saved `drill_chart`, `drill_map` and `stackup_table` items of KiCad 11.
