# Simulation

- Goal: full board simulation, for any board: plots in the window, marked stand-in models for parts without one, real copper (resistance, voltage drop, coupling), heat; a processor is only a load unless its firmware runs too, and the app says so. Also supply noise, crosstalk, tolerances and temperature, static discharge, and radio noise (hardest, last), each checked against known results.
- Approach: ngspice's device equations and methods ported to Rust (its licence is modified BSD, notice in `crates/sim/NOTICE`). No C library is used. KiCad runs ngspice with behaviour `ltpsa`; ours is `Dialect::LTSPICE_PSPICE`.
- Crates: `ecad-spice` (netlists and model libraries), `ecad-sim` (parts and analyses), both PR 30; `ecad-simulate` (schematic to netlist from the `Sim.*` fields, PR 50; `Study`, `Record`, `Measure`, `Workbook`, PR 60).
- Command: `ecad simulate SCHEMATIC [--run ".tran 1u 10m"] [--show "V(/out)"] [--measure "RMS P(R1)"] [--table FILE.csv] [--signals] [--netlist]`. Without `--run` it takes the `.wbk` workbook, else the texts of the schematic, else `.op`.
- For the window: `Study::new(&circuit, &sources, commands)`, `.signals(command)`, `.run(command, &signals, &mut |part| true)` gives a `Record` with curves and units.
- Check against ngspice: `cargo run --release -p ecad-sim --example against_ngspice FILE.cir` (apt package `ngspice`; env `NGSPICE`, `BEHAVIOUR=ltpsa`, `LIST=1`). 11 of KiCad's 18 simulation demos run, now straight from the schematic.
- Check netlists against KiCad 11: `cargo run --release -p ecad-compare -- --spice FOLDER...` (env `KICAD_CLI`; `--saved` reads `.cir` files beside the schematics). 35 of 41 the same; the others are explained in PR 50.
- `kicad_builtin_opamp` and similar models live in `Simulation_SPICE.sp` of KiCad's installed symbol libraries. Not bundled yet.
- `Simulation::live(longest)` gives a `Live` circuit that runs on and whose resistors and sources can be changed at any time (`crates/sim/src/live.rs`). The running board uses it.
- State 2026-12-25 18:05 UTC: everything is merged (PR 30, 50, 60), no open branch.
- Next: whole boards without setup, see `board-simulation.md`. Then here: XSPICE digital and special parts (most of the 7 missing demos); BSIM3 (PSpice level 7, demo Q17ng); Royer converter (phase) and power supply (start-up) differ from ngspice; lines with losses, IBIS, noise, JFET level 2, MOS levels 6 and 9.
