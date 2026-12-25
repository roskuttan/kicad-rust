# Guided path

## Look (agreed)
- The rules are in the repo: `crates/app/DESIGN.md`. Read them before drawing any screen. Short: panels docked at the edges, plain grey, no colour of its own; what is active is lit in the colour of the layer one works on (`ui.light`); layers drawn as a cut through the board; one main button at most; DINish letters.
- Values in `theme.rs`, controls in `ui.rs`, division of the window in `rooms.rs`, layers in `stack.rs`.
- Walk the whole way in the app, as a beginner and as an expert with keys only, and fix every place where one gets stuck.

## Guide
- Crate `ecad-guide`: steps, tips, lessons (`lessons/en/`), courses. No LLM. Keys in lessons are written `{Wire}` = name of a command in braces.
- Window: `guide.rs` (works in the background), `guide_view.rs` (line above the foot, steps at the foot, marks), `lessons.rs`, `welcome.rs` (start screen, courses), `kept.rs` (what is remembered).
- `origin.rs`: keys and names of KiCad, Altium, EAGLE, EasyEDA, OrCAD, PADS. A new command with a key goes into its tables.
- Tips of other crates (`ecad-advice`, `ecad-erc`, `ecad-drc`) come in as `Tip` in a step.

## State 2026-12-25 20:05
- New look on all main screens and both walks are done (PRs 83, 90, 94, 97). From a schematic to factory files: F8, Enter, Shift M, Shift W, Ctrl M, Enter.
- Shift M also routes: every layout is tried by the router (`ecad_arrange::try_out`), best first, with its tracks. So F8, Enter, Shift M gives a routed board; Shift W is only for what is left.
- `lay.rs` (Shift M: place all parts, up to 3 layouts), `usual.rs` (Shift U: usual footprints; list of usual parts in the side panel), `mini.rs` (small drawings of boards), `hand.rs` (arrow keys move a cross or the selection, Ctrl to the next pin, Enter clicks).
- Same key for the same idea in both halves: W wire and track, Shift W route all, T text, Shift L lock, Shift D arc.
- The checks of `ecad-drc` are the stage "Check" on the way (PR 99).
- Key `?` (and a button beside the selection's actions) says what a part, pin, track, via or button is and does here; pressed again it opens the lesson. Words in `explain.rs` (from `ecad-roles`), window and lessons of commands in `asked.rs`. A new kind of thing or command needs its line there.

## Pictures
- Example `shot` draws the window without a screen; `at X Y` is in points, also at scale 2.
