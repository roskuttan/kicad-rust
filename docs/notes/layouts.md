# Several finished boards of one schematic

- State 2026-12-26. `ecad layouts SCHEMATIC [--to FOLDER] [--round] [--keep packages|one-side|tracks|layers|all] [--seconds N]`, engine `ecad_finish::layouts`. In the window: Alt F8.
- Every board is placed, routed, filled and checked to the end before it gets a name, so "smallest", "cheapest" and "coolest" are measured, not estimated. Each lies in its own folder with its own project file, as the design rules are read from beside the board.
- `made` is called with each board as soon as it is done, so a window can show them one by one. `Facts` has size, area, layers, vias, tracks, warmth, open connections, faults and tips; `Layout::why` what sets a board apart, `extras` what about it costs more, `Built::swaps` the packages that were changed.

## In the window (`compare.rs`)
- Alt F8, "Smaller or cheaper" on the finished board, or "Show smaller boards" where "Why?" on the board's edge says how large it is and what its parts need.
- The boards stand at one scale beside the present one, which is `Ask::begin`: it is not made again, and its page and settings go to the others. The smallest is picked until somebody picks. Four ticks are `Allowed`; what is ticked off hides its boards at once, more ticks search again. Boards are searched in a temporary folder of ours that is removed afterwards.
- Taking one is one change: `Board::in_place_of`, packages in the schematic (`Along`), and the rules. One undo takes all three back. Taking a second board first undoes the first.
- Rules: a board with fine tracks needs other settings in its project. `Board::beside` holds them until it is saved, then `keep_sizes` (`fine.rs`) writes only the sizes of the usual class and the limits into the project; `ecad_classes::keep` writes the classes of fast signals. The board that was replaced gets its own in `beside` too, so undo and save brings them back.
- The panel says what the present board has and the other one lacks, such as drawings that somebody made.
- Checked with KiCad 11: taken and saved, the lamp (8.5 × 6 mm) and ecc83 (55.5 × 25.5 mm) have no errors.

## Steps to a smaller board
- In this order: closer parts, smaller packages for resistors and capacitors, parts on both sides, tracks of 0.12 mm with vias of 0.45/0.2, two layers more. A person says what may be given up (`Allowed`).
- A step is kept if it saves at least 4 % of the area (`WORTH`), everything is connected, and no more rules are broken than on the usual board. Otherwise it is left out and the next step starts from the last good one.
- Packages (`smaller.rs`): only resistors that take less than 30 mW, and capacitors up to 1 µF, as larger ones lose too much of their capacitance in small packages.
- `ecad_arrange::smallest` tries three proportions at once, halves the way between "fits" and "does not", and routes only what can beat the last board (`below`).
- Not given up: supply, cooling and free space of antennas are judged as on any board. Tips about signals are counted and reported if there are more of them.
- Costs (`making.rs`) are the prices of one maker, read on 26 December 2026: they only serve to compare boards.

## Shapes
- `Options::form` round: the board is a circle, sockets stand at the curve with both ends of their front inside. A shape that somebody drew always stays.
- `ecad_arrange::fit(board, roles, options, ..)` says whether the parts have room on a drawn board, and if not, how much longer and wider it has to be, or that both sides do it. `ecad make` says so instead of leaving parts beside the board without a word.
- Names without a free place first get smaller letters (0.8 mm, or what the board allows), then they are hidden.

## Numbers
KiCad 11 finds no errors and nothing open on any of these boards but the usual bmps.

| Board | Usual | Smallest | Saved | How |
| --- | --- | --- | --- | --- |
| ecc83 | 48 × 36 mm | 55.5 × 25.5 mm | 18 % | closer |
| ecc83, round | 50 mm | 46 mm | 15 % | closer |
| high-current-power | 36 × 26 mm | 24.5 × 17.5 mm | 54 % | closer, both sides, fine tracks |
| high-current-power, round | 38 mm | 26.5 mm | 51 % | closer, both sides, 4 layers instead of 2 |
| complex_hierarchy | 78 × 56 mm | 60 × 60 mm | 18 % | closer |
| StickHub (stopped after 9 minutes) | 38 × 28 mm | 30.5 × 30.5 mm | 13 % | closer |
| bmps | 44 × 32 mm | 29.5 × 21 mm | 56 % | fine tracks |
| sidloc-rffe, 4 layers | 36 × 26 mm | 35.5 × 16 mm | 39 % | both sides, fine tracks |

- sidloc-rffe also comes with 2 layers on 40 × 28 mm, cheapest to make, but with 7 more tips about signals and supplies, and as a cool one of 42 × 30 mm (36 instead of 41 °C above the air at the warmest part).


- The usual board of bmps has 2 connections open, a tighter one of the same parts has none: the router's luck still decides there.
- A smaller step whose sides round up to the old size is tried again smaller (`rounded` in `smallest`).
- It takes 1 to 9 minutes on 4 cores, nearly all of it in the router.

## Next
- In the window: round and other shapes among the boards.
- The smallest ring or L (`ecad-outline` has those shapes; `ecad make --shape` places in them), sockets at any angle on round boards, vias in pads, blind and buried vias, smaller packages of chips.
