# Guided path

## Look (agreed)
- The rules are in the repo: `crates/app/DESIGN.md`. Read them before drawing any screen. Short: panels docked at the edges, plain grey, no colour of its own; what is active is lit in the colour of the layer one works on (`ui.light`); layers drawn as a cut through the board; one main button at most; DINish letters.
- Values in `theme.rs`, controls in `ui.rs`, division of the window in `rooms.rs`, layers in `stack.rs`.
- Walk the whole way in the app, as a beginner and as an expert with keys only, and fix every place where one gets stuck.

## Guide
- Crate `ecad-guide`: steps, tips, lessons (`lessons/en/`), courses. No LLM. Keys in lessons are written `{Wire}` = name of a command in braces.
- Whether a value exists in the size chosen for it (`room.rs`): capacitors and resistors, by the largest that makers list, so what can be bought is never called too small. Shift U counts on common parts only and takes a larger size at once (`common_size`). Without a voltage it says little, inductors are not looked at. The fix changes the page; the board follows with F8.
- Courses (`courses/en/*.md`): a task is done when its `goal:` lines are met. `do:` is what the button beside it does, one line per goal, the last one serves the rest. `Course::ask` works out which pin or gap to show next. Goals name pins by number, since names differ between libraries: with the names of KiCad 11's NE555P the blinker could never be finished.
- Tests `a_beginner_can_light_an_led` and `a_beginner_can_make_a_lamp_blink` play both courses by mouse and buttons from the empty page to the factory files, and check the nets of the finished circuit. A change of a course has to pass them. KiCad 11 finds no open connection, no rule error and no difference to the schematic on both boards; its ERC only misses power flags on the blinker.
- Tip `bridged`: both pins of a resistor, capacitor, coil or diode are on one net. No false alarm on 38 schematics (KiCad's demos and test files).
- Window: `guide.rs` (works in the background), `guide_view.rs` (line above the foot, row with the next step, marks), `lessons.rs`, `welcome.rs` (start screen, courses), `kept.rs` (what is remembered).
- `origin.rs`: keys and names of KiCad, Altium, EAGLE, EasyEDA, OrCAD, PADS. A new command with a key goes into its tables.
- Tips of other crates (`ecad-advice`, `ecad-erc`, `ecad-drc`) come in as `Tip` in a step.

## State 2026-12-25 20:05
- New look on all main screens and both walks are done (PRs 83, 90, 94, 97). From a schematic to factory files: Shift M (places), Shift W (routes), Ctrl M. In one go: Shift F8, Ctrl M.
- **Placing and routing are two steps**. Shift M lays no tracks and Shift W moves no part. Shift M also works from the schematic: it numbers, gives usual footprints, updates the board and places (`place_from_anywhere`). "Place and route" is a choice of its own.
- The main jobs stand in a row below the bar, each with a list of all that belongs to it (`jobs.rs`, rules in DESIGN.md). The steps are not at the foot any more. "What I want" and "Try it out" (F11) are offered beside "Route all" and "Make the files".
- Shift F8 (`whole.rs`) makes the whole board with `ecad_finish::build_with`, the engine of `ecad make`: numbers, footprints, places, ground, layers, tracks, check. It asks only for footprints that nobody can guess (one choice serves all of a kind) and, with the review of F8, for real problems. The board is drawn as it grows. Once the schematic is done and the board untouched, the line above the foot offers to place the parts, or both in one go.
- Shift M (`lay.rs`) and `build_with` prepare the board with the same `ecad_finish::ready`: marked planes, number of layers, ground. Each layout is a whole board of its own that takes the place of the old one, so it is one step to undo.
- With the line above the foot closed, its main button stands at the right of the row of jobs (`next_button`).
- Checked on 2026-12-26 with KiCad 11.0.0, boards made with Shift F8 and saved: ecc83 (11 s), complex_hierarchy (28 s), StickHub (66 s) and the four-layer CM5 carrier (120 s) no errors, pic_programmer (25 s) one: the pads of its solder jumper are closer than its own net class asks for. None has open connections.
- "Your board is ready to make" also needs a schematic that has no quarrel with the board, such as pins without a pad.
- Layouts of Shift M are still tried by the router in the background (`ecad_arrange::try_out`), so each says whether it can be routed fully. The tracks only come onto the board with the tick "With its tracks".
- Ground copper comes with the tracks, not with the places: `work()` in `auto.rs` gives a bare board (no tracks, vias or areas) its ground first, with `ecad_finish::ready`. One undo takes both back.
- On a board that has tracks already, Shift M changes nothing by itself: the board stays, stands as "Yours" at the top of the list, and one click leads to another layout and back. Edge, holes, connectors and drawn texts stay in all of them. Each says what is wrong with it (`ecad_finish::doubts`, worked out in the background with the copper filled anew) and how much track goes for it.
- `lay.rs` (Shift M: place all parts, up to 3 layouts), `usual.rs` (Shift U: usual footprints; list of usual parts in the side panel), `mini.rs` (small drawings of boards), `hand.rs` (arrow keys move a cross or the selection, Ctrl to the next pin, Enter clicks).
- Same key for the same idea in both halves: W wire and track, Shift W route all, T text, Shift L lock, Shift D arc.
- The checks of `ecad-drc` are the stage "Check" on the way (PR 99).
- Key `?` (and a button beside the selection's actions) says what a part, pin, track, via or button is and does here; pressed again it opens the lesson. On a part, track or via the reasons follow (`why.rs`, worked out in the background), each with a sign and, for a flaw, a button; what it would draw is on the board before. On an empty place of a board it judges all parts, tracks and vias, marks the flaws and lists them; a click goes there. Words in `explain.rs` (from `ecad-roles`), window and lessons of commands in `asked.rs`. A new kind of thing or command needs its line there.

## Pictures
- Example `shot` draws the window without a screen; `at X Y` is in points, also at scale 2.
