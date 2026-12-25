# Router

Merged 2026-12-25: pull requests 31, 46, 54 (shared crates), 47 (the crate `ecad-route`), 75 (the tool in the window).

## State
- Done: single tracks and vias. Marks obstacles, walks around, shoves, tidies, drags sides, corners, arcs and vias; snapping; result as one board edit. Tool in the window (X; V via, F bend, W width, M or mouse drags).
- Next: widths and tips of `ecad-advice` while laying (called on the router's thread, in `lane.rs`), then differential pairs, length tuning.
- Not done: dragging several things or whole parts, finishing a track by itself, filling areas again after a track.

## The tool in the window
- `crates/app/src/routing.rs` is the tool, `lane.rs` the router on its own thread. The lane keeps asks that are not answered, so nothing is lost if its thread has just ended; steps that are out of date are skipped; a frame waits up to 4 ms for the answer.
- `App::settle_track` runs before editing commands. Tests: `crates/app/tests/app/tracks.rs`, with `waits_for_the_router()`.
- 10-layer Jetson board: 0.23 s to start in the background, then about 5 ms a step. Only a software renderer was tried.

## How it is checked
- `crates/route/kicad-probe.patch` makes KiCad's `qa_pns_regressions` write down every step; its header says how. KiCad's own order depends on free memory, so the patch also sorts by creation.
- KiCad's 11 single-track logs: same, except `issue23449` (KiCad leaves a via too close to an arc, we don't). 192 random runs: 187 same, 5 explained (KiCad gives up on clusters after 100 ms). The other 4 KiCad logs are pairs.
- `changes_are_written_back` puts results into the board, reloads, compares, and demands that nothing is too close.
- The exact comparison needs three things of KiCad put back in, which are not in the repository: via beside an arc, straight side lost after an arc, and that what the first step pushed never comes back (ours does, `Shove::run`).

## Numbers (random runs, one move)
- Half under 0.06 ms (KiCad 0.67), 9 in 10 under 4.6 (18.5), 99 in 100 under 171 (501). Pushing stops at 250 ms (KiCad 1 s), so the worst is about half a second.

## Design choices
- One `Router` belongs to one thread, borrows `Rules`, `Places` and `Board`; loading takes 2 to 20 ms, so build it anew after other edits.
- `finish` keeps the result in the router's own world, so tracks can follow one another; `Changes` hold everything since the router was made.
- One part of a cut track stays the old item (id, lock, group); the others copy its looks and join its group.

## Wanted next, after pairs
- Most votes in KiCad's tracker: thick tracks that enter pads smartly (#8027), several tracks side by side (#2186), dragging pairs (#2005), pushing while parts are placed or dragged (#5291, #4214), dragging several tracks (#15766), BGA fanout (#9568). Also length tuning as trombone and sawtooth.
- `crates/app/src/advice.rs` asks `ecad-advice` for widths and tips, one job at a time in the background.
