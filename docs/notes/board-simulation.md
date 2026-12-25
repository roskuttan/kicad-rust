# Board simulation

Goal: any normal board gives a useful result without setup, and later with everything that happens to it in the real world, radio noise included. The simulator below it: [simulation](simulation.md).

## State
- Crate `ecad-bench`: the state at rest of a whole board, from the board file alone (so also for imported boards). Voltages and currents of all supplies, where they come from, losses and warmth of each part, and what to look at.
- Command: `ecad simulate BOARD.kicad_pcb [--supply NET=VOLTS] [--load NET|PART=AMPS] [--around CELSIUS] [--all] [--netlist]`.
- `Bench::new(&board, &roles, &intent, &settings)`, `.run(Work::Normal | Work::Most)` gives a `State`; `.supplies(&state)`, `.celsius(&state, part)`, `.charging()` (chargers at work, cells nearly empty), `.fades(&most)` (supplies that fail before the battery is empty), `.notes(&normal, &most, charging)`, `State::at_pads(&bench)` (the current of each pad, for the copper).

## Principles
- Each part has a model of one grade, always shown: by its value, common for its family, guessed, or left out with the reason.
- A processor is only a load. That is said, not hidden.
- A regulator is a voltage source with 1 mΩ and an averaged input current. Limited current sources do not converge, in ngspice neither.
- A supply that a chip turns on is taken as on, and `Bench::switched` says so. One that needs a hand or another board stays off.
- Boards without names of pins (files that scripts and other programs write) take them from the schematic beside them, then from the symbol of the built-in library whose name begins the value of the part (`ecad_bench::pins`, given to `Roles::with_pins`).
- What the resistors at a feedback pin set counts, not the name of the net. If they disagree by more than 8 %, it is a note.

## Where things are
- `chips.txt`, `regulators.txt`: currents and kinds by the start of a name. Typical figures, rounded. One line makes a family known.
- `stand.rs` plain parts and chips, `feed.rs` regulators, `input.rs` where power comes in, `drive.rs` transistors that chips switch, `cell.rs` batteries, `pins.rs` names of pins, `heat.rs` °C per watt by package (rules of thumb), `note.rs` notes.
- The lower side of a battery (`BAT-`, `BATT_N`) is no ground: the transistors of its protection are in between. `View::is_low` knows it by its name.
- Ideal diodes are formulas. With the curve of a diode and a tiny `N`, currents came out of nowhere, in ngspice too.

## How it is checked
- `cargo run --release -p ecad-bench --example bench BOARD...` on KiCad's demo boards (https://gitlab.com/kicad/code/kicad.git, folder `demos`): all with a supply power up, 1,500 parts in 0.1 s.
- `ecad simulate BOARD --netlist > x.cir`, then the example `against_ngspice` of `ecad-sim` with `BEHAVIOUR=ltpsa`: 25 boards give what ngspice gives, within 0.07 % (0.14 % for some currents of 2 nA).
- `crates/bench/tests/board.rs`: a small board, then one mistake at a time. `tests/battery.rs`: a board with a cell, its protection and a charger, without names of pins.

## Next
1. The real copper: voltage drop and heat. `ecad-advice` has the web of resistors of a net (`copper.rs`, `flow.rs`), without poured areas so far.
2. Results in the window, on the same engine.
3. Behaviour over time: power-up, steps of the load.
4. Tolerances, temperature, supply noise, crosstalk, static discharge, radio noise, each checked against known results.

Known gaps: tubes, transformers, unknown zeners and drivers of lights are left out; the current of motors and of whatever else hangs outside on a connector has to be told with `--load`; a net's name can win over a 0 Ω jumper that joins two supplies.
