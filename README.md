<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/logo/falkonda-logo-on-dark.svg">
  <img src="docs/logo/falkonda-logo-on-light.svg" alt="Falkonda" height="56">
</picture>

# Falkonda

Circuit boards from the schematic to the factory, in Rust. It began as a native port of KiCad, reads
and writes KiCad's own files, and every part is checked against the real KiCad. The command is called
`ecad`, and the crates `ecad-*`.

Falkonda is a project of its own. It is not connected with the KiCad project, nor endorsed by it.

| Crate | What it does |
| --- | --- |
| `sexpr` | Reads and writes KiCad files without losing anything |
| `geom` | Points, arcs and outlines in whole nanometres |
| `board` | The board data model |
| `edit` | Undo and other things that all editors share |
| `schematic` | Schematic pages and their editing, the sheet hierarchy, and nets under KiCad's names |
| `rules` | Net classes and design rules, and what they mean for actual items |
| `text` | KiCad's stroke font |
| `scene`, `render` | Turns boards and schematic pages into shapes and draws them with the GPU |
| `app` | The desktop window: look around boards and schematics, search them, change and save them, lay tracks, and go from one to the other |
| `poly` | Joins, cuts and grows polygons, with the same points as KiCad |
| `shape` | The outlines of everything on a board, the distances between them, the board's edge and courtyards |
| `compute` | How much of the computer heavy work may use |
| `connect` | What touches what, the nets that copper takes from pads and zones, and connections that are still missing |
| `fill` | Pours the copper of zones, with the same points as KiCad |
| `teardrop` | Copper that widens the ends of tracks towards pads, vias and wider tracks, in the same places and shapes as KiCad |
| `drc` | Finds what breaks the design rules of a board, with KiCad's words and numbers |
| `isolation` | Finds what carries the mains and which parts isolate, how far apart that has to be by IEC 60664-1, keeps new boards to it, and says where a board has less |
| `route` | Lays and drags tracks, vias and differential pairs that go around others or push them aside, like KiCad's router; moved parts take their tracks along, and all pads of a chip are led out at once |
| `tune` | Makes tracks of a whole board as long as its rules and its fast pairs need, with calm shapes where there is room |
| `autoroute` | Routes whole boards by itself: plans all nets at once, settles their fights, pulls the tracks tight, and says what could not be connected and where |
| `roles` | What the parts and nets of a board are for, and which parts belong together |
| `congest` | A quick estimate of how well the parts can be connected where they stand, for placement |
| `arrange` | Finds good places for the parts: searches many layouts at once and gives the best few, with a reason for each part. New boards get an outline, connectors at its edge and holes in its corners. Circuits that repeat are laid out alike, also without a repeated sheet, radio parts go under their metal shield, and knobs and connectors stand in rows. The names of the parts go where they can be read. Can route the best few to see which one really is the best |
| `outline` | The shape of a board: rectangle, round corners, circle, ring or L with typed sizes, found again on any board, or an outline with holes from a DXF drawing of the case |
| `mend` | Repairs mistakes on a board: works each repair out on a copy, checks everything again, and only offers what works. In the list of mistakes and as `ecad repair` |
| `guide` | What a design still needs and why: open points as tips, short [lessons](crates/guide/lessons/en), and courses that build a real board |
| `fab` | Files for making the board: Gerbers, drill files and part positions |
| `solid` | Reads the 3D models of parts, STEP and VRML, as triangles with colours |
| `script` | Scripts that read and change boards and schematics, in [PartScript](https://github.com/roskuttan/PartScript). The guides for [boards](crates/script/GUIDE.md) and [schematics](crates/script/SHEET_GUIDE.md) are also for language models. In the app, F9 opens a panel to write and run them |
| `casing` | True bodies of parts, drawn from the dimensions in their data sheets |
| `datasheet` | Reads pins and package sizes out of data sheets (PDF), each in two ways, and makes the part |
| `space` | The board as a body in space, and where the models of its parts stand |
| `render3d` | Draws the board in 3D on the graphics card, with shadows; says what the pointer meets |
| `blocks` | Turns parts of a schematic into a block with pins, uses blocks again, and keeps them for other projects in KiCad's own form. Has ready blocks with calculated values: a USB-C input and supplies |
| `library` | All symbols and footprints of the KiCad libraries in one small file inside the program, a search that understands order numbers and typing mistakes, and the libraries of a project |
| `package` | Footprints from the dimensions of a package and symbols from a pasted table of pins, as datasheets give them |
| `parts` | The parts of the user: takes over downloaded zips and KiCad files, new and old, and keeps symbol, footprint and 3D model together |
| `spice` | SPICE netlists and model libraries, read as ngspice reads them |
| `simulate` | the circuit of a schematic with the models of its parts: as a SPICE netlist, or simulated, with signals such as `P(U1)` and measurements |
| `bench` | Powers up a whole board in simulation, without setup: voltages, currents, losses and warmth, and what gets lost in the copper. Parts get models by their values and names, and it tells which are guesses and what is left out. Then it plugs the board in: how high the supply jumps, in which order all come up, and how far they fall when all chips take their most at once. In the app, F10 draws the warmth on the board and each supply over time. It can also run on and on while buttons are pressed, knobs turned and pins switched, with lights, logic chips, timers, amplifiers, relays, drivers of motors and lines, motors, steppers, fans and servos that turn, optocouplers and analog sensors at work, and with an ATmega328P, STM32F103 or ESP32-C6 that runs its real program, in Python too on the last one, and speaks to the displays and sensors: in the app with F11, where LEDs glow on the board, its buttons and knobs are used where they are, and a click on a track shows its voltage over time |
| `copper` | How currents spread over the real copper of a net, through tracks, vias and areas, and what they lose |
| `heat` | How warm each place of a board and each part gets, with all copper layers, vias and the air around it, and a picture of it |
| `sim` | Circuit simulation: the state at rest, sweeps, small signals and behaviour over time |
| `chips` | What chips around a processor do, from their data sheets: displays (dots, letters and colour), lamps with a chip, sensors, memories, clocks, converters, meters, port expanders |
| `air` | What a simulated board reaches by Wi-Fi: a router that every program finds, addresses, names, time, a way out if it is allowed, a phone that joins the network of a board |
| `mcu` | Processors that run their real program cycle by cycle: the ATmega328P and its smaller relatives, the STM32F103, and the ESP32-C6 |
| `advice` | Tips about signals, power and noise, for a board and for a track that is being drawn, the right widths, and why each part, track and via is as it is |
| `intent` | What each net carries, and what that asks of its tracks: impedance, speed, current |
| `stackup` | Which copper layers a board needs, why, what each is for, and how makers build them |
| `classes` | Finds the fast signals of a board, works out width and gap of their tracks on each layer and which are equally long, and writes net classes, tuning profiles and rules |
| `signal` | Impedance, delay, crosstalk, current and voltage drop of copper, with a field solver |
| `wave` | Lines, holes and parts as a network at each frequency: scattering (Touchstone files too), loss, crosstalk between lines, and the eye at the end |
| `fields` | Electromagnetic fields in space, followed through time, for antennas |
| `antenna` | Antennas made of the copper of a board, and what a network analyzer would see of them |
| `vna` | A network analyzer for boards that are not built yet, and the small parts that match an antenna or tune an NFC coil. In the app with F12: click an antenna or two pads |
| `noise` | What a board sends out by accident: which signal or regulator, by which cable, and how that stands to the FCC and CE limits. An estimate, never a pass |
| `channel` | Fast signals of a finished board as such networks: what each receiver sees, whether that is enough, why, and what would make it better |
| `import` | What designs of other programs become: one model, one writer and a report of what differs, for all formats |
| `altium` | Reads designs of Altium Designer: boards, schematics and whole projects |
| `eagle` | Reads designs and libraries of Eagle, today's XML and the old binary files |
| `easyeda` | Reads designs and libraries of EasyEDA, Standard and Pro |
| `cadence` | Reads boards and footprints of Allegro and OrCAD's board program, from version 16 on, and schematics and symbols of OrCAD Capture |
| `pads` | Reads boards of PADS from its text files |
| `formats` | Knows the files of other programs and turns them into projects |
| `migrate` | Brings over whole folders of other programs: every design becomes a project, every library one of the user's own |
| `cli` | The `ecad` command |
| `compare` | Compares our drawings, nets, design rules, connections, copper, teardrops and what the design check finds with those of the real KiCad |

```sh
cargo run --release -p ecad-app -- project.kicad_pro
cargo run --release -p ecad-cli -- draw board.kicad_pcb board.png
cargo run --release -p ecad-cli -- draw project.kicad_sch page.png
cargo run --release -p ecad-cli -- import design.PrjPcb
cargo run --release -p ecad-cli -- import path/to/old/work   # all designs and libraries in it
cargo run --release -p ecad-cli -- netlist project.kicad_sch
cargo run --release -p ecad-cli -- simulate project.kicad_sch --run ".tran 1u 10m" --measure "RMS V(/out)"
cargo run --release -p ecad-cli -- simulate board.kicad_pcb --picture warm.png
cargo run --release -p ecad-cli -- simulate board.kicad_pcb --table supplies.csv   # when it is plugged in
cargo run --release -p ecad-cli -- live board.kicad_pcb press SW1 wait 0.1   # what it does on the table
cargo run --release -p ecad-cli -- layers project.kicad_sch   # which layers its board needs, and why
cargo run --release -p ecad-cli -- signals board.kicad_pcb   # widths and lengths of fast signals, and why
cargo run --release -p ecad-cli -- edge board.kicad_pcb  # how clocks and other logic arrive, and which resistor calms them
cargo run --release -p ecad-cli -- eye board.kicad_pcb   # what receivers see of fast signals, and what would help
cargo run --release -p ecad-cli -- vna board.kicad_pcb   # what a network analyzer would see of the antennas, and what matches them
cargo run --release -p ecad-cli -- noise board.kicad_pcb # which signals a test house would hear, and what makes them quieter
cargo run --release -p ecad-cli -- roles board.kicad_pcb
cargo run --release -p ecad-cli -- arrange board.kicad_pcb -o placed.kicad_pcb
cargo run --release -p ecad-cli -- arrange board.kicad_pcb --route -o routed.kicad_pcb
cargo run --release -p ecad-cli -- parts get TPS54331DR   # you save its datasheet, the part is made from it
cargo run --release -p ecad-cli -- layouts project.kicad_sch   # finished boards to choose from: smallest, cheapest, coolest
cargo run --release -p ecad-cli -- fix project.kicad_sch J1 left edge 12   # where you want a part; the rest goes around it
cargo run --release -p ecad-cli -- heights project.kicad_pcb front 5     # how tall parts may be, and how tall they are
cargo run --release -p ecad-cli -- route board.kicad_pcb -o routed.kicad_pcb
cargo run --release -p ecad-cli -- fanout board.kicad_pcb U1   # leads all pads of a chip out, and says why if one can't be
cargo run --release -p ecad-cli -- tune board.kicad_pcb -o tuned.kicad_pcb
cargo run --release -p ecad-cli -- fill board.kicad_pcb
cargo run --release -p ecad-cli -- drc board.kicad_pcb
cargo run --release -p ecad-cli -- names board.kicad_pcb --fix   # printed names and marks that mislead
cargo run --release -p ecad-cli -- new work/blink   # an empty project; the skill in .claude/skills/ecad says how to go on
cargo run --release -p ecad-cli -- script board.kicad_pcb place-leds.kern
cargo run --release -p ecad-cli -- script main.kicad_sch add-sensor.kern
cargo run --release -p ecad-cli -- serve board.kicad_pcb   # for a language model (MCP), also main.kicad_sch
cargo run -p xtask -- linux-download   # one file for people without Rust: it puts itself into the app menu
cargo run --release -p ecad-compare -- --nets path/to/projects
cargo run --release -p ecad-compare -- --spice path/to/projects
cargo run --release -p ecad-compare -- --rules path/to/boards
cargo run --release -p ecad-compare -- --fills path/to/boards
cargo run --release -p ecad-compare -- --drc path/to/boards
cargo run --release -p ecad-sim --example against_ngspice -- circuit.cir
```

Licensed under the GNU GPL, version 3 or later, like KiCad. The part libraries inside, and
their [3D models](crates/models/data/README.md), are by the KiCad library team, under
[CC-BY-SA 4.0 with an exception for designs](crates/library/data/README.md).
