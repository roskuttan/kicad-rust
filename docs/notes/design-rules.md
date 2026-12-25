# Rules, shapes, copper fills, design checks
Order: `rules`, `shape`, `connect`, `fill`, `drc`.

## State
- 2026-12-25: on main are `ecad-rules` (PR 5), `ecad-shape` (PR 11: outlines, distances, board edge, courtyards), zone settings in `ecad-board` (PR 14), `ecad-connect` (PR 17: what touches what, nets settled as KiCad does on load; PR 71: `Network::gaps`, open connections), `ecad-fill` (PR 59: zone fills; PR 111: a refill remembers which pads and vias a zone joins). The design rule checks (`ecad-drc`) have their own note: `design-checks.md`.
- `ecad_fill::refill(board.clone())` finds the copper; `Refill::store` puts it into a board as one step that can be undone, `Refill::show` only into the lists of a copy. Under 1 s for most boards, 6 to 15 s for the largest. Not there yet: filling only some zones, teardrops made anew.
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

## Wanted differences to KiCad
- Rule areas that forbid vias forbid all of them. KiCad 11 forgets blind, buried and micro vias.
- The order of equally strict net classes is not compared; KiCad leaves it open.
- A knocked out text box counts as solid. KiCad counts only its text and border, and also counts a border that is not shown.
- Whether some pairs of arcs touch depends in KiCad on where they lie in its memory (the 9 above).

## Good to know
- `clipper2-rust` must stay at 2.0.0: KiCad comes with Clipper2 3.0.0, which is that version. Later ones give other points.
- KiCad changes nets of tracks and vias to those of the pads they touch before it checks a board, so nets in broken boards differ from the file. `ecad_connect::settle_nets` does the same.
- `kicad-cli pcb drc --refill-zones` makes teardrops anew before it fills.
