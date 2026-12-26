# Fast signals without setup

Crate `ecad-classes`. It finds the fast signals of a board, works out how wide their tracks have to be on each layer and which of them have to be equally long, says why, and writes it the way KiCad keeps such things. Impedances come from the field solver (`ecad-signal`), what a signal is from `ecad-intent`.

## State
- 2026-12-26: `plan(&board, Scope)` gives a `Plan`: classes (one for each bus and impedance, with width, gap, impedance and reason for each layer) and groups (bytes and commands of memories). `Scope::Open` takes the nets that nobody chose a net class for, `Scope::All` every net.
- `Plan::try_on` lets a board go by it without any file (`Board::beside`), `keep` writes that to the project once the board is saved, `Plan::store` writes at once.
- Command: `ecad signals BOARD [--set] [--all]`. `ecad make` and the window use it by themselves for each new board (`ready.rs` in `ecad-finish`).

## Memories (`memory.rs` in `ecad-intent`)
- A chip is a memory by its pins, with the names of JEDEC. If its own name is that of a memory (`MT41`), strange pins beside them do not matter. Lowered letters, as in `V_{DD}` of KiCad's own symbols, are put back in the line when `ecad-roles` reads a pin (`markup::level`); 795 of KiCad's 24,908 symbols have such pins. SDRAM, octal memory (HyperRAM), DDR1 to DDR5, LPDDR3 to LPDDR5. Both chips and modules; half bytes of server modules too.
- `Intent::memories` lists for each: bytes (data, mask, strobe), commands with their clock, channels. A processor or FPGA beside it is not taken for one.
- Right on vme-wren (DDR4), and on antmicro's `lpddr4-testbed`, `ddr5-testbed` and `ddr5-tester` on GitHub.
- `Intent::doubts` tells what looks like a memory but was not taken for one. `ecad signals` says it, with what to do. None on the 23 boards that we have here. Pins of an FPGA that start with `IO_` say nothing about what is on them.

## Commands from chip to chip (`chain.rs` in `ecad-intent`)
- From DDR3 on, `Intent::chains` has for each command line the order from the controller past all chips to the resistor behind the last one, the same for all lines. `ecad signals` prints it. Tip `memory-branch` with the lesson `fly-by` tells of lines that branch off so far that it does harm.
- The numbers come from the example `commands` of `ecad-channel`: seven lines past four chips 12 mm apart, planes 0.1 and 0.2 mm away, all bits as bad as they can be. Lowest eye in mV:

| | DDR3-1600 (300 needed) | DDR4-2666 (180 needed) |
| --- | --- | --- |
| 0.75 heights between the lines | 443 to 528 | 61 to 366 |
| 2 heights | 676 to 745 | 425 to 539 |
| 5 heights | 771 to 817 | 562 to 577 |
| 2 heights, branch of 12 mm | 690 to 750 | 456 to 588 |
| 2 heights, branch of 25 mm | 549 to 779 | 361 to 512 |
| 2 heights, branch of 50 mm | 322 to 549 | shut to 47 |

- So lines of memories want room of twice the height above the plane (`Bus::room`, `Line::room`). It is a wish and no rule of KiCad, as it can't be kept between the pins of a chip.
- A branch gets a tip when the signal needs more than half of an edge to its end: 17 mm with DDR3, 12 with DDR4, 6 with DDR5. Makers ask for 2 mm (TI, SPRABI1D), which is what to aim for.

## Targets (`bus.rs`)
| | Lines | Pairs | Byte to its strobe | Commands to the clock |
| --- | --- | --- | --- | --- |
| DDR3 | 50 | 100 | 10 ps | 20 ps |
| DDR4 | 45 | 85 | 2 ps | 3 ps |
| DDR5 | 42 | 78 | 10 ps | 10 ps |
| LPDDR4 | 42 | 82 | 10 ps | 10 ps |
| LPDDR5 | 40 | 75 | 10 ps | 10 ps |

Impedances lie between those that AMD (UG863), TI (SPRAD06C), NXP (AN5097) and Intel ask for, and inside of the range that each of them allows. The lengths of DDR4 are TI's, the strictest. The controllers of the others align each byte by themselves; 10 ps is our choice, their makers allow more.

## Sizes
- A pair gets the smallest gap that is as wide as its lines, or 0.15 mm: there an error of the maker changes the least. Never less than 0.1 mm (0.127 on two layers).
- A layer where no usual track comes within 10 % gets `disallow track`, if there is a better one.
- If chips have their pins in a field, the class gets a clearance of 0.1 mm.

## How it is written
- Net classes such as "DDR4 45 ohm" and "DDR4 U2 byte 0", patterns with the full names of the nets, a tuning profile for each class. Names decide what is ours: that is replaced each time, all else stays.
- `.kicad_dru`: our block comes first, so that rules of people win.
- A tuning profile asks for exactly its width, so tracks could not get narrower at the pins of a chip. So each size also has a rule with a range: from what makers can do to 1.1 times the best width. The gap of a pair has no upper limit, as its lines come from pins that are further apart; without one of ours, KiCad would take that of the profile.
- KiCad does not open a project whose profile lacks any key. Delays are in attoseconds for each millimetre, sizes in nanometres.
- KiCad takes only one skew rule for a track, the last that fits. So the lines of a pair in a byte get no rule of their own.

## Checked
- Widths against 14 sizes that antmicro publishes for the DDR5 and DDR4 boards, "calculated as X Ohm": lines within 3 %, pairs within 7.5 % (`agrees_with_the_sizes_of_finished_boards` in `ecad-signal`).
- KiCad 11 reads what we write on four memory boards, and counts the same lengths out of range as we do: 64, 15, 0 (vme-wren hides them).

- StickHub made from its schematic with and without this: all 140 connections laid and no rule broken both times. With it the four USB pairs have the width for 90 Ω as a rule that KiCad checks too. CM5_MINIMA_3 and RoyalBlue54L come with classes for their pairs that people chose, so nothing changes there.

## Loss (`loss.rs` in `ecad-signal`)
- Copper: Wheeler's rule, two more solutions with all surfaces moved by a hundredth of the thickness. It agrees within 1 % with the square of the current added up over tracks and plane (at 4 times finer pieces), and within 1.3 % with Pozar's example 3.5. Insulation: the materials of each loss tangent changed by 2 % in turn; 0.3 % off that example.
- What becomes of a signal on the way: [signal-eyes](signal-eyes.md).

## Good to know
- The router keeps the width of each layer, for single nets and for pairs, and stays off layers that a rule forbids.
