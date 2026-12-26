---
name: ecad
description: Make, change, check and simulate circuit boards without a window, using the `ecad` command and its scripts. Use for any request to design a PCB or schematic, or to place, route, review or simulate a KiCad project.
---

# Boards without a window

`ecad` works on KiCad files (`.kicad_sch`, `.kicad_pcb`), so everything also opens in KiCad. It has all
symbols and footprints of KiCad inside. `ecad help` lists every command and option; where it differs
from this page, it is right.

**Get it:** `command -v ecad`. If it is missing, build it with Rust (about 10 minutes):

```sh
export CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
cargo install --git https://github.com/roskuttan/kicad-rust ecad-cli
```

In a clone of that repository: `cargo build --release -p ecad-cli`, then `target/release/ecad`.
If `ecad help` has no `new`, it is too old.

## Rules

- **Mains: no board with 230 V or 110 V on it is to be built from this.** Automatic layouts do not keep the
  gaps that this needs yet. Say so before you begin, and again when you hand it over.
- Never call a board safe, certified, or sure to pass an EMC test. A clean check is not a tested board.
- Report what the checks say, also what is bad, and which values you guessed. `ecad simulate` says which
  models are guesses.
- Don't hide findings with `--anyway`, `drc --accept` or `drc --hide` unless the person wants that.
- Work on a copy, or commit first, if the board is somebody's own. `-o` writes boards to another file;
  schematics are changed in place.
- Look at pictures (`ecad draw`) after the schematic, after placing and after routing. Numbers miss what
  eyes see.

## 1. Schematic

```sh
ecad new work/blink                      # work/blink/blink.kicad_sch, .kicad_pcb and .kicad_pro
ecad script --guide --sheets             # read this once before writing scripts for schematics
ecad parts find NE555                    # names of symbols
ecad parts find --footprints SOIC-8      # names of footprints
ecad script work/blink/blink.kicad_sch blink.kern
```

A script that works; a mistake in one changes nothing and tells how to repair it:

```kern
# Blinker with a 555
R="Resistor_SMD:R_0603_1608Metric"
C="Capacitor_SMD:C_0603_1608Metric"
u=add("Timer:NE555D","U?",110,85,footprint="Package_SO:SOIC-8_3.9x4.9mm_P1.27mm")
j=add("Connector_Generic:Conn_01x02","J?",40,85,mirror=True,value="5V",footprint="Connector_PinHeader_2.54mm:PinHeader_1x02_P2.54mm_Vertical")
power("+5V",u.pin("VCC"),u.pin("RST"))
power("GND",u.pin("GND"))
a=add("Device:R","R?",70,120,value="10k",footprint=R)
b=add("Device:R","R?",70,100,value="68k",footprint=R)
c=add("Device:C","C?",70,60,value="10uF",footprint="Capacitor_SMD:C_0805_2012Metric")
power("+5V",a.pin(1))
label("DIS",a.pin(2),b.pin(1),u.pin("DISCH"))
label("RAMP",b.pin(2),c.pin(1),u.pin("THRES"),u.pin("TRIG"))
d=add("Device:C","C?",150,60,value="10nF",footprint=C)
label("CTRL",u.pin("CONT"),d.pin(1))
e=add("Device:C","C?",52,70,value="100nF",footprint=C)
power("+5V",e.pin(1))
wire(j.pin(1),e.pin(1))
wire(j.pin(2),e.pin(2))
power("PWR_FLAG",j.pin(1),j.pin(2))
r=add("Device:R","R?",170,100,value="330",footprint=R)
l=add("Device:LED","D?",170,80,rot=90,value="GREEN",footprint="LED_SMD:LED_0603_1608Metric")
label("OUT",u.pin("OUT"),r.pin(1))
wire(r.pin(2),l.pin("A"))
power("GND",c.pin(2),d.pin(2),e.pin(2),l.pin("K"))
unconnected()
overlaps()
```

- Pin names differ between symbols. A part alone in a line prints its pins, and `--try` saves nothing:
  `printf 'u=add("Timer:NE555D","U?",50,50)\nu' | ecad script FILE.kicad_sch - --try`
- Every part needs a footprint, or it doesn't get onto the board. Many chips bring their own: read `u.footprint`.
- A supply that comes in by a connector needs a `PWR_FLAG` on it and on GND, as above. Behind a switch or a
  fuse it is another net: the flag goes there, where the chips are. Pins left open need `nc(pin)`.
- Ready circuits with calculated values: `ecad block FILE.kicad_sch ready usb-c`, `... ready supply --in 5 --out 3.3 --current 0.5`.
  Each gets a sheet of its own. Join the pins of its box in a script: `box=sheets()[1]`, `box.pins` lists them, `power("+5V",box.pins[0])`.
  A script can't move that box: read where it is (`box`) and draw around it.
- Screw holes are parts too: `add("Mechanical:MountingHole","H?",x,y,footprint="MountingHole:MountingHole_3.2mm_M3")`,
  then `ecad fix X.kicad_sch H1 at 3.5 3.5` and so on for the others.
- A part that no library has: `ecad parts read SHEET.pdf` makes it from its data sheet. Compare pins and sizes
  with the PDF yourself.

Go on only when `erc` and `mistakes` are clean. `around` counts what is usual: take what fits, and say why
you leave the rest (it may want feedback on a comparator).

```sh
ecad erc FILE.kicad_sch        # electrical mistakes
ecad mistakes FILE.kicad_sch   # swapped lines, missing pull-ups, wrong levels
ecad around FILE.kicad_sch     # what chips still need, such as capacitors; --add draws it
ecad tidy FILE.kicad_sch       # moves wires and texts off each other
ecad draw FILE.kicad_sch schematic.png
```

## 2. Board, one step at a time

Placing moves only parts, routing lays only tracks. Look at the result in between.

```sh
ecad update X.kicad_sch X.kicad_pcb --write     # brings the parts onto the board
ecad arrange X.kicad_pcb -o X.kicad_pcb --why   # places them; a new board gets its size, layers and ground
ecad draw X.kicad_pcb placed.png
ecad route X.kicad_pcb -o X.kicad_pcb           # lays the tracks and pours the copper
ecad draw X.kicad_pcb front.png; ecad draw X.kicad_pcb back.png --back
```

What the person wants goes in **before** `arrange`:

- Shape: `ecad shape X.kicad_pcb "40x30 r3"`, also `circle 50` or a DXF drawing of the case.
- Parts at certain places: `ecad fix X.kicad_sch J1 left edge`, or `at X Y turned 0`, then `update` and `arrange`
  again. X Y are millimetres from the upper left corner of the board (of the square around a round one),
  **y down**, to the origin of the footprint, often pin 1. `top` is the back edge, `bottom` the front one. In scripts y goes up. On round boards an edge may
  end some millimetres inside: use `at` for what has to reach the rim, and look at the picture.
- `arrange` thinks of tracks, heat and noise only. Light, sound, the hand and the case are yours: keep a light
  sensor away from the lamp, and put knobs, switches and displays where people need them.
- Words to print go beside parts, not under their bodies, where nobody sees them later.
- Copper layers: `ecad layers X.kicad_sch` says what is best and why; `arrange --layers 4` decides it.

After a change of the schematic: `update --write`, then `arrange` and `route` again. `arrange` leaves
connectors on the board where they are, unless `--all`. To lay all tracks anew: `route --again`.
Single things by hand: `ecad track`, `ecad drag`, `ecad fanout X.kicad_pcb U1` (leads all pads of a chip out), or a script for boards (`ecad script --guide`).

**All in one go:** `ecad make X.kicad_sch` does all of this and writes the factory files, if nothing is
left to do. `ecad layouts X.kicad_sch` makes several finished boards: smallest, cheapest, coolest. Large
boards take minutes; `--seconds N` ends placing and routing earlier.

## 3. Check

```sh
ecad drc X.kicad_pcb           # design rules, and whether it matches the schematic
ecad names X.kicad_pcb         # printed names and pin 1 marks; --fix
ecad advice X.kicad_pcb        # signals, power, noise
ecad why X.kicad_pcb U1        # why a part, net or track is as it is
```

`ecad repair X.kicad_pcb` mends what tracks and vias can mend. Before `route`, `drc` lists all connections as missing; that is normal. Connections still open: `route` again with
more room (a larger `shape`, or more layers). Fast signals (USB, Ethernet, memory): `ecad signals X.kicad_pcb`
and `ecad eye X.kicad_pcb`; clocks and other logic that ring: `ecad edge X.kicad_pcb`. Antennas: `ecad vna X.kicad_pcb`.
Noise against FCC and CE limits: `ecad noise X.kicad_pcb` (an estimate; never call it a pass).

Ground on both sides hangs together only where a part or a via joins it. If the picture shows few such
places, add vias with a script for boards, `via([x,y],net="GND")`, then `ecad fill` and `drc`.

Run `drc` after every script that adds or moves something: scripts don't check gaps. `ecad names` doesn't see a name
that lies on somebody else's pads, `drc` does (`silk_over_copper`): move it with a script, `part("D2").labels` lists the texts.

If a KiCad is there, ask it too: `kicad-cli pcb drc --severity-error X.kicad_pcb`.

## 4. Simulate

```sh
ecad simulate X.kicad_pcb --picture warm.png       # voltages, currents, heat, what happens when it is plugged in
ecad live X.kicad_pcb press SW1 wait 0.5           # runs the board: buttons, knobs, lights, chips
ecad live X.kicad_pcb --watch OUT --table out.csv wait 3
```

`live` shows the lights at the **last** moment only, so for something that blinks look at the table. An
ATmega328P, STM32F103 or ESP32-C6 runs its real program: `--program FILE.hex` (or
`.elf`, `.bin`; on an ESP32-C6 also `.py`, for which MicroPython is loaded once from its site).

Wi-Fi of an ESP32-C6 works without setup: a simulated router takes the name and password that the program has.
`ecad live X.kicad_pcb serve 60` lets the board run for a minute and prints where its web page is. `join serve 60`
does so for a program that opens a network of its own. The program reaches the internet only with `--internet`:
ask the user first.

`simulate` warns if a supply jumps higher at plugging in than a chip on it is made for, and names chips of which it
doesn't know that: look those up. The ready USB block takes the jump away. Elsewhere about 0.5 to 2 ohms between
plug and supply, or a larger capacitor with some resistance of its own, calm it. Then simulate again.

Read what `simulate` left out or guessed. Buzzers and pins that reach only such parts are not simulated. A light or heat dependent resistor has no value to read, so its
circuit looks wrong: give it one on a copy, for light and for dark, and compare.

```sh
echo 'part("R1").value("1M")' | ecad script X.kicad_pcb - -o dark.kicad_pcb
ecad live dark.kicad_pcb wait 1
```

Currents of chips are typical guesses, and batteries give as much as is asked. Work out how long a battery
lasts from the data sheets.

## 5. Factory files

`ecad fab X.kicad_pcb fabrication` writes Gerbers, drill files, positions and the parts list. It writes them
also if something is unfinished: then it says `Not finished` and ends with an error. Don't hand those over
as done. It also names parts without an order number: set them in the schematic with
`part("U1").set("MPN","...")`, then `update --write`. Only numbers that you know, never made up ones; name the rest.

## Hand over

The folder with the project, a picture of both sides, and in a few lines: size and layers, what the checks
found, what the simulation says, what was guessed, and what a person has to check before ordering: pins and
footprints against the data sheets, and the connectors.
