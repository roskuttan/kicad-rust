# Measuring the autorouter
- `cargo run --release -p ecad-autoroute --example measure -- BOARDS`: strips, routes, compares with the human tracks. Env `DRC=1` with `KICAD_CLI` (KiCad 11) runs KiCad's own check; also `LOG`, `STOP` (seconds), `OUT`. Only violations with a track or via in them count, for both. Boards: KiCad's `demos` and `qa/data/pcbnew`.
- A board needs its `.kicad_pro` next to it, else it gets default rules and looks impossible. Fair rules from the finished tracks: `--example rules_of -- BOARD FOLDER` (used for issue832, issue22475, issue24951, issue6284, issue5093, ultrasound).
- `--example quality -- HUMAN ROUTED` compares detours, bends, tiny pieces, odd angles and the tips of `ecad-advice`. People complain about too many vias, clock lines far too long, tracks too thin for their current, long setup, open ends.

## Numbers
- 2026-12-25, with pairs and planned wide supplies: 36 boards, 20 to 1566 connections, 2 to 8 layers, 10,908 connections: all routed, no violations (originals: 217 open, 1,237 violations). 20 % less track, 41 % fewer vias (originals have extra ground vias and length matching). 0.2 to 122 s with two boards at a time on 2 cores each.
- Of 89 pairs there, share side by side and difference in length (original first): Compute Module 5 90/71 %, median 0.15/0.00 mm; issue22826 11/71 %, 1.09/0.00 mm; issue6284 55/86 %, 4.4/2.3 mm; tinytapeout 90/88 %. Still worse than the original: StickHub 65/40 %, coldfire CAN, issue5093, issue11814, issue6039 (70/0 %).
- Tips of `ecad-advice` on all of them, original against ours: plane-gap 12/16, impedance 4/10, pair-skew 2/4, no-ground 6/6. These are the next to fix.
- Left out there: ultrasound (15 connections open, impossible with its rules; the original has 348 open), issue24951 (3 open; the original 110), and the boards with 12 or more layers.
- issue22826's 8 thin tracks are the human's own locked ones, not ours.

## Published numbers to beat
- PCBWorld benchmark (arXiv 2607.05915): 119 real boards, share routed fully with no rule violation. Freerouting 0.80 small, 0.78 medium. The Trouting plugin claims 119 of 119 (KiCad forum topic 72457). GridLess (forum topic 72497) is a topological one in Rust.
