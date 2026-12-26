# ESP32 that runs its program

Goal: a board with an ESP32 runs the program that would be flashed, unchanged, from the first instruction on. See [processors](processors.md) for what all processors share.

## State
- `Esp` in `crates/mcu/src/esp`: the ESP32-C6, as a bare chip or as a WROOM or MINI module. RISC-V with compressed, multiplying and atomic instructions, interrupts by priority, memory guards (`core.rs`, `ops.rs`), the flash through its table (`space.rs`).
- It runs the program that is really burnt into the chip, then the bootloader, then the program. So start-up messages, checksums, `BOOT` and resets are the real ones, not made up.
- Parts (`parts/`): pins with their matrix, PWM (LEDC), both serial ports and USB serial, converter, I²C, SPI, RMT, pulse counters, motor outputs (MCPWM), DMA, timers, watchdogs, clocks, fuses, temperature, AES, SHA, RSA, elliptic curves.
- Programs: one whole `.bin`, the `.bin` of the program alone, or `.elf` (`image.rs`). What lies beside it is used: `flasher_args.json`, `bootloader.bin`, `partitions.bin`, file systems. What is missing is filled in with a usual bootloader and table.
- What a program turns on that isn't simulated is named (`missing.rs`), so nobody takes its silence for the real thing.
- MicroPython runs, see [python](python.md).
- Sleep (`sleep.rs`): in light sleep all stands still but the small part that stays on, and goes on as if nothing had been; from deep sleep the program begins anew with what was kept. Its clock, levels of pins, the first eight pins (EXT1) and the serial port wake it. The time asleep is counted apart (`Rest::slept`), so no other part has to know of it.
- Wi-Fi works, see [wifi](wifi.md). The radio (`parts/air.rs`) sends and hears frames with their WPA2 protection, its calibration ends without a mistake (`radio.rs`), and the clocks of its networks wake it (`beat.rs`).

## How it works
- The processor runs ahead of the circuit and goes back if an input changed before. Memory is too big for copies, so `memory.rs` keeps a list of what was overwritten since a moment. Moments nest. `keep`, `go_back`, `forget`.
- The core stays outside the copies of the board: `World::keep` takes the processors out while it copies. Copying them made the board 14 times slower.
- Its pins 8 and 9 are looked at when the start program first asks, so that weak resistors have pulled by then. If GPIO9 is low, it waits for a download and the list says so (`Doing::Waits`).
- After a restart the board is told every pin again (`Stop::Pins`).
- A reset of a single part (its bit in the clock registers) gives its registers and wires their rest again (`renew`). Drivers count on that.
- Questions to registers of the radio that repeat are answered the other way round after six times (`Asked`), as they wait for something that always comes. That is a trick and not the radio.
- Values: thresholds 0.54 and 0.46 of the supply, pins 17 Ω, weak resistors 45 kΩ, off below about 2.5 V. From the data sheet, partly typical values.

## Traps
- The size of a page of the flash (16, 32 or 64 KB) is in the description of the program. With the wrong one the bootloader refuses it.
- Function 0 of pins 0 to 3 and 8 to 15 is the pin itself, as function 1. For the others it is something else.
- FreeRTOS waits with `wfi` between ticks, so waiting is no sleep.
- What the flash is told stands in its address register as it is, whatever length the address has: bits beyond 24 are its mode.
- What is burnt in writes to address 0 before light sleep, and real chips let that pass although the memory there is closed (`is_let_go`).

## How it is checked
- Programs built with ESP-IDF 5.4.1, not in the repository: AES, SHA and curve results against their published values, SPI, RMT and UART joined to themselves, PWM that fades, pulses counted, a converter row by DMA.
- Tasmota 16.1.0 for the ESP32-C6, as it is downloaded: starts, mounts its files, and opens its set-up. After that it polls all the time and is slower than real. Why isn't known.
- A board with an ESP32-C6-MINI-1, an SHT31, an SSD1306, four WS2812B, a lamp, a knob and a button: the program shows 25.0 °C, 45 % and the voltage of the knob. It runs at 1.2 times real time (example `pace` of `ecad-bench`).
- `crates/mcu/tests/esp32.rs`, with a program of 100 bytes: starts from the flash, waves right to 2 µs, going back in nested steps changes nothing. Another one sleeps lightly for 20 ms and deeply for 50 ms, right to 20 µs. `crates/bench/tests/live.rs`: the same on a board, with its button.
- Cycles of the core are not measured on a chip. Loops that wait by the clock are right, code from the flash can be some percent off.

## Known gaps
- Bluetooth, 802.15.4; I2S, CAN, PARLIO, sleep in step with the router, the small processor, SPI and I²C as the one that is asked, sigma-delta, glitch filters, events between parts, HMAC and signatures.
- The current that the chip draws doesn't follow its work yet.
- Boards that carry a ready module (DevKit, XIAO).

## Next
Large programs by others (Doom). Then Bluetooth and the gaps, then the C3, H2, S3 and the first ESP32.
