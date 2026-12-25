# Router

## State
- Done: single tracks and vias. Marks obstacles, walks around, shoves, tidies, drags sides, corners, arcs and vias; snapping; result as one board edit. Differential pairs, with vias.
- In the window: single tracks (W; V via, F bend, Shift W width, M or mouse drags) and pairs (B one line or both, Alt W only pairs), with the width that `ecad-advice` finds and its tips.
- As a command: `ecad track BOARD J1.1 U2.5` (`crates/cli/src/track.rs`), with points and vias on the way.
- Tracks and pairs that are wider than a pad get narrower there (`neck.rs`).
- Next, in this order: dragging pairs and several tracks; length tuning as trombone and sawtooth; several tracks side by side; parts that push tracks aside; BGA fanout.
- Most votes in KiCad's tracker: thick tracks that enter pads smartly (#8027, done), several tracks side by side (#2186), dragging pairs (#2005), pushing while parts are placed or dragged (#5291, #4214), dragging several tracks (#15766), BGA fanout (#9568).
- Not done: filling areas again after a track; tracks that get narrower in the middle, such as between two pins.

## Pairs
- The two lines are led as one wide line, by a search on a fine grid (`maze.rs`), then split (`wide.rs`). Shapes at the start and the end are "gates" (`gates.rs`). KiCad's way (`pair_tidy.rs`, `mate.rs`) is only used with `Settings::like_kicad`.
- Near narrow pads there can be too little room to come together. Then each line goes there for itself (`Wide::singly`).
- In the window both lines are laid if the nets are partners in `ecad-intent` and the other half is within 5 mm. So `BAT+` and `BAT-` are no pair by themselves, but `DP` and `DM` are (`lane.rs`: `Lines`).

## Necks
- A neck is the narrow part from a pad to the nearest place where the track has room with its full width. It is as wide as the pad, or narrower if that does not fit, down to what the rules allow. A track with necks is up to three ordinary lines that move, click and undo as one (`Necked` wraps the placer of a track or pair and is one itself).
- There are necks where the track is wider than the shorter side of its own SMD pad, or has no room at the pad. Not at pads with holes that have room, not with `Settings::like_kicad`, and not where rules may be broken.
- The necks of a place are found once per click: straight ones exactly, others on a fine grid (`Maze::exits`). First those that need no pushing. The best one for where the mouse is gets used, and it changes only for one that is clearly better.
- The lines of a pair keep the distance of their middles in a neck, so only the gap grows. A neck at the start and one at the end must have the lines the same way round (`Neck::suits`).
- The placer can be copied, and nodes of the world are numbered upwards. So a copy together with `World::kill_since` brings back an earlier state. That is how necks are tried.
- In the window: "At pads smaller than the track" in the panel. As a command: `--one-width` turns them off.

## All the way by itself
- A track takes one corner on its way to the pointer, as in KiCad. `Router::lead_to` (`lead.rs`) finds the other ones: it searches a way on a fine grid and lays the track along its corners, around what is fixed and pushing the rest. `ecad track` uses it, and a click on a pad in the window.
- Tracks between two pads on one layer were taken off 13 demo boards of KiCad and laid again (`crates/route/tests/again.rs`): 926 of 1016 without this, 1001 with it, at most 30 ms each on average, the slowest 1.4 s. What is left is mostly between the balls of BGAs, where the way is hardly wider than the track.
- The same for 277 tracks of 9 boards, but wider than they were drawn (`ROUTE_WIDER=4`). Twice as wide, 230 fit with necks and 217 without; four times as wide, 148 and 71, in 64 ms on average, the slowest 0.7 s. The design checks (`ROUTE_CHECK=1`) found nothing too close or too narrow in any of them.
- With necks one search looks at all of them at both ends (`Necked::lead_between`), so it also chooses the best two.

## The tool in the window
- `crates/app/src/routing.rs` is the tool, `lane.rs` the router on its own thread, `advice.rs` asks `ecad-advice`, one job at a time. The lane keeps asks that are not answered, so nothing is lost if its thread has just ended; steps that are out of date are skipped; a frame waits up to 4 ms for the answer.
- `App::settle_track` runs before editing commands. Tests: `crates/app/tests/app/tracks.rs`.
- 10-layer Jetson board: 0.23 s to start in the background, then about 5 ms a step. Only a software renderer was tried.

## How it is checked
- `crates/route/kicad-probe.patch` makes KiCad's `qa_pns_regressions` write down every step; its header says how, also for random runs. KiCad's own order depends on free memory, so the patch also sorts by creation. `AS_KICAD=1` switches KiCad's ways on, `ROUTE_TIME=250` the time limit of the app.
- KiCad's 15 logs: all 1994 moves same. 192 random runs of single tracks: 187 same, 5 explained (KiCad gives up on clusters after 100 ms). 94 random runs of pairs: 1 of 2564 moves differs.
- `changes_are_written_back` puts results into the board, reloads, compares, and demands that nothing new is too close.
- The exact comparison needs KiCad's distance beside arcs, which is not in the repository: in `crates/shape/src/push.rs`, before "KiCad pulls the circle further in", return `Some(resized(b - a, clearance + 3))`.

## Numbers (random runs, one move)
- Single tracks: half under 0.06 ms (KiCad 0.67), 9 in 10 under 4.6 (18.5), 99 in 100 under 171 (501).
- Pairs, our way: 13 ms on average (KiCad 139), the worst 0.3 s (7.1 s). A pair is shown in 84% of the moves (KiCad 44%), and it reaches the goal in 50% (39%). 72% of the length is coupled (56%).
- Pushing and walking around stop at 250 ms (KiCad 1 s).

## Design choices
- One `Router` belongs to one thread, borrows `Rules`, `Places` and `Board`; loading takes 2 to 20 ms, so build it anew after other edits.
- `finish` keeps the result in the router's own world, so tracks can follow one another; `Changes` hold everything since the router was made.
- One part of a cut track stays the old item (id, lock, group); the others copy its looks and join its group.
