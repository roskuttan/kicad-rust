# Processors that run their program

Goal: the running board (F11, `ecad live`) runs the real, compiled program of its processors, as on the table. See [board-simulation](board-simulation.md) for the board around it.

## State
- Crate `ecad-mcu`: `Avr`, an ATmega328P, 168, 88 or 48. All instructions with their cycles, pins with weak resistors, timers 0 to 2 with their waves, serial port, SPI and I²C as the one that gives the clock, converter, EEPROM, watchdog, sleep, interrupts of pins. `load.rs` reads Intel HEX, ELF and plain bytes. Nothing in it knows of circuits.
- `crates/bench/src/live/brain.rs` joins it to the circuit. `Live::processors()`, `.load(part, &firmware)`, `.said(part)`, `.say(part, bytes)`.
- Command: `ecad live BOARD [--program [U1=]FILE] say "text\n" ...`. Example `avr` of `ecad-mcu` runs a program without a board.
- Window (`crates/app/src/live/programs.rs`): the newest `.hex` or `.elf` in the folder of the project is taken by itself (`programs_near`), any other is dropped on the window or chosen. The file is looked at each second, so a new build starts by itself. The list shows what the processor says and has a field to type to it.

## How it works
- `Avr::run(until)` stops when a pin that is joined to something changes, or when it has to know a voltage (`Stop::Sample`, answered by `give`). So it runs ahead of the circuit, which then steps up to that moment. If an input crosses its threshold before that, the processor goes back to a copy of itself (3 KB) and comes again up to the crossing.
- `changed()` is the exact cycle at which a pin changed, also if an instruction ran a little past it.
- Timers are not counted tick by tick: `Timer::tick` jumps from one value that matters to the next, and `look_ahead` only cares about timers that someone listens to.
- Pins on nets where nothing is simulated make no stops. A pin that drives sees its own level at once.
- Bytes that are typed come in as if over the wire, at the speed that the program has set, so the speed is always right.
- Pins: 24 Ω, weak resistor 36 kΩ, thresholds 0.52 and 0.43 of the supply, off below 2.7 V. After power or reset it waits 65 ms and 16 Ki cycles, as an Arduino is set. There is no bootloader, so it begins at once after that.
- The clock is the value of the quartz at its pins (16 MHz if it has none), 8 MHz without a quartz.
- Coils of cables may have 30 times the error of the rest as long as no supply has a probe (`UNSEEN` in `live/mod.rs`). They ring at each edge, and following that took five times as long.

## How it is checked
- Against simavr, with programs made by avr-gcc (not in the repository): 36 instructions with 3,000 random inputs each, all results and flags the same; 17 pieces of code that take the same number of cycles; floating point, `qsort`, `printf`, EEPROM the same. simavr was not used for the times of the converter, SPI, I²C, watchdog and sleep; those were held against the data sheet.
- `crates/bench/tests/live.rs`, with a program in 118 bytes (`tests/data/avr.hex`): waves at pins exact to 1 in 100,000, a lamp within 5 % of its current, the converter gives the voltage of a knob to the last of 8 bits, reset and supply.
- `crates/app/tests/app/live.rs`: found in the folder, dropped, built anew, typed to.
- Speed: alone about 14 times as fast as a real one that never sleeps, some more if it does. A board with six dimmed lights at 1 kHz runs twice as fast as real time without probes.

## Known gaps
- Of the ATmega: comparator, SPI and I²C where another one gives the clock, asynchronous timer 2, programs that write to their own flash, fuses (from the file or otherwise), the bits that switch parts of it off, less current while it sleeps. The clock divider works.
- Chips at I²C and SPI (displays, sensors, memories) don't answer yet, so a program gets no acknowledge.
- Boards that carry a ready module (Arduino Nano, Pro Mini) don't run it yet.

## Next
Cortex-M (STM32, RP2040, nRF52), with the same way to join: a processor needs `run`, `set_level`, `pin`, `give`. Then modules, displays and sensors at I²C and SPI.
