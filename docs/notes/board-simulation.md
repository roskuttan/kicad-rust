# Board simulation

The simulator below it: `simulation.md`.

## Aim
Any normal board gives a useful result without setup. Interference from the real world is included, radio noise too. One step at a time, the most useful first.

## Principles
- Each part gets a model of one grade, always shown: its own (`Sim.*` fields), from its value (R, C, L, bead, fuse, jumper, switch, diode, LED), stand-in (regulators, op amps, gates, supply pins of chips as a current), or left out with the reason.
- A processor is only a load. It is named, not guessed.
- Works from the board alone (`ecad-roles`, `ecad-intent`), so also for imported boards.
- Every feature has a command and a place in the window, on the same engine.

## Steps
1. State at rest of the supplies: inputs, regulators, supplies, loads; volts, amps, power and heat of each part; what is stand-in, what is left out.
2. Real copper: voltage drop and heat. `ecad-advice` has the resistor web of a net (`copper.rs`, `flow.rs`, still private to that crate, no poured areas yet).
3. Plots and results in the window.
4. Behaviour over time: power-up, load steps.
5. Interference, each checked against known results: tolerances, temperature, supply noise, crosstalk (`ecad-signal`), static discharge, radio noise sent and picked up.

## State
- 2026-12-25 18:32 UTC: step 1 is started on the branch `claude/project-thread-f55s25`, unfinished: no command and few tests yet.

## Test boards
KiCad's demos (the 14 in `signal-guide.md`), from https://gitlab.com/kicad/code/kicad.git, folder `demos`.
