# Autorouter
How it is measured, and the numbers: `autorouter-tests.md`.

## Goals
- The best autorouter there is, not only better than Altium's. Report the numbers honestly.
- Every weak point is part of the goal: clean tracks, pairs with equal lengths, wide supply tracks, no tracks over gaps in the ground, speed on 12-layer boards.
- No setup: one click, defaults taken from the board itself. No LLM.
- Test on complex multi-layer boards of well-known companies that are open source.

## Crates
- `ecad-congest`: fast estimate of how routable a placement is; placement calls it in its inner loop. Plain input, no board type.
- `ecad-autoroute`: `route(&board, &rules, &compute, &watch) -> Outcome { copper, open, wanted }`, `strip`, `Copper::add_to`. Command: `ecad route BOARD [-o FILE] [--again] [--seconds N] [--cores N]`. `ecad-advice` depends on it through `ecad-arrange`, so it can use `ecad-intent`, `ecad-roles`, `ecad-signal`, but not `ecad-advice`.

## Design
- `task` (what must be joined, from board and rules), `grid` (maps per class and per kind of via), `own` (a net's own counted cells, so that many nets are searched at once), `guide` (rough look on 4x4 squares), `search`, `route` (all nets at once, crossings get dearer each round, then settle, `rescue`, `improve`), `plane` (zones as planes with KiCad's gaps and spokes), `joined` (which parts of a net are connected), `world` (exact distances).
- After the search: `tidy` (pulls tracks tight without cutting planes, `guard` takes away what breaks a rule), `polish` (no tiny pieces or odd angles, ends in the middle of pads), `widen` (supplies as wide as their current needs), `real` (fills the zones for real, finds what is still open, corrects the planes; then it tries again), `bridge` (short tracks for pads with too few spokes).
- Each class has a usual and a small via (from the project's `via_dimensions`, else the rules' minimum, not below 0.4/0.2 mm).
- `current`: how much current flows where, from `ecad-intent`; it sets the width of supplies (a width per net) and how many vias stand next to each other.
- The result must not depend on the number of cores.

## Pairs (USB, Ethernet, HDMI, CAN, sense lines)
- `pairs`: pads of P and N that lie next to each other are a *station*; places in front of it where both lines can start side by side are its *gates*, with a short *fan* from each pad. The links between stations are nets of their own (`Net.of_pair`), as wide as both lines.
- `lib::with_pairs`: all nets are planned at once with these fat ones; `split` draws two lines for each and evens out their lengths; then everything else is routed around them, starting from the planned ways. If connections stay open that way, the pairs next to them are given up, in the end all.
- Sides: which line is left is fixed at both ends. The search has 4 copies of all layers for pairs (side at the start, had a via or not); lines change sides at a via.
- Pairs with an impedance or of a fast bus get equal lengths. Slow ones (CAN, sense lines) only lie together, and not if that means a long way around.
- Trap: the second pass only keeps the planned ways if its grid is the same. So step, shifts of the points and the widths of the classes must not depend on the pairs.
- Known gaps: a pin in front of the pads that both lines have to go around on different sides (issue6039); three stations where one has room for one link only (issue14559: the short rest runs apart, 9 mm difference); vias at tight gates (issue11814).

## State and next steps (2026-12-25 22:00)
Merged: pull requests 114 and 141, then wide supplies and pairs. Next, in this order:
1. No fast tracks over gaps in planes, ground vias at layer changes.
2. vme-wren (12 layers, 1036 nets): first plan complete after 98 s, then 130 to 270 s per round, 10 GB of memory, 42 s to set up. After that thor, VCU118, issue25955, issue23053. Weigh it together with the GPU.
3. GPU on wgpu, choice of devices. 4. Blind vias. 5. Lengths of groups (memory). 6. Numbers on all boards, also against Freerouting.

## Devices
- Preferences like Blender's: CPU only with a chosen limit on cores, GPU only, or both together. Default is automatic, and the CPU alone must give the same quality.
- The GPU code can be written without a card. It then needs a test on a real one: one small ready-built program that compares CPU and GPU on the same boards, speed and quality.
