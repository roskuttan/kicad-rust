# Board simulation

Goal: any normal board gives a useful result without setup, and later with everything that happens to it in the real world, radio noise included. The simulator below it: [simulation](simulation.md).

## State
- Crate `ecad-bench`: the state at rest of a whole board, from the board file alone (so also for imported boards). Voltages and currents of all supplies, where they come from, losses and warmth of each part, and what to look at.
- Crate `ecad-copper`: how currents spread over the real copper of a net, and what they lose. The state at rest uses it: each pad has its own voltage, and a regulator that gets too little because of thin tracks shows it.
- Command: `ecad simulate BOARD.kicad_pcb [--supply NET=VOLTS] [--load NET|PART=AMPS] [--around CELSIUS] [--all] [--netlist]`.
- `Bench::new(&board, &roles, &intent, &settings)`, `.run(Work::Normal | Work::Most)` gives a `State`; `.supplies(&state)`, `.celsius(&state, part)`, `.charging()` (chargers at work, cells nearly empty), `.fades(&most)` (supplies that fail before the battery is empty), `.notes(&normal, &most, charging)`, `State::at_pads(&bench)` (the current of each pad, for the copper).

- `bench.run_in_copper(&mut bench.copper(), work)` gives the `State` with the drops at all pads, and `Losses`: for each net the parts, worst first, the power lost, and whether most is lost in tracks (which), vias or areas. `.copper_notes(&most, &losses)` says what to look at.

## Principles
- Each part has a model of one grade, always shown: by its value, common for its family, guessed, or left out with the reason.
- A processor is only a load. That is said, not hidden.
- A regulator is a voltage source with 1 mΩ and an averaged input current. Limited current sources do not converge, in ngspice neither.
- A supply that a chip turns on is taken as on, and `Bench::switched` says so. One that needs a hand or another board stays off.
- Boards without names of pins (files that scripts and other programs write) take them from the schematic beside them, then from the symbol of the built-in library whose name begins the value of the part (`ecad_bench::pins`, given to `Roles::with_pins`).
- What the resistors at a feedback pin set counts, not the name of the net. If they disagree by more than 8 %, it is a note.

- Copper: the current of a part is shared equally by its pads on a net (for supplies those with the same name). A net's voltage is that at the part where its current comes from; for ground that is the connector it goes back to. A net where this isn't known is left out, not guessed.
- If a board says nothing about its layers, inner copper is taken as 17.5 µm, half of the outer. Many makers do that, and it is the worse case.

## Where things are
- `ecad-copper`: `mesh.rs` makes squares over all copper of a net on a layer (tracks, pads, areas as one shape, so overlaps count once), small at edges and large inside. Sides that an edge cuts count in part, which keeps slanted tracks right. `net.rs` joins the layers by vias and pads, which have one voltage each. `solve.rs` is a multigrid solver: 1 million squares in about 2 s.
- `bench/src/copper.rs` puts both together: circuit, copper, circuit again, until the currents stay the same.
- `chips.txt`, `regulators.txt`: currents and kinds by the start of a name. Typical figures, rounded. One line makes a family known.
- `stand.rs` plain parts and chips, `feed.rs` regulators, `input.rs` where power comes in, `drive.rs` transistors that chips switch, `cell.rs` batteries, `pins.rs` names of pins, `heat.rs` °C per watt by package (rules of thumb), `note.rs` notes.
- The lower side of a battery (`BAT-`, `BATT_N`) is no ground: the transistors of its protection are in between. `View::is_low` knows it by its name.
- Ideal diodes are formulas. With the curve of a diode and a tiny `N`, currents came out of nowhere, in ngspice too.

## How it is checked
- `cargo run --release -p ecad-bench --example bench BOARD...` on KiCad's demo boards (https://gitlab.com/kicad/code/kicad.git, folder `demos`): all with a supply power up, 1,500 parts in 0.1 s.
- `ecad simulate BOARD --netlist > x.cir`, then the example `against_ngspice` of `ecad-sim` with `BEHAVIOUR=ltpsa`: 25 boards give what ngspice gives, within 0.07 % (0.14 % for some currents of 2 nA).
- `crates/bench/tests/board.rs`: a small board, then one mistake at a time. `tests/battery.rs`: a board with a cell, its protection and a charger, without names of pins.

- Copper: strips at any angle, corners, rings, slits, pairs of vias and small nets against formulas (1 to 2 %, vias in a plane 6 %). A second program with a plain grid of 0.05 mm, written apart from this, gave the same drops on a real board with 4 layers: supply within 2 %, ground within 5 %. Squares of 0.04 instead of 0.1 mm change results by 0.2 %, on a board with 0.1 mm tracks and large currents by 2.5 %.
- `cargo run --release -p ecad-copper --example drop -- BOARD NET FROM.PAD TO.PAD=AMPS` for one net, `--example all -- BOARD` for the time that each net takes.
- Traps of the solver: a contact smaller than a square must become that square, or be joined by a weak link. A very strong link made it four times slower. Nodes may only be put together if neither hangs much more on a third one.

## Next
1. Heat in the real copper: how warm each place gets from parts and tracks, with the same solver. Then the copper's resistance follows its warmth. `ecad-advice` still has its own web of resistors (`copper.rs`, `flow.rs`), without areas, and could use `ecad-copper`.
2. Results in the window, on the same engine.
3. Behaviour over time: power-up, steps of the load.
4. Tolerances, temperature, supply noise, crosstalk, static discharge, radio noise, each checked against known results.

Known gaps: tubes, transformers, unknown zeners and drivers of lights are left out; the current of motors and of whatever else hangs outside on a connector has to be told with `--load`; a net's name can win over a 0 Ω jumper that joins two supplies.
