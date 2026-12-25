# Autorouter

## Goals
- The best autorouter there is, not only better than Altium's. Report the numbers honestly.
- No setup: one click, defaults taken from the board itself.
- No LLM.

## Crates
- `ecad-congest`: fast estimate of how routable a placement is; placement calls it in its inner loop. Plain input, no board type.
- `ecad-autoroute`: `route(&board, &rules, &compute, &watch) -> Outcome { copper, open, wanted }`, `strip`, `Copper::add_to`. Command: `ecad route BOARD [-o FILE] [--again] [--seconds N] [--cores N]`.

## Design
- `task` (what must be joined, from board and rules), `grid` (maps per class and per kind of via), `own` (a net's own counted cells, so that many nets are searched at once), `guide` (rough look on 4x4 squares), `search`, `route` (all nets at once, crossings get dearer each round, then settle, `rescue`, `improve`), `plane` (zones as planes with KiCad's gaps and spokes), `world` (exact distances), `tidy` (pulls tracks tight without cutting planes, `guard` takes away what breaks a rule), `real` (fills the zones for real, finds what is still open, and corrects the planes; then it tries again).
- Each class has a usual and a small via (from the project's `via_dimensions`, else the rules' minimum, not below 0.4/0.2 mm).
- The result must not depend on the number of cores.

## Measuring
- `cargo run --release -p ecad-autoroute --example measure -- BOARDS`: strips, routes, compares with the human tracks. Env `DRC=1` with `KICAD_CLI` (KiCad 11) runs KiCad's own check; also `LOG`, `STOP` (seconds), `OUT`. Only violations with a track or via in them count, for both. Boards: KiCad's `demos` and `qa/data/pcbnew`.
- A board needs its `.kicad_pro` next to it, else it gets default rules and looks impossible. Fair rules from the finished tracks: `--example rules_of -- BOARD FOLDER` (used for issue832, issue22475, issue24951, issue6284, issue5093, ultrasound).
- 2026-12-25, pull request 114: 27 boards of 20 to 481 connections, 2 to 8 layers: all fully routed, no violations; 29 % less track, 53 % fewer vias than the originals (which have extra ground vias and length matching). 0.2 to 45 s on 2 cores.
- issue22826's 8 thin tracks are the human's own locked ones, not ours.
- Not measured yet: boards of over 500 connections. Not done: pairs, equal lengths, blind vias, starved thermals (extra spokes), GPU, tracks that end in the middle of pads.
- People complain about: too many vias, clock lines far too long, tracks too thin for their current, long setup, open ends. Measure these.

## Published numbers to beat
- PCBWorld benchmark (arXiv 2607.05915): 119 real boards, share routed fully with no rule violation. Freerouting 0.80 small, 0.78 medium. The Trouting plugin claims 119 of 119 (KiCad forum topic 72457). GridLess (forum topic 72497) is a topological one in Rust.

## Devices
- Preferences like Blender's: CPU only with a chosen limit on cores, GPU only, or both together. Default is automatic.
- The GPU part is planned on wgpu (any card), after the CPU version has no violations or missing connections. It needs a speed test on a real card.
