# Length tuning

Makes tracks longer for signals that have to arrive together. The shapes are laid by `Tuner` in `crates/route/src/tune`, whole boards are planned in `crates/tune` (`ecad-tune`). In the window: the tool Lengths (L). As a command: `ecad tune BOARD`, or `ecad tune BOARD "DQ?" --to 34` (`crates/cli/src/tune.rs`).

## State
- Done: accordion, trombone and sawtooth for single tracks and pairs, rounded or chamfered; KiCad's shapes are read, taken off and laid anew; whole boards by their rules (length, skew, skew in pairs, as length or time) and for pairs of fast buses that have no rule; nets that are named; a shorter way for what is too long even when straight; the command; the tool in the window.
- Not done: pushing others aside while a whole board is planned (nets that have a wanted length must be held then; a single `Tuner` can push); rules about net chains; a shorter way for one connection where a person points ("Match all" does it); shorter ways that change layers or move others.
- Memories that have no rule get their groups from `ecad-classes`, see [fast-signals](fast-signals.md).

## In the window
- The tool shows the missing shape where the pointer is, and a click puts it down. Dragging along a track limits it to that stretch. A click on a shape takes it up. Digits type a length, Shift click copies the length of another track. S shape, W space, `,` `.` height, P push others, J next one that is off. "Match all" does the whole board in the background.
- `Bench` (`crates/tune/src/bench.rs`) tunes one connection where a person points. `matcher.rs` of the app runs it on a thread of its own, with the board as it was when it started. So the thread ends with each change and starts anew; what was asked meanwhile is handed on. `beside.rs` is the part of this that the router's thread shares.
- `matching.rs` is the tool and its panel. What it puts down and takes up again is one step to undo.
- Ready after a change in 0.4 s on vme-wren and Jetson (release). A look then takes 14 ms (half of them), 48 ms (90%), 84 ms at most. `points_at_all_that_is_short` in `crates/tune/tests/bench.rs` measures this.

## How shapes are found
- This is no port of KiCad's meander code. That lays one meander after another from the start and changes its height until the length fits.
- The room beside each straight side is measured at once, from the outlines of all that is near (`room.rs`). `fit.rs` finds the shape with the fewest legs that is enough, and halves its height until the length is exact. `wave.rs` draws it. `draw`, then `too_close` look at the result once more.
- The calmest comes first (`STAGES`): legs four widths apart, then two, then teeth where there is no room for legs, then legs one width apart. Each of them is tried without and with pushing. Legs that are close to each other couple, and are then shorter for a signal than they look.
- A difference inside a pair gets low teeth, so that the lines stay together. If those take more of the line than a rule lets it run alone (5 mm without a rule), it gets higher ones, or a leg (`Tuning::span`; `ecad_drc::runs_alone` says how much is left).

## What KiCad does that matters here
- `fromTo` conditions measure the shortest way through copper that touches. A straight piece shorter than the track is wide, between two arcs, is jumped over there and does not count. So no shape has one (`wave::shortest`).
- A clearance rule can hold only in an area. Then the distance is known only once the shape is drawn. The tuner learns larger ones from the last look (`learned`) and fits again.
- Such a rule holds for a whole track that touches the area. The pieces that a shape leaves of it may touch it no longer and need more room. So `too_close` looks at them too, and leaves out only what was too close before.
- KiCad leaves some tracks out of the members of its `(generated (type tuning_pattern) …)`. `bridge` in `saved.rs` finds what is missing before a shape is taken off.
- KiCad opens no board where the `uuid` is not the first thing in a `generated` item.
- We write the same `generated` items, with an extra `(shape "trombone")` or `(shape "sawtooth")`.
- Within one `Board::edit` the lists of the board don't have the new tracks yet. So shapes are saved in a second step, with `edit_along`.

## Whole boards
- `wants` asks `ecad_drc::measure` for everything that the length rules look at. So the checks and the tuning never disagree.
- Connections with the least room for what they need come first. Four orders are tried at once, up to six rounds, and what stayed too short comes earlier in the next one (`plan.rs`).
- Shapes are only taken off connections that are not right, or off all with `--again`. The legs of a neighbour can reach to where the straight track was, between the legs of the old shape. Then the neighbour's shape goes too, or both stay if nothing says how long the neighbour should be (`apart` in `lib.rs`).
- What is still too long gets a shorter way first (`shorter.rs`): the router lays a stretch between two corners on one layer anew, the shortest stretch first, until the length fits. Nothing else moves, and the width stays. Too short after that is what shapes are for.

## Checked
`TUNE_BOARDS=… TUNE_CHECK=1 cargo test --release -p ecad-tune --test boards -- --ignored --nocapture` takes all shapes off, lays new ones, and runs the design checks before and after. On KiCad's demo boards:

| Board | Connections | Right before | Right after | Time |
| --- | --- | --- | --- | --- |
| vme-wren (DDR4) | 126 | 89 | 126 | 8 s |
| jetson-agx-thor-baseboard | 194 | 191 | 194 | 8 s |
| CM5_MINIMA_3 | 28 | 26 | 28 | 0.14 s |

- Nothing new is too close, open or loose. Two on vme-wren were 0.14 and 0.22 mm too long even when straight and got a shorter way. "Before" is as the boards come with KiCad.
- Of the shapes on these boards, 1 of 273 can't be taken off (net 661 of the Jetson board).
- KiCad 11 opens the boards and keeps the shapes when it saves. Its own design check, before and after `ecad tune --again`: nothing new on the Jetson and CM5 boards. On vme-wren the wrong lengths went from 34 to 0, all else is the same but for pairs that run apart for too long: 10 instead of 6, the new ones by 0.06, 0.4, 0.7 and 1.5 mm. Their lines differ by up to 2.5 mm as they were drawn, and to make up for that takes a stretch alone. Laying all again with less room for it changed nothing, so that was left out.
