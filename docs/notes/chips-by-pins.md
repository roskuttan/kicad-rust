# Drivers, lines, amplifiers and sensors by their pins

Goal: any chip does its work on the running board, not only those with a program. Chips that only move levels or make a voltage in proportion are lines in tables, read by their pin names. See [board-simulation](board-simulation.md) and, for chips that speak by I²C and SPI, [devices](devices.md).

## State
- `cargo run --release -p ecad-bench --example known [LIBRARY]` counts how many of all chips do their work: with those of our own library 6,432 of 18,988. With a library it lists those that don't. Regulators 1,386, power modules 1,413, by tables 1,835, logic 852, amplifiers 432, chips on buses 229, with programs 127.
- `crates/bench/src/live/wired.txt`: what moves levels. Drivers of motors and coils, RS-232, RS-485, CAN, LVDS, isolators, optocouplers, level converters, analog switches. `gains.txt`: what gives a voltage or current by a formula. Current meters and sensors, instrumentation amplifiers, thermometers, magnetometers, pressure sensors, reset chips. The heads of both files explain their words. `wired.rs` reads both, `formula.rs` the formulas, `build.rs` puts them into the circuit (`wire`, `formulas`).
- `crates/bench/src/triangle.rs`: operational amplifiers and comparators by the names of their pins, so also those that no table knows. `live/amps.txt` has the speed and limits of about 170 types; others get usual ones, and that is said.
- `references.txt`: references of two and three pins, also the TL431.
- `relays.txt` and `relay.rs`: which numbers are the coil and the contacts, what the coil takes, and whether the relay stays (one coil that turns, or two). The voltage comes from the name (`SRD-12VDC`, `JQC-3FF-005`, `RT314012`), else from the net at the coil, and then it is called a guess.

## Principles
- An entry is found by the longest start of a name that fits, and it only counts if its pins are found. `NAME$` doesn't go on with a digit (`LM35$` is not the LM358).
- `by` reads a figure from the end of a name (the gain of an INA180A2). If the name hides it, the usual one is taken and the mark says that it is a guess. With `must by` the chip isn't taken then. Two letters such as `HO` always need `must by`: a "Horizontal" power jack was once a current sensor.
- What a sensor feels is a slider (`feel`).
- The path of a current sensor is a resistor of the board (`Fit::meters`, added in `stand.rs`), so the supply behind it is the same supply. Without that, someone was thought to plug in another one there.
- Drivers lose voltage as in their data sheets: a bipolar L298 2.1 V at 0.8 A, a DRV8833 0.35 V.
- What KiCad's symbols or data sheets don't say isn't made up silently: `lacks` tells it.

- All figures here are typical ones from memory until somebody compares them. `crates/bench/src/checked.txt` lists the chips that were compared, with whose sheet. Only those are `Likeness::Sheet`; the rest are `Typical`, which the window, `ecad live` and `ecad simulate` call values that nobody has checked. Add a line only after comparing each figure that the model uses.

## How it is checked
- `crates/bench/tests/wired.rs`, `gains.rs`, `relays.rs`: small boards against figures of the data sheets, such as the gain of an INA180 by its name, 1 % for an LT6106, 10 mV for an AD8221, 5 mV for an ACS712, the 200 ms of a MAX809, 2.0 V between the lines of CAN.
- Compared with a sheet so far: only the ULN2003A and the efficiency of the NCP1597A. The pins of the relays were compared with the drawing of each symbol. Unsure: an L9110 with both inputs high.
- A whole board, made with `ecad make` from a schematic and run with a program: L298N with a load, ACS712, LM35 behind an MCP6001, LM4040 as reference, MAX811 at the reset, PC817, ULN2003A with a relay, MAX485, A1101. The program reads 25.0 °C for 25 and 59.8 for 60, and 0.41 A through 22 Ω at 90 % of 12 V less the loss of the L298. It runs 1.25 times faster than real time.

## Known gaps
- Few of these yet: analog switches (20 of 174), ADCs (12 of 189) and DACs (1 of 156), LED drivers (26 of 131), battery chips (67 of 159), character displays (4 of 125), audio amplifiers (18 of 107), light sensors, step motor drivers with step and direction, USB to serial.
- Motors are only a load and don't turn. Relays have no kick of the coil and contacts that don't bounce. The filter pin of an ACS712 does nothing.
- 3.3 V at an input that asks for more is only told by not working.

## Ready power modules
- `module.rs`: isolated DC/DC modules and those for the mains, 1,407 of the 1,416 in KiCad. Voltages, current and power come from the description that KiCad writes into the board, or else from the name (`B0505S-1W`, `HLK-PM03`), which is then marked as a guess. Traco counts its voltages (`-2411` is 5 V), so its names alone tell nothing.
- Usual for their size, not from sheets: efficiency 74 to 90 %, a quarter of the loss without a load, coming up in 2 to 30 ms, a limit of 1.5 times the current. Those without regulation make a tenth more without a load and follow their input.
- What is isolated has its own ground, mostly without a name. `View::is_low` knows it, and it is joined to ground for the calculation, where no current flows. Pins that turn a module on or trim it are not followed.
- The mains are 230 V that stay, as an average: power is right, but the real current is higher (its peaks aren't shown). `--supply` or the field in the window makes it 120 V.
- `mains_note` warns when other copper is nearer than 5 mm to nets at the mains (IEC 62368-1, 250 V). `ecad_bench::sides` gives the pads on both sides of the isolation of a module or relay.

## Next
One model for each kind of chip, filled from its data sheet: amplifiers, resets, drivers, switches, converters and logic still use the tables here.
Then motors, servos and step motors that turn, with the drivers for them; seven-segment digits; the libraries above, the largest first.

## Figures from data sheets
- The part library writes the figures, `crates/library/data/facts.txt` (see [part-library](part-library.md)); `crates/bench/src/figures.rs` decides what a kind of chip does with them. No figure goes into the tables here by hand where a sheet gives it. Only sheets that programs may read, or that a person drops in.
- A part on a board can carry its own figures in a field `Figures`, in the form of such a line. They count before those of the library.
- Regulators are done: drop by current, limit, start, undervoltage, enable with its hysteresis, own current, losses of the switches. `untold` names what a sheet doesn't say and usual values stand in for; the chip is then marked as typical.
- How long a switch takes to turn is in no sheet. `TURNS` is fitted to one chip, the NCP1597A: its efficiency at 1 A and 2 A and three voltages comes out within 2.5 points. Other chips can be further off.
