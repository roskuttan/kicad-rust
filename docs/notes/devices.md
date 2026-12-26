# Displays, sensors, memories and clocks

Goal: chips at I²C and SPI answer the program of a board as the real ones do, so that a program runs unchanged, with the same libraries. See [processors](processors.md) and [board-simulation](board-simulation.md).

## State
- Crate `ecad-chips`, which knows nothing of circuits: a chip gets the levels at its pins and the time, and says how it changes its own. `find(name)` gives a `Model` (names, pins, voltages, what is missing), `Model::make` an `Act`.
- `air.rs` BME280, BMP280, LM75 and its like, MCP9808, SHT3x, SHT2x and HTU21 and Si7021, AHT10 to AHT25, DHT20, BH1750. `motion.rs` MPU-6050 and 6500. `clock.rs` DS3231, DS3232, DS1307, DS1338, PCF8563. `memory.rs` 24Cxx, 25Q flash. `port.rs` PCF8574, PCA95xx, TCA64xx, MCP23017 and MCP23S17 and the small ones. `screen.rs` SSD1306, SH1106 and their like, by I²C or SPI.
- `wire.rs` is the I²C side, `bus.rs` the SPI side, `slave.rs` what registers with a pointer have in common.
- `crates/bench/src/live/build.rs` finds them on the board (`fn device`): pins by name, else by the net (`SDA`, `SCL`) for small boards on a row of pins, else by number. `Live::feels()` and `.feel(which, value)`, `.screens()`, `.clashes()`.
- Command: `ecad live BOARD set U3.temperature=30`, displays are drawn in the terminal. Window: `crates/app/src/live/glass.rs` draws a display on its part, turned as it is mounted, and larger in the list; a slider for each thing that is felt.

## Principles
- From the data sheet, bit by bit: times of conversion, noise, compensation of the BME280 with its own numbers, flags that are cleared by reading, addresses by the pins. Small mistakes of each chip are there too (the MPU-6050 is some hundredths of a g off).
- What programs forget doesn't work here either: a display without its charge pump stays dark, a sensor without its start gives zeros, a flash without write enable writes nothing, an EEPROM doesn't answer while it writes.
- What is missing is told: `Model::lacks` always, `Act::misses` once a program uses it.
- All sensors feel the same air: one slider moves all that have the same name, and a click on it shows each by itself.
- Two chips that answer to the same address on a bus are told as a mistake.
- A small board (a single row of holes) with I²C brings 10 kΩ from both lines to its supply.
- A new chip: a `Model` in its file, a test with `slave::tests::Line`, its current in `crates/bench/src/chips.txt` (a test asks for it).

## How it is checked
- `cargo test -p ecad-chips`; `crates/bench/tests/live.rs` with a program of 138 bytes that reads an LM75 and fills a display.
- Unchanged Arduino libraries, not in the repository. On an STM32F103: Adafruit SSD1306, BME280, MPU6050, MCP23X17, RTClib, an EEPROM and a W25Q32 by hand. On an ATmega328P: U8g2 by SPI, RTClib with a DS1307 and its battery, AHTX0, PCF8574. All read what was set, within the noise of the chip, and draw the right picture.
- That found three mistakes in our I²C of the STM32: the flag for the address went too early, reads of two bytes, data that fell together with the clock.
- Speed (example `pace` of `ecad-bench`, without probes): the STM32 board, which speaks at 400 kHz all the time, 3.5 times real time, the ATmega328P board 7 times. Both keep real time in the window, also with software drawing on 4 cores.

## Known gaps
- Current of a display doesn't follow its lit dots. Clock stretching of the SHT3x is answered at once. Flash commands with two or four lines. The motion processor of the MPU-6050. SPI of BME280 modules on a row of pins without names.
- A net between chips and processor that has more on it than resistors and capacitors (LED, level shifter with a transistor) is simulated with the whole circuit at each edge, which is slow.
- A module on a row of pins shows its picture only in the list, as nobody knows to which side it hangs.

## Next
ADS1115, INA219 and MCP4725 (with voltages of the circuit), HD44780, MAX7219, WS2812, DS18B20, DHT22, colour displays (ILI9341, ST7735, ST7789), PCA9685, motor drivers, ULN2003, line drivers, level shifters. Address clashes in the checks of the schematic.
