# Antennas and the network analyzer

`ecad vna BOARD` finds the antennas that are made of copper, calculates what a network analyzer would see of them, and names the small parts that match them to 50 Ω. `ecad vna BOARD U1.21 J3.1` does the same for a line between two pads. Files of a real analyzer are laid over it with `--over`.

## How it goes together
- `ecad-fields`: electromagnetic fields in space, followed through time on a grid (FDTD). Knows nothing of boards. `Flat` makes a grid from flat copper: fine at the antenna and the feed, coarse over the rest of the ground, wide in the air.
- `ecad-antenna`: `find` says which antennas there are, `Model` turns one with the board around it into a `Flat`. The analyzer is joined to the line 0.8 mm inside the ground; that piece is taken off the answer again.
- `ecad-vna`: `way` between two pads by the circuit of `ecad-channel`, `radio` for an antenna with the line and parts between it and its chip, `fit` tries all values that are sold (E24) in the places for small parts, with their losses, and keeps those that stay the best when all are 5 % off. `picture` draws the decibels and the Smith chart.

- `ecad_antenna::coils` finds coils for NFC, `ecad_fields::Coil` calculates them. They are far smaller than the wave (22 m), so no wave is followed: each track is cut into strips, and the current spreads among them by what they induce in each other (Neumann's integral). Copper nearby is a grid of whirls of current. Half a second for a coil.

- How well it radiates: a box around the antenna gathers the fields (`Run::listen`), and `ecad-fields/src/far.rs` turns them into the waves far away. That gives the gain and which part of the power goes out. The words are in `radiates`.
- `--harmonics` runs a second model from 1.9 to 3.1 times the band and says what the chip may send there (FCC 15.205 and 15.247, EN 300 328). Only for 902 to 928 and 2400 to 2483.5 MHz.

## In the window
F12 or "Network analyzer" (`crates/app/src/analyzer.rs`, `smith.rs`). It lists the antennas it finds and measures the first one. A click on a pad measures that pad, and a second one with Shift the way between both. The band is a guess unless a name tells it, so another one is a click away. A `.s1p` or `.s2p` file dropped on the window is laid over it as dots; the maker's file of a bought antenna has a button of its own. An antenna of copper also has a button for its overtones, which take another 15 to 60 s.
- The words are those of the command: both take them from `crates/vna/src/words.rs` and `coil.rs`. Change them there.
- A coil shows the ohms between its ends instead of the Smith chart, and has a field for the capacitor inside its chip.
- Lines and bought antennas are measured anew after each change of the board. Copper takes 15 to 60 s, or 90 s at 433 MHz, so its answer stays, is said to be old, and "Calculate again" starts it.
- How sure it is always stands below the values. Keep it there.
- Only one of F7, F10, F11 and F12 is open at a time.

## Choices
- An antenna is found by the name of its footprint, or as tracks of a radio net that go on for 5 mm without any ground.
- An antenna to buy has no shape on the board. Its maker's file (`--antenna`) takes the place of the calculation; without one it counts as perfect, and that is said.
- If there are places for matching parts on the board, values for just those are given. If not, three places beside the antenna are thought of.
- Copper of other nets near the ground counts as ground, as it is joined to it by its closeness. Holes and gaps smaller than two steps of the grid are closed.
- Edges of copper lie a third of a step beyond the last line of the grid. Without that, everything rings some percent too low.
- Copper goes into the grid only where it covers the whole way between two lines, or gaps would be bridged.

- A coil is a way between two pads that goes around its middle more than 1.5 times, or 0.8 times if a name says NFC. Tracks and the lines and arcs of a footprint count. One drawn as a filled area is not found.
- The copper of all layers counts as one, at the height of the layer next to the coil, because vias join it anyway.
- The board does not know the capacitor inside the chip. `--chip` gives it, and then the one to fit is told.

## Checked
- A box of copper rings within 0.03 % of the formula. A strip half a wave long rings 0.3 to 0.7 % below the answer of Hallén's equation, with a resistance within 1 %.
- A dipole of half a wave sends out 0.99 of what goes in, 1.63 times as strong as evenly to all sides; the book says 1.64.
- The patch of Sheen and others (1990), measured at 7.6 and 18.3 GHz: 7.59 and 18.35 GHz.
- The meandered antenna of Cypress (AN91445), measured on three sizes of ground: 2.9 % and 0.4 % too low, 2.3 % too high. As a KiCad board through the whole way of `ecad vna`: 2.7 % too low.
- The inverted F of the same note, where the size of the ground is not given: 2 to 5 % too high.
- **Bad:** lengths that the note gives for thinner boards. 1.6 mm comes out right (0.6 %), 1.2 and 0.8 mm 2 to 3 % too low, 0.4 mm 12 % too low. Finer grids do not change that. Not explained yet.
- How deep the match is cannot be compared on small boards: with the analyzer's cable in the calculation, it went from -3 to -28 dB. The cable becomes part of the antenna. The command says so and calls the values a start.
- Five windings on boards, measured by others (arXiv 2507.16982): 0.6 to 1.3 % off. A round loop within 1 % of the formula, a plane under a coil within 1 % of the coil's picture in it.
- KiCad's own NFC antenna (demo royalblue54L_feather): 5.0 turns and 0.853 uH. The formula of Wheeler, changed by Mohan, gives 0.83 without the tracks that lead to it. Nobody published a measurement of it.
- No other board of KiCad's demos and of the test boards is taken for a coil.
- Parts that match: against the formulas for an L of two parts.

## Not in it
The solder mask (it makes everything ring a little lower), and parts and shields near the antenna. Of coils: ferrite, how far away they are read, and the readers' matching to 50 ohms.

## Good to know
- The time goes into memory, not into arithmetic: about 300 million cells a second on four cores, 15 to 25 s for an antenna at 2.4 GHz. Wider vectors do not help.
- Voltages are followed until the rest can be told from how they ring (`Run::settle`). Very small numbers are cut to zero, or the processor gets slow.
- A line that leaves its plane for more than 2 mm is cut there by `Advisor::wiring`, so that each piece has its own impedance.
