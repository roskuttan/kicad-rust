# Places and heights a person decides
A person says where a part has to be, or how tall parts may be. The rest is placed around that. Nothing here
is overridden: what can't be kept is an error in the check, with the reason.

## State (2026-12-26)
- **Wish** (`arrange/src/wish.rs`): the field `Placement` of a part, in the schematic or on the board, so KiCad keeps it. A spot (`left edge`, `left edge 12`, `middle`, `at 10 5`), a side (`front`, `back`) and an angle (`turned 45`), each on its own or together. Numbers are millimetres from the upper left corner of the board's box; those of `at` go to the origin of the footprint, often pin 1. On a round board that corner is not on the board.
- **Heights** (`arrange/src/tall.rs`): for a side by the project's text variables `MAX_HEIGHT_FRONT` and `MAX_HEIGHT_BACK`, for an area by a rule area with a name such as `max 5 mm`. A part too tall for one side goes to the other one if it fits there, else it is placed as if there were no limit, and the check says so.
- **How tall a part is** (`space/src/heights.rs`): its field `Height`, else its 3D model, else the body we make for it. The last is a guess where the shape is not known well, and the message says so. Pins of parts with through holes take 1.5 mm on the other side.
- A locked part stays where it is, whatever its wish.
- New boards are made large enough for the spots that are asked for.
- Check: `broken(board)` in `ecad drc` (`misplaced` in JSON, counts as errors), and `About::Wishes` in `ecad_finish::doubts`.
- Commands: `ecad fix FILE [PART WHERE...]` (`free` takes it back, without a part it lists all), `ecad heights FILE [front MM] [back MM]`.

## In the window (`crates/app/src/keep.rs`)
- The row "Place" of a part, on the board and in the schematic: wherever it fits, here, an edge, the middle, a side, or typed as above. Several parts at once too.
- Shift K or the pin in the panel keeps the selected parts where they are, and lets them go again. A pin stands at every part with a place of its own.
- "Here" is `Here::wish` in `arrange/src/here.rs`: `at X Y` with side and angle, but `left edge 12` for a socket whose footprint shows the board edge and that stands at it. So it stays at the edge on a smaller board.
- On the board an edge or a typed place is taken at once: this part is placed anew, the others stay. If there is no room, the panel says so.
- A hand counts more: a kept part that is moved or turned is kept at its new place, in the same undo step.
- What the board says is written into the schematic too, and undone with it (`Noted`). Not for a sheet that is used several times, as its parts are at another place each time.
- Heights stand under the size of the board (O). The project file keeps them, so there is no undo.
- The list of mistakes has "Part is not where it is wanted" (put it there, or keep it here) and "Part is too tall".

## Tried (KiCad 11: no errors, nothing open)
- high-current-power, terminal at the top edge, LED `at 4 6`, coil on the back: 38 × 28 mm instead of 36 × 26 mm.
- StickHub, plug `left edge 12`, chip `middle turned 45`, a socket at the right edge, 3 mm on both sides: 42 × 30 mm instead of 38 × 28 mm. C38 (3.5 mm) and J1 (about 4.6 mm) can't keep to 3 mm on either side, and it says so.

## Next
- In the window: areas with a height of their own (`max 5 mm`) drawn by hand, and the heights of parts.
- Heights of the case itself, from its 3D model.
