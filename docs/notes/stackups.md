# Layer stacks

Crate `ecad-stackup`. It chooses the copper layers of a new board from its parts, says why, and writes them the way KiCad keeps them.

## State
- 2026-12-26: `offer(&board, &roles)` gives an `Offer`: choices from few to many layers, the best one, for each its order (tracks, ground, supply), a build that a maker really offers, `why` in one line, and `loses`: what gets worse than with the best. `Offer::with(n)` also gives numbers that nobody would propose, up to 18.
- `ecad layers SCHEMATIC|BOARD [NUMBER]`, `ecad make ... --layers N`. In code: `ecad_finish::stacks` for a schematic, `Wish::layers` (`None` takes the best). `Built::layers` says what was taken and why. A person may always take fewer; nothing is refused.
- `with_layers` writes layers, `(stackup ...)` and the thickness. Planes get the kind "power" and names such as "L2 GND", which `planned` reads again.
- The tip "layer-stack" of `ecad-advice` has a button now: it takes what the maker builds if nobody asks (`usual`).

## In the window (`crates/app/src/layers.rs`)
- F8 on an untouched board (no parts, edge, copper or stack) brings the parts and gives it the best number of layers, as one step to undo. Shift F8 does the same on its way.
- The numbers stand above the cut through the board, the best one marked, with one line why. Pointing at another says what it costs, a click takes it. Nothing is asked, nothing refused.
- They are shown while there is no copper, or while the board is just as we made it. Then a click makes it again from what it was before, and one undo brings the last one back. A board that somebody drew does not show them.
- A chosen 2 is written as a stack of 2 layers, so that Shift F8 and Shift M keep it (`chosen`).
- `Whole::made` keeps what each made board was made of. Versions are counted by the depth of undo, so entries above the present one are dropped at once.

## How many layers (`needs.rs`)
- 4: pairs with edges of 300 ps or less, or lines on their own with an impedance and edges of 800 ps or less (antenna, RGMII), or a chip with a field of 100 pins or more.
- 6: DDR memory.
- Two for each layer with tracks that a chip with a field of pins needs (`fields.rs`): signals inside of each ring of pins, against the ways out between the vias of that ring. Tracks and gaps of 0.1 mm, vias of 0.4 mm; 0.09 and 0.35 where that leaves no way.
- Two for each layer that the signals fill: 0.2 × side of the board × signal connections is their length, and a layer holds 0.6 mm on each mm². Both numbers come from 14 finished boards (length 0.14 to 0.31, filled 0.06 to 0.61).

## Which order (`order.rs`)
- All orders are tried, up to 12 layers; above that only those that mirror. A cost adds up: height of the tracks over the nearest plane, how much of the current comes back in a supply layer, tracks on tracks, supplies far from ground, supplies without a layer, tracks that would be thinner than 0.12 mm at 50 ohms.
- The weights are ours. They were set so that three boards of professionals come out: 6 layers T G T S G T (CM5 carrier), 10 T G T G T S G T G T (Thor baseboard, the same from the back), 12 with six layers of tracks (vme-wren).
- With 4 layers and fast signals it takes T G G T: tracks on the back over a supply layer have no good way back. The CM5 carrier was made both ways, all connected both times, no error in KiCad 11, 1 tip instead of 2 with T G S T.

## Compared with finished boards

| Board | Theirs | Ours | Why |
| --- | --- | --- | --- |
| vme-wren | 12 | 10 | 784 pins below one chip need 5 layers with tracks |
| Thor baseboard | 10 | 8 | 1296 signals on 179 cm² fill 4 layers |
| CM5 carrier | 6 | 4 | PCI Express |
| RoyalBlue54L-Feather | 8 | 2 | |
| One-Air-Max, tinytapeout, coldfire, video | 4 | 2 | |
| StickHub, pic_programmer, mixer | 2 | 2 | |

RoyalBlue54L and tinytapeout were made from their schematics with 2 and with 4 layers: everything is connected each time, with as many rule faults (12 and 5).

People take more layers than the least. Ours is the fewest that should be enough, not the most comfortable.

## Builds (`builds.txt`)
- JLCPCB for 4 and 6 layers (jlcpcb.com/impedance), PCBWay for 4 to 18. Read in December 2026; heights are those after pressing.
- `*` marks what a maker builds if nobody asks. Others cost a little in the choice, and `ecad make` says under which name to order them.
- The loss of the materials is known for JLCPCB only; 0.02 stands for the rest.

## Checked
- KiCad 11 reads the written stack and keeps every value (`pcb upgrade`), and finds no errors on the CM5 carrier made with it.
- Widths for 50 ohms on two layers, as JLCPCB's help page 331 quotes its calculator: 83 mil with ground 30 mil beside, 107 mil without. Ours: 84.0 and 108.3.

## Next
- Memory by its kind: LPDDR4, DDR5 and LPDDR5 ask for more layers than DDR3 and DDR4.
- More layers by itself if connections stay open.
- Vias in pads for fields of 0.5 mm and less; the router can't do those yet.
