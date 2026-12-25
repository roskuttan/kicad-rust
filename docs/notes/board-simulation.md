# Board simulation

Goal: any normal board gives a useful result without setup, and later with everything that happens to it in the real world, radio noise included. The simulator below it: [simulation](simulation.md).

## State
- Crate `ecad-bench`: the state at rest of a whole board, from the board file alone (so also for imported boards). Voltages and currents of all supplies, where they come from, losses and warmth of each part, and what to look at.
- Command: `ecad simulate BOARD.kicad_pcb [--supply NET=VOLTS] [--load NET|PART=AMPS] [--around CELSIUS] [--all] [--netlist]`.
- `Bench::new(&board, &roles, &intent, &settings)`, `.run(Work::Normal | Work::Most)` gives a `State`; `.supplies(&state)`, `.celsius(&state, part)`, `.notes(&normal, &most)`, `State::at_pads(&bench)` (the current of each pad, for the copper).

## Principles
- Each part has a model of one grade, always shown: by its value, common for its family, guessed, or left out with the reason.
- A processor is only a load. That is said, not hidden.
- A regulator is a voltage source with 1 mΩ and an averaged input current. Limited current sources do not converge, in ngspice neither.
- What the resistors at a feedback pin set counts, not the name of the net. If they disagree by more than 8 %, it is a note.

## Where things are
- `chips.txt`, `regulators.txt`: currents and kinds by the start of a name. Typical figures, rounded. One line makes a family known.
- `stand.rs` plain parts and chips, `feed.rs` regulators, `input.rs` where power comes in, `heat.rs` °C per watt by package (rules of thumb), `note.rs` notes.

## How it is checked
- `cargo run --release -p ecad-bench --example bench BOARD...` on KiCad's demo boards (https://gitlab.com/kicad/code/kicad.git, folder `demos`): all with a supply power up, 1,500 parts in 0.1 s.
- `ecad simulate BOARD --netlist > x.cir`, then the example `against_ngspice` of `ecad-sim` with `BEHAVIOUR=ltpsa`: 15 boards give what ngspice gives, within 0.04 % (0.14 % for one current of some nA).
- `crates/bench/tests/board.rs`: a small board, then one mistake at a time.

## Next
1. The real copper: voltage drop and heat. `ecad-advice` has the web of resistors of a net (`copper.rs`, `flow.rs`), without poured areas so far.
2. Results in the window, on the same engine.
3. Behaviour over time: power-up, steps of the load.
4. Tolerances, temperature, supply noise, crosstalk, static discharge, radio noise, each checked against known results.

Known gaps: tubes, transformers and unknown zeners are left out; a net's name can win over a 0 Ω jumper that joins two supplies.
