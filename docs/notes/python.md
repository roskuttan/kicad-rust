# Programs in Python on a simulated board

Goal: a beginner saves `main.py` beside the board, and the board runs it. See [esp32](esp32.md) for the chip.

## State
- `Program::open` in `crates/bench/src/live/python.rs` opens any program. For a `.py` it takes the MicroPython that lies near it, or else the official build that was loaded from micropython.org (`crates/library/src/python.rs`: one build with its checksum, kept in `~/.local/share/ecad/python`). It isn't part of our program.
- `Live::begin` starts it and puts the files on it as `mpremote` does with a real board: over the serial port, with the raw prompt (Ctrl+A), 256 bytes at a time. Then it begins anew and runs `main.py`. What is said meanwhile is not shown.
- Taken along: `boot.py`, what the program imports from beside it or from `lib/`, what those import, and data files that it names in quotes. Any other name of the program becomes `main.py`.
- A `main.py` near a board is found by itself if it uses `machine`; any change of a `.py` file beside it starts it again.
- Command: `ecad live BOARD --program main.py`, loads MicroPython if need be and says from where. `say "\x03"` sends Ctrl+C.
- Window: button "Load MicroPython", also without a program. What is typed ends with the key that Python expects, Ctrl+C stops the program and Ctrl+D starts it again.

## How it is checked
MicroPython 1.29.0 for the ESP32-C6, unchanged, on a board with an SHT31, an SSD1306, four WS2812B, a lamp, a knob and a button:
- Files, NVS, native and viper code, SHA-256 and AES against published values, timers, threads, asyncio, RTC, SPI, UART, I²C, converter, PWM, interrupts of pins, light and deep sleep with clock and pin.
- Wi-Fi: scan, join, time from the internet, pages with http and https, `mip.install`, a web server that a browser on the computer reaches (33 ms for each page).
- It runs at about twice real time with the display drawn 12 times a second.

## Traps
- `Stream.close()` of its asyncio does nothing, only `wait_closed()` ends the connection. Pages without it load for ever, on real chips too.
- Text that is still on its way when deep sleep begins is lost, as on real chips.
- Times of Python code follow the core, whose cycles aren't measured on a chip.

## Next
CircuitPython, and MicroPython for other chips once they run: add a line to `ALL`.
