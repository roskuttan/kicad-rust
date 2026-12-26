# What the receivers see

`ecad eye BOARD [NET...] [--speed GBIT] [--all]` works out the eye at each receiver of every fast signal, from the finished board and without any setup. Says for each one whether it is enough and who asks for that, what takes the most from it, and what would make it better.

## How it goes together
- `ecad-signal`: cuts through tracks (`field.rs`), what they lose (`loss.rs`), plated holes (`hole.rs`). `Lines` keeps all answers.
- `ecad-wave`: `Line` (a cut at each frequency), `Network` (lines, parts, ports; scattering, voltages and waves along the lines), `Eye`, `Beside` (what a neighbour does), `Touchstone`. Knows nothing of boards.
- `Advisor::wiring` in `ecad-advice`: tracks of a signal cut into stretches with the same things around them, holes with their pads and openings, pads.
- `ecad-channel`: `Channel` makes the circuit of a signal with its partner and all small parts in its way. `Traffic` says how fast each kind of signal is, what sends it and what a receiver needs. `Eyes::sights` gives the eyes, `Eyes::changes` what would help.

## Choices
- The eye is the worst case of all patterns of bits (Casper 2002), from the answer to one bit. So no pattern has to be tried, and a real one is never worse.
- Signals are worked out one by one, neighbours are added to first order by reciprocity. Neighbours of the same byte or the same commands switch at the same time, all others at the worst one.
- `changes` guesses nothing: it takes the part, the stub or the neighbour away and works out the eye again.
- Parts marked as not fitted are left out. A way that nothing gets through is not listed.
- PCI Express at 2.5 and 5 GT/s and USB 3 send repeated bits 3.5 dB softer.
- DDR5, LPDDR5, USB 3, HDMI, SATA and DisplayPort have no limit that we have read in a source. They get numbers without a verdict.
- Commands of DDR3 and DDR4 have limits of their own. A line that only its name takes for one of a memory gets no verdict, as nothing says whether it is data or a command.
- Resistors in one case of two, four or eight count like single ones.
- Among the changes that `changes` tries is a whole plane below the signal.

## Checked
- Lines and networks: exact formulas, Pozar's examples. Measured with a real network analyzer (boards of scikit-rf's examples; `cargo run --release -p ecad-wave --example measured`): permittivity and loss taken from one line, another kind of line foretold. Its delay is 1 % off and its loss 1 to 16 % too low. A line with steps in its width: what comes through within 0.4 dB up to 3 GHz and 0.8 dB at 5 GHz, what comes back mostly within 0.7 dB up to 3 GHz.
- Holes: a thick plane against the formula of a coaxial line (0.1 %), a round plate against Love (1.6 %). The notch of a hole with a stub that Simonovich, Bogatin and Cao measured at 4.3 GHz (2011) comes at 4.30 to 4.39 GHz. The rule of Johnson and Graham gave twice the capacitance.
- Neighbours against four lines solved at once: between planes within 2 % at the near end and 0.8 % of the signal at the far end. On outer layers 3 to 5 % at gaps from two widths on, 9 to 13 % at one width.
- vme-wren: of 132 ways of its DDR4, all 122 with a known limit are open. Its PCI Express is open with either the plug or the SFP cage fitted, and shut with both, as both hang on one line. StickHub: 16 of 16 USB ways open.
- No eye was compared with a measured one yet.

## Not in it
Jitter and noise of the chips, equalizers in receivers, holes beside holes, and tracks on the next signal layer without a plane between. Where a track has no plane at all, it is taken for one of 90 Ω, and the length of that is told.

## Good to know
- The time goes into cuts through neighbours. Gaps are rounded to 6 % and turned cuts count as one, so that many are the same.
- `Clocking` must be long enough for the echoes of the longest signal of that speed, or they come back at the start.
- The net between the two resistors that end a clock has no partner, and may have the lowest number. Whether something is a pair has to be asked of all its nets.

## One edge, and the running board
`ecad edge BOARD [NET...]` says how clocks and other plain logic arrive: how late, how far they go past their end and fall back, whether a receiver may count twice, and the smallest resistor at the chip that calms them. An eye needs a speed; an edge does not.
- `ecad_channel::steps(advisor, board, net, drive)` follows one edge from each chip of a line to all others. `Step::follow` adds up any changes of the chip that sends, so a simulation gets the volts at each receiver from the ones and zeros of a pin, without a window and on any thread. Work it out once for each net and driver; `follow` then costs next to nothing.
- Checked against sums by hand: a chip with the ohms of its line gives a clean edge, one of 10 ohms goes 67 % too far and falls 44 % back.
- Too far is more than 20 %, a rule of thumb: most chips allow 0.3 V over their supply, and their inputs clip the rest.
