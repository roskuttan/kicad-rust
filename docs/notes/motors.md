# Motors that turn on the running board

Goal: a motor behaves as in real life: it needs time to start, takes more current under load, brakes, loses steps, and heats without turning when it is stuck. Nobody has to describe it first. See [board-simulation](board-simulation.md).

## State
- `crates/bench/src/live/motor.rs`: motors with brushes, fans (with their speed signal), steppers with two coils or four half ones, three phases, servos. They are found by their names (MOTOR, FAN, PUMP, 28BYJ, NEMA17, SERVO) and at plugs whose pins are at the outputs of bridges or of pairs of transistors. Two pins are a plain motor, three are three phases, four a stepper.
- `crates/chips/src/servo.rs`: a servo reads its pulse as the usual ones do, 0.544 ms for 0° and 2.4 ms for 180°, and needs 0.1 s for 60°.
- `crates/chips/src/steps.rs`: drivers with step and direction: A4988, A4983 to A4985, A4982, A3967, A3979, DRV8811, DRV8824, DRV8825, DRV8424, DRV8434, TMC2208, TMC2209, TMC2224 to TMC2226, as a chip or on the usual small board. The current comes from the voltage at the reference and the resistors at the coils. On a small board nothing tells it, so it is a slider.
- The window lists them with speed, current and load, and draws a shaft beside each (`crates/app/src/live/turns.rs`). In `ecad live` they are the table "Motors"; `set J2.load=50` loads one.

## Principles
- A motor is a circuit: resistance, coil and the voltage that it makes while it turns. Its speed and angle are voltages of a second circuit, so one step of time holds for all. Load is per cent of the most it can move.
- Volts, amperes, turns or steps are read from the value (`MOTOR 12V 300RPM`, `NEMA17 1.5A 200 steps`). The rest is usual for that size, and the list says so. Everything can be changed.
- Where a plug could be for a servo but the board doesn't say so, it only shows after three good pulses.
- Bridges say in `wired.txt` where the diodes for the kick of a coil are (`coils in`, `out` or a pin). If they are missing, the board gets a warning.
- Coils and speeds of motors, cables and the capacitors at supplies bear more error than signals, as long as nobody looks at them (`calm`). A supply with a probe is exact.

## How it is checked
- `crates/bench/tests/motors.rs` against formulas: speed without load, 63 % of it after the time constant, half the speed with half the load, the current when stuck; 40 steps exact and 40 steps lost with too much load; one turn of three phases in 42 field steps; two pulses a turn of a fan; the angles of a servo; an A4988 whose reference sets 1 A.
- A whole board, made with `ecad make` and run with a program for an ATmega328P: A4988 with a NEMA17 at 4.9 kHz in sixteenths (92 turns a minute, as calculated), a motor behind a TB6612, a servo that follows a knob, and a fan.

## Known gaps
- Speed: that board switches a motor at 7.8 kHz and runs at a fifth of real time. Each edge still takes about 16 steps of the solver.
- Drivers of steppers show the average of their coils, without the ripple of their chopping. Not there: those that are set over a bus (TMC2130, TMC5160), L297, L6208, STSPIN220, TB6600, SLA70xx; drivers for three phases by name; Hall sensors and encoders at motors.
- Friction is a part of the load, and nothing swings or hits an end.

## Next
Drivers over a bus, encoders and Hall sensors, then speed.
