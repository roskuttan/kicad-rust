# App window

- Goal: extremely user friendly, guided, good to learn with, and more professional than any other CAD. Rules for all screens: `crates/app/DESIGN.md`.
- Done by 2026-12-25 (numbers are kicad-rust pull requests): viewing, editing, saving, F8 update, making things on pages, choosers, new projects, drawing on boards, J K, preferences, Ctrl M factory files, Shift N, B, Shift T, F7 mistakes on both halves with "This is fine" (76, 91), import, routing, recovery (84), several projects at once (101), copy and paste (103), look only Ctrl L (109), chip helper Shift A, swapped lines, follow a signal S (122), blocks Shift B (123), variants Shift V (125), print Ctrl P and the whole board in one go Shift F8 (127), other footprint on the board Shift P with the schematic following, Ctrl D on a sheet, lines to copper areas as KiCad has them (131), the board under power with its warmth F10 (`power.rs`, see [board-simulation](board-simulation.md)).
- State 2026-12-25 18:40 UTC: all of it is merged to main, no open branch or pull request. The ready program is main 262ef50 (136). Older ones laid tracks on new boards without the project's rules. Check boards made by the window with KiCad's `pcb drc`, not only with our own check.
- To merge: pull request in kicad-rust, main merged in, `cargo test -p ecad-app` passes, then merge. Build for people: `cargo build --release -p ecad-app` with the usual profile, about 10 min, then try it under xvfb.
- Next: kept blocks in the part chooser, fewer clicks in the windows, look at the stop button of routing.
- Not done: pictures, several layers for an area, saving number rules in the project.
- Recovery (`rescue.rs`): unsaved work is written 1.5 s after a change to `~/.local/state/ecad/unsaved/<program>/`, never into the project. A free lock there means a crash.
- Preferences (like Blender's): limit on processor cores works, graphics cards are only listed. Choice of processor, card or both comes when the autorouter really uses a card: no choice that does nothing. Crate `ecad-compute`: `Compute` (thread pool), `Watch` (progress, stop); all long work uses it.
- Own interface on wgpu, no ready-made UI kit. Ctrl K searches everything.
- `App` knows no window: `window.rs` (winit) turns system events into its own. So it is tested without a window (`crates/app/tests/app/`) and pictured with the example `shot`. A new command needs its key in `app.rs::key`, not only in the list.
- One `Document` for boards and schematics; `pages` is set for schematics. `project.rs` holds the half that is not shown. `Document::board` is an `Arc`: work in the background takes a clone of it.
- What moves over a board is checked on a thread of its own (`clashes.rs`, engine: `ecad_drc::Live`). The newest place wins, so the pointer never waits. Rings are where something is too close, the worst of it is at the foot in words. Tracks and vias that are dragged are the router's (`routing.rs`), which has its own rules. Lengths of tracks are shown and changed by `matching.rs`: [length-tuning](length-tuning.md).
- A move is only a preview until it is put down. Boards: `moving.rs`, then one `Board::edit` through `App::change`. Schematics: `trial.rs` makes the edit on a copy; then `App::commit`. A changed copy of a design: `Document::take_design`.
- A board that was made elsewhere takes the place of the old one with `Board::in_place_of`: one undo brings the old one back. While a whole board is being made, `App::run` refuses commands that change the board.
- Ctrl M writes the files at once if there are no doubts and no folder `fabrication` yet. Else it asks.
- For symbols read `pages.symbol(i)`, not `page.symbols[i]`: only that is right in a variant.
- Checked only on a software renderer, X11. Real card, Wayland, Windows, macOS, file dialogs in a real window: not tried.
- Quick builds: CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16 and an own target dir. Format only with `cargo fmt -p ecad-app`.
