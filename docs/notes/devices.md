# Displays, sensors, converters, memories and clocks

Goal: chips at I²C, SPI and wires of their own answer the program of a board as the real ones do, so that a program runs unchanged, with the same libraries. See [processors](processors.md), [board-simulation](board-simulation.md) and, for drivers, amplifiers and analog sensors, [chips-by-pins](chips-by-pins.md).

## State
- Crate `ecad-chips`, which knows nothing of circuits: a chip gets the levels at its pins and the time, and says how it changes its own. `find(name)` gives a `Model` (names, pins, voltages, what is missing), `Model::make` an `Act`.
- `air.rs` BME280, BMP280, LM75 and its like, MCP9808, SHT3x, SHT2x and HTU21 and Si7021, AHT10 to AHT25, DHT20, BH1750. `motion.rs` MPU-6050 and 6500. `clock.rs` DS3231, DS3232, DS1307, DS1338, PCF8563. `memory.rs` 24Cxx, 25Q flash. `port.rs` PCF8574, PCA95xx, TCA64xx, MCP23017 and MCP23S17 and the small ones. `screen.rs` SSD1306, SH1106 and their like, by I²C or SPI. `letters.rs` HD44780 with its 4 or 8 wires or behind an I²C board. `colour.rs` ILI9341, ILI9488, ST7789, ST7735, ST7796, GC9A01. `lamp.rs` WS2812 and its like, MAX7219. `one.rs` DS18B20, DHT11, DHT22. `convert.rs` ADS1115 family, INA219 to INA231, MCP3008 family, MCP4725. `waves.rs` PCA9685.
- `wire.rs` is the I²C side, `bus.rs` the SPI side, `slave.rs` what registers with a pointer have in common.
- `crates/bench/src/live/build.rs` finds them on the board (`fn device`): pins by name, else by the net (`SDA`, `SCL`) for small boards on a row of pins, else by number. `Live::feels()` and `.feel(which, value)`, `.screens()`, `.clashes()`.
- Voltages: a chip with `asks()` gets the volts at its pins (`hears`) when it is `due`. A pin in `Model::sets` is a source behind a resistor in the circuit (`Giver`), and a chip with `loads` tells its current (`amps`, `Load`). The circuit is told only of changes above 2 % and 0.2 mA, 0.2 ms late, so that a picture sent to a display doesn't stop it at each byte.
- `Act::light` is the colour of a lamp with a chip, `Act::warns` what a person has to put right (contrast set wrong, bytes that came while it was busy). `glow.rs` is a backlight dimmed by a wave.
- `Screen::top` is the edge where the program has the top of its picture. On the board the picture stands as it is mounted, in the list and the terminal it is turned upright.
- Command: `ecad live BOARD set U3.temperature=30`, displays are drawn in the terminal. Window: `crates/app/src/live/glass.rs` draws a display on its part, turned as it is mounted, and larger in the list; a slider for each thing that is felt.

## Principles
- From the data sheet, bit by bit: times of conversion, noise, compensation of the BME280 with its own numbers, flags that are cleared by reading, addresses by the pins. Small mistakes of each chip are there too (the MPU-6050 is some hundredths of a g off).
- What programs forget doesn't work here either: a display without its charge pump stays dark, a sensor without its start gives zeros, a flash without write enable writes nothing, an EEPROM doesn't answer while it writes.
- What is missing is told: `Model::lacks` always, `Act::misses` once a program uses it.
- All sensors feel the same air: one slider moves all that have the same name, and a click on it shows each by itself.
- Two chips that answer to the same address on a bus are told as a mistake.
- A small board (a single row of holes) with I²C brings 10 kΩ from both lines to its supply.
- If several models share the longest name, the first whose pins are found on the board is taken (`all_of`), so a bare HD44780 comes before the one behind an I²C board.
- A knob at the contrast pin of a display starts well set, or most displays would show nothing. Turned too far, the display shows nothing or dark boxes, and says why.
- A new chip: a `Model` in its file, a test with `slave::tests::Line`, its current in `crates/bench/src/chips.txt` (a test asks for it).

## How it is checked
- `cargo test -p ecad-chips`; `crates/bench/tests/live.rs` with a program of 138 bytes that reads an LM75 and fills a display, and one of 488 that measures a knob with an ADS1115, sets the same voltage with an MCP4725 and lights two WS2812.
- Unchanged Arduino libraries, not in the repository. On an STM32F103: Adafruit SSD1306, BME280, MPU6050, MCP23X17, RTClib, an EEPROM and a W25Q32 by hand. On an ATmega328P: U8g2 by SPI, RTClib with a DS1307 and its battery, AHTX0, PCF8574. All read what was set, within the noise of the chip, and draw the right picture. On an ATmega328P as well: LiquidCrystal, Adafruit NeoPixel, OneWire with DallasTemperature, DHT, ADS1X15, INA219, MCP4725 and PWM Servo Driver, LedControl, all on one board. The voltage output gives 1.2187 V for 1.218, the INA219 reads 73.3 mA for eight lamps that take 73.4 by the data sheet. On an STM32F103: Adafruit ILI9341 and MCP3008, LiquidCrystal_I2C.
- That found three mistakes in our I²C of the STM32: the flag for the address went too early, reads of two bytes, data that fell together with the clock.
- Speed (example `pace` of `ecad-bench`, without probes): the STM32 board, which speaks at 400 kHz all the time, 3.5 times real time, the ATmega328P board 7 times. Both keep real time in the window, also with software drawing on 4 cores. The board with nine kinds of chips 2.8 times. A program that draws on an ILI9341 without a pause only 0.7 times, and 0.4 in the window with software drawing: each bit is an edge.

## Known gaps
- The eight times eight dots of a MAX7219 are shown as a picture, not at its lamps, and seven-segment digits not as digits. Colour displays: only by SPI with a D/C wire, no touch. Parasitic power of the DS18B20. A servo shows its pulses but doesn't turn. 3.3 V at the input of a WS2812 with 5 V is only told by not working. Clock stretching of the SHT3x is answered at once. Flash commands with two or four lines. The motion processor of the MPU-6050. SPI of BME280 modules on a row of pins without names.
- A net between chips and processor that has more on it than resistors and capacitors (LED, level shifter with a transistor) is simulated with the whole circuit at each edge, which is slow.
- A module on a row of pins shows its picture only in the list, as nobody knows to which side it hangs.

## Next
Seven-segment digits, servos that turn, LIS3DH, APA102, SSD1351. Whole bytes at once at SPI for large displays, which would make them several times faster. Address clashes in the checks of the schematic.
