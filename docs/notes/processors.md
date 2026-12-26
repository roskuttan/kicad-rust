# Processors that run their program

Goal: the running board (F11, `ecad live`) runs the real, compiled program of its processors, as on the table. See [board-simulation](board-simulation.md) for the board around it.

## State
- Crate `ecad-mcu`: `Avr`, an ATmega328P, 168, 88 or 48. All instructions with their cycles, pins with weak resistors, timers 0 to 2 with their waves, serial port, SPI and I²C as the one that gives the clock, converter, EEPROM, watchdog, sleep, interrupts of pins. `load.rs` reads Intel HEX, ELF and plain bytes. Nothing in it knows of circuits.
- `Arm` in the same crate: an STM32F103, F101 or F102 up to 128 KB. Cortex-M3 with all instructions, interrupts by priority and faults (`arm/`), and around it (`arm/stm32/`) the clocks with quartz and PLL, ports with their remapping, timers 1 to 4 (waves, capture, encoders), serial ports, SPI, I²C as the one that gives the clock, converters, DMA, edges at pins, watchdog, checksum.
- `chip.rs`: `Chip::of(name)` finds either, with its pins, `Facts` (resistances, thresholds) and `start(&firmware, quartz)`, which gives a `Core`. All times of a `Core` are in seconds, as an STM32 changes its clock while it runs. A new family is added there, and the board needs nothing new.
- `crates/bench/src/live/brain.rs` joins it to the circuit. `Live::processors()`, `.load(part, &firmware)`, `.said(part)`, `.say(part, bytes)`.
- Command: `ecad live BOARD [--program [U1=]FILE] say "text\n" ...`. Examples `avr` and `arm` of `ecad-mcu` run a program without a board.
- Window (`crates/app/src/live/programs.rs`): the newest `.hex` or `.elf` in the folder of the project is taken by itself (`programs_near`), any other is dropped on the window or chosen. The file is looked at each second, so a new build starts by itself. The list shows what the processor says and has a field to type to it.

## How it works
- `Avr::run(until)` stops when a pin that is joined to something changes, or when it has to know a voltage (`Stop::Sample`, answered by `give`). So it runs ahead of the circuit, which then steps up to that moment. If an input crosses its threshold before that, the processor goes back to a copy of itself (3 KB, an STM32 about 25) and comes again up to the crossing.
- `changed()` is the exact cycle at which a pin changed, also if an instruction ran a little past it.
- Timers are not counted tick by tick: `Timer::tick` jumps from one value that matters to the next, and `look_ahead` only cares about timers that someone listens to.
- Pins on nets where nothing is simulated make no stops. A pin that drives sees its own level at once.
- Bytes that are typed come in as if over the wire, at the speed that the program has set, so the speed is always right.
- Pins: 24 Ω, weak resistor 36 kΩ, thresholds 0.52 and 0.43 of the supply, off below 2.7 V. After power or reset it waits 65 ms and 16 Ki cycles, as an Arduino is set. There is no bootloader, so it begins at once after that.
- All of that is for the AVR. An STM32: 25 Ω, weak resistors 40 kΩ to both sides, thresholds 0.48 and 0.42, off below 1.88 V, 2.5 ms after power. If `BOOT0` is high at the start, it runs what ST put in and not the program, and the list says so (`Doing::Other`).
- An STM32 begins at its own 8 MHz, and the program turns on the quartz. Without one it never gets ready, as in reality. A quartz of another frequency than the program was made for makes everything too fast or slow.
- A part of an STM32 whose clock is off reads as zero and takes nothing. A byte or half a word written to a part is repeated over the word. Both are as in the chip, and find mistakes in programs.
- Loops that only wait (`delay`, an empty `loop`) come back to exactly how they were. `skip_waiting` finds that and skips whole rounds up to the next thing that happens, so not a cycle is lost.
- Wait states of the flash: each jump costs them and one more cycle, so `subs` and `bhi` take 3 cycles without and 6 with two of them. libmaple counts on that in `delay_us`, but says itself that its figure isn't exact. Not measured on a chip.
- The clock is the value of the quartz at its pins (16 MHz if it has none), 8 MHz without a quartz.
- Coils of cables may have 30 times the error of the rest as long as no supply has a probe (`UNSEEN` in `live/mod.rs`). They ring at each edge, and following that took five times as long.

## How it is checked
- Against simavr, with programs made by avr-gcc (not in the repository): 36 instructions with 3,000 random inputs each, all results and flags the same; 17 pieces of code that take the same number of cycles; floating point, `qsort`, `printf`, EEPROM the same. simavr was not used for the times of the converter, SPI, I²C, watchdog and sleep; those were held against the data sheet.
- STM32 against QEMU (`mps2-an385`), with programs made by arm-none-eabi-gcc: 25 kinds of instructions with random registers and flags, 3,000 inputs each, one in sixteen of the plain ones in an `IT` block; `qsort`, `printf`, `sin`, `pow`, 64-bit division, nested interrupts, `BASEPRI`, two stacks: all the same. QEMU doesn't count cycles, and has no STM32F103, so times and parts are held against the reference manual.
- Programs of the Arduino core for STM32 (2.10.1, not in the repository) run unchanged: `digitalWrite`, `analogWrite`, `analogRead`, `attachInterrupt`, `HardwareTimer`, `Serial`, `SPI`, `Wire`, `tone`.
- `crates/mcu/tests/stm32.rs`, with a program of 1.1 KB: waves exact to 1 in 10⁹, an I²C sensor that is read, a byte over SPI, DMA, the watchdog, a wrong quartz, a write to nowhere.
- `crates/bench/tests/live.rs`, with a program in 118 bytes (`tests/data/avr.hex`): waves at pins exact to 1 in 100,000, a lamp within 5 % of its current, the converter gives the voltage of a knob to the last of 8 bits, reset and supply.
- `crates/app/tests/app/live.rs`: found in the folder, dropped, built anew, typed to.
- Speed: alone about 14 times as fast as a real one that never sleeps, some more if it does. A board with six dimmed lights at 1 kHz runs twice as fast as real time without probes.

## Known gaps
- Of the ATmega: comparator, SPI and I²C where another one gives the clock, asynchronous timer 2, programs that write to their own flash, fuses (from the file or otherwise), the bits that switch parts of it off, less current while it sleeps. The clock divider works.
- Chips at I²C and SPI (displays, sensors, memories) don't answer yet, so a program gets no acknowledge.
- Of the STM32F1: USB (so `Serial` over USB says nothing), CAN, the clock with a battery, the window watchdog, dead time and brake of timer 1, timers that drive each other, SPI and I²C where another one gives the clock, both converters together, a program that writes to its own flash, deep sleep (is taken as light sleep), bigger chips than 128 KB.
- Boards that carry a ready module (Arduino Nano, Pro Mini) don't run it yet.

## Next
Displays, sensors and memories at I²C and SPI, and drivers, from their data sheets. Then other families: STM32F4 and G0 (the core is there, F4 needs floating point), RP2040 (two cores, its own small machines at the pins), nRF52, ATtiny, ATmega2560 and 32U4, ESP32. Ready modules (Arduino Nano, Blue Pill).
