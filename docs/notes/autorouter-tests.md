# Measuring the autorouter
- `cargo run --release -p ecad-autoroute --example measure -- BOARDS`: strips, routes, compares with the human tracks. Env `DRC=1` with `KICAD_CLI` (KiCad 11) runs KiCad's own check; also `LOG`, `STOP` (seconds), `OUT`. Only violations with a track or via in them count, for both. Boards: KiCad's `demos` and `qa/data/pcbnew`.
- A board needs its `.kicad_pro` next to it, else it gets default rules and looks impossible. Fair rules from the finished tracks: `--example rules_of -- BOARD FOLDER` (used for issue832, issue22475, issue24951, issue6284, issue5093, ultrasound).
- `--example quality -- HUMAN ROUTED` compares detours, bends, tiny pieces, odd angles and the tips of `ecad-advice`. People complain about too many vias, clock lines far too long, tracks too thin for their current, long setup, open ends.

## Numbers
- 2026-12-25, pull request 141: 35 boards, 20 to 1566 connections, 2 to 8 layers, 10,888 connections: all routed, no violations (originals 1,237). 21 % less track, 42 % fewer vias (originals have extra ground vias and length matching). 1 to 260 s with two boards at a time on 2 cores each.
- Left out there: ultrasound (15 connections open, impossible with its rules; the original has 348 open), issue24951 (3 open; the original 110), and the boards with 12 or more layers.
- issue22826's 8 thin tracks are the human's own locked ones, not ours.

## Published numbers to beat
- PCBWorld benchmark (arXiv 2607.05915): 119 real boards, share routed fully with no rule violation. Freerouting 0.80 small, 0.78 medium. The Trouting plugin claims 119 of 119 (KiCad forum topic 72457). GridLess (forum topic 72497) is a topological one in Rust.
