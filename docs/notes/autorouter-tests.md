# Measuring the autorouter
- `cargo run --release -p ecad-autoroute --example measure -- BOARDS`: strips, routes, compares with the human tracks. Env `DRC=1` with `KICAD_CLI` (KiCad 11) runs KiCad's own check; also `LOG`, `STOP` (seconds), `OUT`. Only violations with a track or via in them count, for both. Boards: KiCad's `demos` and `qa/data/pcbnew`.
- A board needs its `.kicad_pro` next to it, else it gets default rules and looks impossible. Fair rules from the finished tracks: `--example rules_of -- BOARD FOLDER` (used for issue832, issue22475, issue24951, issue6284, issue5093, ultrasound).
- `--example quality -- HUMAN ROUTED` compares detours, bends, tiny pieces, odd angles and the tips of `ecad-advice`. People complain about too many vias, clock lines far too long, tracks too thin for their current, long setup, open ends.

## Numbers
- 2026-12-26, every connection: the same 41 boards, 12,088 connections, none open (3 before; originals 381). KiCad reports 4 violations, all at the antenna AE1 of issue24951: its copper has no net and the part is not marked as a net tie, so KiCad reports its own pad there, too, and the tracks to it cannot avoid that (originals 1,650). 110.2 m of track, 4,804 vias, 1.9 m on planes. Tips: plane-gap 11 (originals 7), no-ground 1 (3), impedance 3 (2), pair-skew 2 (1).
- Same run, time: 556 s for all (497 before), longest 81 s (video). It is slower where a connection used to stay open: issue24951 55 s (19).
- bmps (2 layers, a chip with 0.4 mm from pad to pad, no spare room between tracks): all 63 connections in 1 s, no violation. The finished board leaves 2 open, at the same chip. sidloc-transceiver: all 424; 12 openings in the solder mask with copper of two nets, from zones and the parts themselves (finished board: 20).
- 2026-12-26, tracks kept off planes and the faster search: 41 boards (rules made with `rules_of` for 9 of them), 12,088 connections, 4 cores, one board at a time. The version before in brackets: 3 open, all on issue24951 (2); originals 381. No violations (0); originals 1,650. 110.3 m of track (107.5); originals 138.0. 4,843 vias (4,480); originals 12,524.
- Same run, tracks on inner planes: 1.9 m (22.6); originals 13.0. Tips: plane-gap 12 (20, originals 7), no-ground 1 (2), impedance 4 (5), pair-skew 2 (2).
- Same run, time: 497 s for all (443), longest 102 s (64). So it is 12 % slower as a whole, though a round takes less than half the time on the largest board: off the planes there is less room and it needs more rounds. Worst: fw16_MCIO8i 102 s (47), video 94 s (64), tinytapeout 36 s (22).
- 2026-12-25, with pairs and planned wide supplies: 36 boards, 20 to 1566 connections, 2 to 8 layers, 10,908 connections: all routed, no violations (originals: 217 open, 1,237 violations). 20 % less track, 41 % fewer vias (originals have extra ground vias and length matching). 0.2 to 122 s with two boards at a time on 2 cores each.
- Of 89 pairs there, share side by side and difference in length (original first): Compute Module 5 90/71 %, median 0.15/0.00 mm; issue22826 11/71 %, 1.09/0.00 mm; issue6284 55/86 %, 4.4/2.3 mm; tinytapeout 90/88 %. Still worse than the original: StickHub 65/40 %, coldfire CAN, issue5093, issue11814, issue6039 (70/0 %).
- Tips of `ecad-advice` on all of them, original against ours: plane-gap 12/16, impedance 4/10, pair-skew 2/4, no-ground 6/6. These are the next to fix.
- Left out there: ultrasound (15 connections open, impossible with its rules; the original has 348 open), issue24951 (3 open; the original 110), and the boards with 12 or more layers.
- issue22826's 8 thin tracks are the human's own locked ones, not ours.

## Published numbers to beat
- PCBWorld benchmark (arXiv 2607.05915): 119 real boards, share routed fully with no rule violation. Freerouting 0.80 small, 0.78 medium. The Trouting plugin claims 119 of 119 (KiCad forum topic 72457). GridLess (forum topic 72497) is a topological one in Rust.
