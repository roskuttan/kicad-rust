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
- As many as it takes for the tracks to fit (`room.rs`). Their length is 0.2 × side of the board × connections (0.14 to 0.31 on 14 finished boards); with the width, gap and vias of the usual net class that is an area. It is compared with the free room of the layers for tracks: the board, less the pads on both sides. With two layers, supplies need tracks too. Fast signals keep away from others, so they count twice. Allowed is 0.17 on two layers, 0.23 on four and 0.15 on more.
- A board without an outline may become 1.25 times as large before it gets four layers, 1.6 times before six, and twice before eight.

### Where these limits come from
Example `other_layers` of `ecad-finish` keeps the outline and the places of all parts, takes the copper off, and lays it again with another number of layers. How full the layers are says example `full` of `ecad-stackup`.

| Board | Layers | Full | Open connections | Time |
| --- | --- | --- | --- | --- |
| CM5 carrier (6 by its maker) | 2 / 4 / 6 | 0.17 / 0.12 / 0.08 | 0 / 0 / 0 | 94 / 22 / 15 s |
| coldfire (4) | 2 | 0.14 | 0 | 36 s |
| One-Air-Max (4) | 2 / 4 | 0.17 / 0.12 | 0 / 0 | 14 / 10 s |
| tinytapeout (4) | 2 / 4 | 0.20 / 0.14 | **64** / 0 | 96 (stopped) / 61 s |
| StickHub (2) | 2 | 0.30 | 0 | 12 s |
| RoyalBlue54L-Feather (8) | 2 / 4 / 6 / 8 | 0.33 / 0.23 / 0.13 / 0.09 | **35** / 0 / 0 / 0 | 60 (stopped) / 23 / 23 / 7 s |
| the same, tracks of 0.15 mm on two layers | 2 | 0.24 | **19** | 90 s (stopped) |
| video (4, tracks on all) | 2 / 4 with two planes | 0.35 / 0.29 | **146** / **28** | 125 / 158 s (both stopped) |

StickHub is the exception: people placed its parts for two layers. We give it four.

## Which order (`order.rs`)
- All orders are tried, up to 12 layers; above that only those that mirror. A cost adds up: height of the tracks over the nearest plane, how much of the current comes back in a supply layer, tracks on tracks, supplies far from ground, supplies without a layer, tracks that would be thinner than 0.12 mm at 50 ohms.
- The weights are ours. They were set so that three boards of professionals come out: 6 layers T G T S G T (CM5 carrier), 10 T G T G T S G T G T (Thor baseboard, the same from the back), 12 with six layers of tracks (vme-wren).
- With 4 layers and fast signals it takes T G G T: tracks on the back over a supply layer have no good way back. The CM5 carrier was made both ways, all connected both times, no error in KiCad 11, 1 tip instead of 2 with T G S T.

## Compared with finished boards

| Board | Theirs | Ours | Why |
| --- | --- | --- | --- |
| vme-wren | 12 | 10 | 784 pins below one chip need 5 layers with tracks |
| Thor baseboard | 10 | 8 | 2099 connections on 179 cm² |
| ddr5-tester (antmicro) | 12 | 6 | DDR5 |
| video | 4, no planes | 8 | 1209 connections on 280 cm² |
| CM5 carrier | 6 | 4 | PCI Express |
| RoyalBlue54L-Feather | 8 | 4 | 183 connections on 13 cm² |
| One-Air-Max, tinytapeout | 4 | 4 | too many connections for 2 |
| coldfire | 4 | 2 | |
| StickHub | 2 | 4 | 140 connections on 6 cm² |
| pic_programmer, mixer, interf_u | 2 | 2 | |

The antenna of RoyalBlue54L is on its radio module, and that of its second radio chip is not connected, so no line on that board needs 50 ohms.

Of the 784 pins of vme-wren, the signals need 4.1 layers with tracks to get out, and get 5.

**Not decided for vme-wren:** routed again with both numbers (`other_layers`, 400 s each, 26 December), 1226 of its connections stay open with 10 layers and 1202 with 12. The router stops long before the layers are full, so this says nothing about how many are needed. Try again when it finishes such boards.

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
