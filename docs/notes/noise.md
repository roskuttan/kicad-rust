# Noise of a board against FCC and CE limits

`ecad noise BOARD` says which fast signal or switching regulator is the loudest 3 m away, at which frequency, with which cable, and what makes it quieter. It says where to look first. **It is never a pass**, and the command says so each time. Keep that.

## How it goes together
- `crates/noise/src/body.rs`: all filled ground and supply areas of all layers are one sheet of rectangles, which with its cables is an antenna. Currents between neighbouring rectangles and charges on them act on each other, with the delay of the way (method of moments). A track over it drives it by its charge, which is its voltage, and by its current. How strong the wave far away is follows from what a wave from there would do at the track (reciprocity), so each track costs next to nothing once a frequency is solved. Cables are added to a solved board, so all setups share that work.
- `source.rs`: how quick, steep and strong a signal is. A clock sends only at its multiples, other signals everywhere, as much of it as a receiver of 120 kHz (1 MHz above 1 GHz) hears.
- `switcher.rs`: regulators. The copper that jumps with half of the coil is a charge; the current jumps through the input capacitor and the chip and comes back in the ground.
- `board.rs`: `Noise::of` puts it together. Cables of 1, 1.23 and 1.5 m at up to four connectors within 12 mm of the edge, one at a time and all at once, up to 1 GHz. The limits are in `limits.rs`: FCC part 15 B and CISPR 32 B, the lower one of both, 3 m away.
- `ecad_channel::Talk::flows` gives the charge and the current of each piece of track.

## What comes from where
- **Calculated:** the board with its cables as an antenna, the currents and voltages on the lines.
- **Standards:** the limits, and what a receiver for noise hears.
- **Data sheets:** how quick a regulator switches and what it carries, where our tables have it. Else 1 MHz and 1 A, called guessed.
- **Rules of thumb:** the speed and the edges of each kind of bus, 3.3 V, a pair that sends 5 % on both lines alike, twice as much by the floor of the test site, twice as much for a quasi-peak detector of what comes by chance, 4 ns for the edges of regulators, 200 ohms for a ferrite.

## Checked
- Against our 3D solver, which has nothing in common with this (example `judge`; a board of 100 by 40 mm, a track of 50 mm in its middle). In air without cables 0.3 dB at most from 300 MHz to 1.5 GHz, with one cable 0.5 dB and with two 0.8 dB from 220 MHz to 1.1 GHz, each 200 mm long. With two cables of 500 mm 1.2 dB from 139 to 500 MHz, and 2.4 dB too quiet at 100 MHz. On FR4 1.4 dB without cables and 0.5 dB with two. **A track 5 mm from the edge** and 3 mm high comes out 2 to 3 dB too loud, as the ground is a coarse sheet there.
- A very small board against the formula of a dipole.
- The board of Shim and Hubing (IEEE Trans. EMC 47, 2005, figure 3), measured in a test chamber with one and two cables of 50 cm: 1.6 dB too high as a mean, 4.4 dB up and down around that, 9.3 dB at the worst of 16 lines. How strong and steep their oscillator is they don't say, 4 V and 3 ns were taken, so the mean says little.
- Their own simulation of a smaller board (figure 5) is 9 to 15 dB lower than ours, with the peaks at the same places. Our 3D solver agrees with ours, so theirs is not used as a reference.

## Not in it
- Supply planes that ring, regulators that ring at each edge, cables that carry signals themselves, chips and heat sinks that radiate, losses of cables, cases of metal.
- What goes back into the supply cable below 30 MHz.
- A track without a plane is only a rough number; one between two planes sends nothing.

## Good to know
- 8 to 15 s for a board on four cores. Most of it are the matrices above 1 GHz, which are only worked out if a clock is quick enough that the standard asks for it.
- In the window: Shift F7, "Signals and radio noise" under Check, see [app-window](app-window.md).
