# Board simulation

Goal: any normal board gives a useful result without setup, and later with everything that happens to it in the real world, radio noise included. The simulator below it: [simulation](simulation.md).

## State
- Crate `ecad-bench`: the state at rest of a whole board, from the board file alone (so also for imported boards). Voltages and currents of all supplies, where they come from, losses and warmth of each part, and what to look at.
- Crate `ecad-copper`: how currents spread over the real copper of a net, and what they lose. The state at rest uses it: each pad has its own voltage, and a regulator that gets too little because of thin tracks shows it.
- Crate `ecad-heat`: how warm each place of the board and the inside of each part gets, from the parts and from what the copper loses. Warm copper loses more, so copper and heat are solved in turn. It can draw a picture of both sides.
- Over time (`time.rs` in `ecad-bench`): the board is plugged in with a live cable, all supplies come up, and then all chips go from their normal current to their most at once for 1 ms. Tells how high a supply jumps, when it is up, how far it falls, and what comes in at first. The command shows it, and the window draws it.
- Noise on supplies (`noise.rs` in `ecad-bench`, `loops.rs` in `ecad-copper`): for each chip the impedance of its supply from 10 kHz to 100 MHz, and what steps of its current make of it; for each switching regulator the ripple at its input and output. The command shows a table and gives tips, and the window draws both (`crates/app/src/hum.rs`).
- The running board (`crates/bench/src/live/`): plugged in and going on for as long as one likes, while buttons are pressed (their contacts bounce), switches and jumpers thrown, knobs turned, cables pulled, and pins of chips with a program set high, low or blinking. Logic chips, 555 timers, comparators and relays do their work, amplifiers have their bandwidth, slew rate and limits. `bench.live(&rest, &most, story)` gives a `Live`: `.hands()` and `.set`, `.pins()` and `.tell`, `.lights()`, `.volts(net)`, `.watch(nets)` and `.seen()`, `.run(seconds)`. It owns all it needs and can go to another thread.
- Command for that: `ecad live BOARD press SW1 wait 0.1 set RV1=0.3 set U1.PB0=5Hz [--watch A,B] [--table FILE.csv] [--netlist]`.
- Command: `ecad simulate BOARD.kicad_pcb [--supply NET=VOLTS] [--load NET|PART=AMPS] [--around CELSIUS] [--wind M/S] [--picture FILE.png] [--table FILE.csv] [--all] [--netlist [--over-time]]`.
- Window: F10 on a board (`crates/app/src/power.rs`). The warmth is a picture under the board (`Part::Map` in `gpu.rs`), and the copper and print over it are plain, as the colours belong to the warmth. The list has what to look at, the warmest parts, where power comes from (a guessed voltage can be typed over), the supplies, air and wind, and what is guessed. A click on a supply draws it over time (`course.rs`): how it comes up, with the voltage that the weakest part on it is made for if that is near, and how it falls when all chips take their most; the pointer reads values. A note about such a moment (`Note::during`) opens with its plot. Below that: the impedance at the noisiest chip on that supply, or at the one that is selected, and two turns of the regulator with the most ripple. All plots are a `Plot` (`plot.rs`). It works in the background and follows each change of the board.
- `Report::of(board, design, &settings)` is all of it in one call, kept without the board. The window uses it. The command uses the same `Bench::run_all`, `.hot`, `.all_notes`.
- `Bench::new(&board, &roles, &intent, &settings)`, `.run(Work::Normal | Work::Most)` gives a `State`; `.supplies(&state)`, `.celsius(&state, part)`, `.charging()` (chargers at work, cells nearly empty), `.fades(&most)` (supplies that fail before the battery is empty), `.notes(&normal, &most, charging)`, `State::at_pads(&bench)` (the current of each pad, for the copper).
- `bench.run_in_copper(&mut bench.copper(), work)` gives the `State` with the drops at all pads, and `Losses`: for each net the parts, worst first, the power lost, and whether most is lost in tracks (which), vias or areas. `.copper_notes(&most, &losses)` says what to look at.
- `bench.run_warm(&mut copper, &Body::new(&board)?, work)` gives the same and the `Warmth`. `bench.warm(&body, &mut state, None)` only warms a state. After both, `.celsius(&state, part)` comes from the whole board and no longer from a rule of thumb. `Warmth::at`, `.cells`, `.warmest`, `.maps` (each side by itself, for the window) and `.picture` (both sides with a scale) are for drawing.

## Principles
- Each part has a model of one grade, always shown: by its value, common for its family, guessed, or left out with the reason.
- A processor is only a load. That is said, not hidden.
- A regulator is a voltage source with 1 mΩ and an averaged input current. Limited current sources do not converge, in ngspice neither.
- A supply that a chip turns on is taken as on, and `Bench::switched` says so. One that needs a hand or another board stays off.
- Boards without names of pins (files that scripts and other programs write) take them from the schematic beside them, then from the symbol of the built-in library whose name begins the value of the part (`ecad_bench::pins`, given to `Roles::with_pins`).
- What the resistors at a feedback pin set counts, not the name of the net. If they disagree by more than 8 %, it is a note.
- Copper: the current of a part is shared equally by its pads on a net (for supplies those with the same name). A net's voltage is that at the part where its current comes from; for ground that is the connector it goes back to. A net where this isn't known is left out, not guessed.
- If a board says nothing about its layers, inner copper is taken as 17.5 µm, half of the outer. Many makers do that, and it is the worse case.
- Heat: the board lies flat in still air, with nothing else on it that cools (no heat sink, no case), and all chips take their most without pause. This is the worse case, and the text says so.

- Over time everything starts from zero volts (`uic`), as a state at rest before the plug isn't always found. Amplifiers and comparators stay as they are at rest.
- Cables: 0.05 Ω and 1 µH, for USB 0.15 Ω and 0.6 µH, for batteries their own resistance and 0.2 µH. Solar cells, jumpers and connectors between boards have no live cable: their voltage rises within 1 ms.
- Ceramic capacitors lose value under voltage, by their size and value (`capacitor.rs`), but never more than to 5 %. Without that floor and without cable resistance, jumps of hundreds of volts came out.
- Regulators over time: soft start, limited current, and a loop that makes up for what is missing as fast as `limits.txt` says (a tenth of the switching speed where nothing is known). `EN` and `PG` pins put them in order. If a board never comes up because guessed pins wait for each other, `Waits` drops first the guessed chips, then the pins.
- Protection diodes only matter over time (`guard.rs`): surge kinds by the voltage in their name, others start at 7 V with 1.2 Ω.
- A jump is a mistake (`is_bad`) if a part on that supply is known for less (`limits.txt`). If all parts are known to take it, nothing is said. Else it is a hint from 1.6 times the voltage and 6.5 V on.

- Running board: the circuit is that over time (`time.rs`, `Made::Live`) with normal loads. Outputs of chips are resistors to the supply and to ground that are switched (`ports.rs`). A threshold that is crossed within a step makes the step end there, so edges are in the right place however long the steps are. Inputs have hysteresis, also a hair for plain ones, or a slow input would never settle.
- After each switched resistor the first step has 10 ps and its error isn't looked at, as nothing tells it (`sim/src/live.rs`). Shorter steps don't help there: a jump stays a jump. Then steps grow tenfold as long as they are far from the allowed error. One edge takes about 35 rounds.
- Every coil and cable has 100 Ω for each µH across it, or pulling a cable makes millions of volts.
- A pin that turns a regulator on (`Bench::wakers`) starts high, all others free. Set it low and the regulator goes off.

- Noise: a fast current comes back in the plane below, so each square of supply copper is a small coil (Wheeler's formula over the nearest plane). `Picture::loops` gives the coils between the places of parts, and each supply with its beads and filter coils becomes a small complex circuit, solved at 97 frequencies. A way to another supply (load switch, diode, resistor) ends at a quiet one.
- A chip changes its current by half of its most at once. That is a guess, so tips only start at 8 % of the supply and above 50 kHz (slower ones are in the story over time). Above 30 MHz nothing is told, as the capacitance inside of chips isn't known.
- The current goes up and down some times in a row, not for ever (`FADES`). Without that, a filter of a coil and a capacitor without losses looks ten times too bad.
- Ripple is told without the spikes of each switching (two poles at 10 MHz).
- Beads are often drawn as coils. Their names tell (`known::bead`), or else they become a guessed 10 µH. Radio modules have capacitors inside (`known::is_module`).

## Where things are
- `ecad-copper`: `mesh.rs` makes squares over all copper of a net on a layer (tracks, pads, areas as one shape, so overlaps count once), small at edges and large inside. Sides that an edge cuts count in part, which keeps slanted tracks right. `net.rs` joins the layers by vias and pads, which have one voltage each. `solve.rs` is a multigrid solver: 1 million squares in about 2 s.
- `bench/src/copper.rs` puts both together: circuit, copper, circuit again, until the currents stay the same.
- `ecad-heat`: `body.rs` cuts the board into cells of 0.2 to 1 mm, one floor for each copper layer and for each 0.8 mm of insulation. How well a cell passes heat on comes from a picture of the copper with much smaller dots (`dots.rs`). `air.rs` is the flow of the air (Holman) and radiation. `package.rs` has the ways out of parts: through a large pad (from its size), through the leads (a table), to the air (parts that stand, and modules on connectors). Metal cores, ceramic and polyimide are known by the `material` of the stack.
- `live/logic.txt`: what 95 logic chips do, with the numbers of their pins; one line makes one known. `live/amps.txt`: speed and limits of amplifiers, typical figures from memory of their data sheets, not checked one by one. `live/build.rs` finds what is on the board, `hands.rs` which contacts a switch has.
- `chips.txt`, `regulators.txt`: currents and kinds by the start of a name. Typical figures, rounded. One line makes a family known.
- `stand.rs` plain parts and chips, `feed.rs` regulators, `input.rs` where power comes in, `drive.rs` transistors that chips switch, `cell.rs` batteries, `pins.rs` names of pins, `warm.rs` joins circuit, copper and heat, `heat.rs` °C per watt by package (rules of thumb, for when nobody asks for the whole board), `note.rs` notes.
- The lower side of a battery (`BAT-`, `BATT_N`) is no ground: the transistors of its protection are in between. `View::is_low` knows it by its name.
- Ideal diodes are formulas. With the curve of a diode and a tiny `N`, currents came out of nowhere, in ngspice too.

## How it is checked
- `cargo run --release -p ecad-bench --example bench BOARD...` on KiCad's demo boards (https://gitlab.com/kicad/code/kicad.git, folder `demos`): all with a supply power up, 1,500 parts in 0.1 s.
- `ecad simulate BOARD --netlist > x.cir`, then the example `against_ngspice` of `ecad-sim` with `BEHAVIOUR=ltpsa`: 25 boards give what ngspice gives, within 0.07 % (0.14 % for some currents of 2 nA).
- Over time, `crates/bench/tests/time.rs`: 24 V plugged in as measured by Linear Technology (application note 88, https://www.radiolocman.com/review/article.html?di=665593). Highest voltage with 22 µF ceramic: measured 40.8 V, here 40.2; with 22 µF tantalum added 33 and 32.9; polymer alone 35 and 37.3; electrolytic added 25 and 30.9; 0.5 Ω and a capacitor added 30 and 33.4; a 30 V protection diode added 32 to 35 and 37.4, as data sheets tell the most that one lets through. So where it is wrong it is mostly too high, the safe side. Dip of a regulator against the formula in TI's SLUA847. Loss of ceramic capacitors against the measurements at https://resources.altium.com/p/breaking-down-mlcc-surprises. Protection diodes against ST's data sheet DS1251.
- `ecad simulate BOARD --netlist --over-time > x.cir`, then `against_ngspice`: on 24 boards the average difference is 0.1 to 1.7 % of the largest value, and the most is 21 %, at steep edges that come a little sooner or later.
- Running board, `crates/bench/tests/live.rs`: 555 within 1 % of the formula in its data sheet, a 74HC14 with a resistor and capacitor within 0.5 %, an LED behind a bouncing button within 2 %, an amplifier's rise within 2 % (small) and 5 % (at its slew rate), a CD4017 that counts, a knob with comparator, transistor and relay.
- `ecad live BOARD --netlist` in ngspice (chips stand still there), all nets after 200 ms: 3 demo boards within 3 mV; one has a net 25 mV higher, where nothing takes a small overshoot away; on two only nets behind logic chips differ, as they should. On the audio mixer ngspice gives up.
- Speed: 200 ms take 3 to 50 ms on small and medium boards, 0.6 to 0.7 s on the VME board and the Jetson baseboard. A pin that blinks with 1 kHz: 1 s takes 0.3 to 0.5 s.
- `crates/bench/tests/board.rs`: a small board, then one mistake at a time. `tests/battery.rs`: a board with a cell, its protection and a charger, without names of pins.
- Copper: strips at any angle, corners, rings, slits, pairs of vias and small nets against formulas (1 to 2 %, vias in a plane 6 %). A second program with a plain grid of 0.05 mm, written apart from this, gave the same drops on a real board with 4 layers: supply within 2 %, ground within 5 %. Squares of 0.04 instead of 0.1 mm change results by 0.2 %, on a board with 0.1 mm tracks and large currents by 2.5 %.
- Coils of copper, `crates/copper/tests/loops.rs`: tracks over a plane within 8 %, vias in a pair of planes within 25 %, capacitors on their vias 1.0 to 1.5 times what Howard Johnson measured on scale models. Supply as a circuit: the same as `ecad-sim` within 0.1 %.
- Ripple against the tables of four boards of TI (`crates/bench/tests/noise.rs`): 0.5 to 1 times the measured value at the input, 0.2 to 0.4 times at the output. Their values are rounded up and may have spikes in them; the formula with the capacitors alone gives no more either.
- Noise on 24 boards: most supplies stay below 1 %. Only one gets a tip, a 2-layer board with a chip far from any capacitor.
- The copper of a net is reduced to its places by taking out one square after the other (`reduce.rs`), those with few neighbours first. One solve for each place took 70 s on a net with 350 places, this 5.
- `cargo run --release -p ecad-copper --example drop -- BOARD NET FROM.PAD TO.PAD=AMPS` for one net, `--example all -- BOARD` for the time that each net takes.
- Traps of the solver: a contact smaller than a square must become that square, or be joined by a weak link. A very strong link made it four times slower. Nodes may only be put together if neither hangs much more on a third one. Heat passes so much better through copper than through what is below it that few nodes fit by that rule: where a coarser web keeps more than 45 % of the nodes, all are put together with their strongest neighbour (four times faster).
- Rounds begin with what the last one found. For that, voltages have to be shifted to zero where each piece of the net is held, and divided by the factor for warm copper, or the start is no better than none. A solver is kept where only the ground changes (`Solver::set_ground`).
- Time of `ecad simulate` with 4 cores: most boards 2 to 5 s, and 13 s for a VME board and a baseboard with nets of half a million squares, nearly all of it in the solver. Noise adds about 1.5 s there. A net's first solve needs 15 to 45 steps, later ones fewer.
- Heat, `crates/heat/tests/warmth.rs`: an even board, a round pad on a round board (Bessel functions) within 2 %, vias through a board within 10 %. Resistors on the test board of EN 140400: 1206 177 K/W (measured 157), 0603 217 (250). 16 packages on the board of JESD51-7 against data sheets: those with a large pad come out within 25 % by themselves; the ways through the leads of the others were chosen to fit, as makers differ by a third for the same package. An older study of a real board with another program (2D, 12 W/m²K, 40 °C): 128 °C inside of a driver at 2 W, against 130 there. Four times as many cells change the warmest place by 1 °C.

## Next
1. The running board in the window, then processors that run their program (first an ATmega328P, then Cortex-M).
2. Tolerances, temperature, crosstalk, static discharge, radio noise, each checked against known results.
3. More speed: the window simulates again after each change. Only what a change touches could be made anew, and the first of the rounds needn't be so exact.

`ecad-advice` still has its own web of resistors (`copper.rs`, `flow.rs`), without areas, and could use `ecad-copper`.

In the window: the voltage that is lost along the copper of a picked supply, in colours like the warmth; keeping typed voltages with the project; the warmth on the 3D board.

Large boards of professionals (KiCad's demos have three: baseboards for a Jetson Thor and a CM5, a VME board): all power up, in 5 to 13 s. What was found on them: a supply that comes in by a connector can be taken as made on the board, and power stages with several outputs are guessed as linear, so they come out too warm.

Known gaps over time: the soft start of most chips is a guess of 1 ms, as only `limits.txt` knows more; load switches and hot-plug controllers come up at a guessed speed; boost regulators take their current at the chip and not through their coil; a USB port that switches its power on slowly makes no jump at all, and the text doesn't tell that apart.

Known gaps of the running board: chips that are neither logic, timer nor amplifier only take current; vacuum tubes and rotary encoders are left out; inputs have no diodes to their supply; coils of relays make no kick; a pin that blinks faster than some kHz can make it slower than real time.

Known gaps of noise: how fast and how much chips really switch; ground beside a track counts only if it is below or above; without a plane of ground the way back is a guess; switching speeds not in `switching.txt` are taken as 500 kHz; a quiet supply behind a load switch.

Known gaps: heat sinks and cases; the warmth of a thin track beside its cell of the board; heat that leaves through cables and connectors; tubes, transformers, unknown zeners and drivers of lights are left out; the current of motors and of whatever else hangs outside on a connector has to be told with `--load`; a net's name can win over a 0 Ω jumper that joins two supplies.
