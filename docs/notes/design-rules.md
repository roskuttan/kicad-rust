# Rules, shapes, copper fills, design checks
Order: `rules`, `shape`, `connect`, `fill`, `drc`.

## State
- 2026-12-25: on main are `ecad-rules` (PR 5), `ecad-shape` (PR 11: outlines, distances, board edge, courtyards), zone settings in `ecad-board` (PR 14), `ecad-connect` (PR 17: what touches what, nets settled as KiCad does on load; PR 71: `Network::gaps`, open connections), `ecad-fill` (PR 59: zone fills; PR 111: a refill remembers which pads and vias a zone joins). The design rule checks (`ecad-drc`) have their own note: `design-checks.md`.
- `ecad_fill::refill(board.clone())` finds the copper; `Refill::store` puts it into a board as one step that can be undone, `Refill::show` only into the lists of a copy. Under 1 s for most boards, 6 to 15 s for the largest. Teardrops are made anew before, see below. Not there yet: filling only some zones.
- `ecad_shape::Places` answers rules about areas and courtyards; pass it instead of `NoShapes`. Make a new one after items moved.
- `fromTo()` holds only if the rules are asked with `ecad_connect::WithPaths`, which knows the ways between pads; `ecad-drc` does so. Other answers about shapes come from `Places` inside it.
- The router must use `ecad-rules` and `ecad-shape`, not its own outlines.
- The schematic rule check (`ecad-erc`) has findings of the same shape as ours.

## How they are checked against KiCad
- `ecad-compare --rules [--saved DIR] BOARDS`, and `--fills` for nets, connections and zone fills. Both need a KiCad 11 built with `crates/compare/kicad-probe.patch` (for KiCad master 66dc8bce). The patch makes `kicad-cli pcb drc` write its answers instead of a report.
- Building KiCad's command line alone takes about 1 hour on 4 cores: targets `kicad-cli pcbnew_kiface`, and `eeschema_kiface` (504 more files) to compare boards with their schematics. Run it with `KICAD_RUN_FROM_BUILD_DIR=1`.
- All 472 boards: about 4 minutes to ask KiCad, 12 to 40 seconds to compare with saved answers. `plugins/fakeboard.kicad_pcb` does not load in KiCad.
- 2026-12-25 rules: 67.8 million answers the same, 12,919 different, nearly all by 1 nm or in where a marker goes.
- 2026-12-25 connections: 386,398 nets the same, 512,433 connections the same, 9 different. Fills: all 6,640 the same, point for point.

- `--teardrops` compares boards after a refill of everything. `cargo run --release -p ecad-teardrop --example everywhere -- SEED BOARD...` first switches teardrops on at every pad, via and track end, each with another shape, as few boards have any. 2026-12-25: 471 such boards with 73,104 teardrops, all the same in shape, order and copper, and so are the zones around them.

## Teardrops (`ecad-teardrop`)
- Each pad and via says in the file whether it wants some and of which shape (`ecad_rules::TeardropStyle`), the project says it for track ends (`Settings::teardrops`). `find` gives them as `Flare`s, `ecad_fill::refill` turns them into zones, fills them with all others and keeps those that are as before.
- Tracks come in the order of their ids, and each teardrop leaves room for those before it. If the full width does not fit, it takes the widest that does.
- A pad may want none where a zone joins it with the track. That is only known once zones are filled, so such teardrops are a `Doubt` until then.
- `are_made` is false for files up to KiCad 7 and for those with `legacy_teardrops`: there they are drawn by people and stay. Boards of other programs get `legacy_teardrops` if they come with teardrops.

## Wanted differences to KiCad
- If the mask opening over a teardrop falls into two pieces, the largest is kept. KiCad writes the first one, which can be a splinter.
- Teardrops know the nets that a net tie joins. KiCad knows them only after the first fill since a board was opened, and leaves out some teardrops until then. (The probe patch tells it at once.)
- Rule areas that forbid vias forbid all of them. KiCad 11 forgets blind, buried and micro vias.
- The order of equally strict net classes is not compared; KiCad leaves it open.
- A knocked out text box counts as solid. KiCad counts only its text and border, and also counts a border that is not shown.
- Whether some pairs of arcs touch depends in KiCad on where they lie in its memory (the 9 above).

## Good to know
- Boards from other programs come with more than a thousand rules. With 24 rules of a kind or more, `crates/rules/src/sort.rs` remembers which of them can hold for two sorts of items at all (pad, via, track, net classes, layer). A new function or property in conditions that only depends on that belongs into `Expr::is_about_sorts`; leaving it out costs time only. The VCU118 board from Allegro (1,300 rules, 117,000 tracks) takes 17 s, 131 s without.
- Centres of nearly straight arcs end at 2.1 m, as in KiCad. Two of them can be too far apart for `i64` once squared: use `distance_sq`, which stops at the largest number. `CARGO_PROFILE_RELEASE_OVERFLOW_CHECKS=true` with a target directory of its own finds such places on all boards in a minute.
- `clipper2-rust` must stay at 2.0.0: KiCad comes with Clipper2 3.0.0, which is that version. Later ones give other points.
- KiCad changes nets of tracks and vias to those of the pads they touch before it checks a board, so nets in broken boards differ from the file. `ecad_connect::settle_nets` does the same.
- `kicad-cli pcb drc --refill-zones` makes teardrops anew before it fills.
- KiCad cuts the direction of a track to whole numbers when it looks whether the track only grazes a pad. So only tracks along an axis can graze, and slanted ones always get a teardrop. We do the same.
