# Smart part placement
Goal: very accurate, no LLM, one click without setup. Report numbers honestly, also where it loses.

## State (2026-12-25, all on main)
- `ecad-roles` (PR 35): what parts and nets are for, bonds such as "C1 steadies U1 pin 8".
- `ecad-arrange`: PR 57 the search; PR 70 new boards get an outline, connectors at the edge, holes in the corners; PR 89 longer search on small boards, fast signals weigh more, readable names; PR 112 routes its best layouts and keeps the best (`try_out`, `place_and_route`, because layouts with the same estimate differ by up to 25 vias once routed); PR 128 repeated sheets are laid out alike (`alike.rs`), equal knobs, switches and connectors stand in rows, very large boards faster.
- Commands: `ecad arrange BOARD -o OUT [--why] [--route [--seconds N]]`. Window: Shift M (`crates/app/src/lay.rs`).
- 12 KiCad demo boards, same router, connectors left in place: shorter tracks than the human placement on 10, all connected on 9. StickHub 1 of 226 open (human 0). RoyalBlue and Tiny Tapeout hit the time limit for both. Tables in PR 112 and 128.
- vme-wren (1,507 parts) takes 4.5 minutes on 4 cores; not routed yet.
- With the newer router (after PR 126) the mixer has 38 % less track than the human's, but 42 vias against 30. The other boards were not measured again.
- Alike channels cost 3 % more track on the mixer and 19 % on complex_hierarchy than free ones.
- Ideas, not started: hot parts away from sensitive ones (needs power figures), equal circuits on flat schematics, names placed alike in channels, room in a drawn outline for a connector's notch, more parallel work in the last steps on large boards.

## Design
- `Problem` (parts as boxes and pins in 8 poses, raster of the board, bonds as weighted pulls) -> `State` (moves tried and undone) -> `anneal::search` -> `spot::make_legal` -> `tidy` -> `Proposal`; `labels` places the names when it is applied.
- Channels come from the footprints' `(path "/sheet/symbol")`: same last id, same footprint. Only the first channel is moved, the others follow.
- Wires are judged by `ecad-congest`. `Net.extra` makes fast, switching and antenna nets count more; the kind comes from `ecad-intent`. A move takes 5 to 10 µs.
- What helped most in tuning: a temperature that falls by a fixed curve (not the Lam schedule), overlap cheap at first and dear at the end, worst lines continuing from better ones, and more tries on small boards (nothing gained on large ones). The mix of move kinds hardly matters.
- Courtyards may touch. Parts are compared as upright boxes, so round outlines take up to 6% more room.

## How to check
- With real tracks: `cargo run --release -p ecad-arrange --example routed -- ROOT crates/arrange/boards.txt --seconds 60 --save DIR [--only NAME]` (ROOT is KiCad's source folder). It routes the human placement and ours ("fixed" keeps connectors and holes, "free" moves all). Takes about 25 minutes. Boards that hit the time limit are not a fair comparison.
- Estimates only, quick: example `against_people -- BOARDS`. Length estimates are within about 2% of routed ones.
- KiCad 11 `pcb drc` on the output: look only at errors between two different parts that moved.
- StickHub is an outlier: its human layout has 116 overlapping courtyards and chips at 45 degrees. We keep courtyards legal and lose there.

## Who uses it
- The window calls `arrange`, `adapt` and `old_tracks`; the EMC guide calls `place_near`.
- Boards where our placement routes worse than the human one are good cases to calibrate `ecad-congest` with.
