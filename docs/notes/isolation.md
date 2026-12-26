# Mains and isolation

- State 2026-12-26. New boards keep the gaps by themselves, and what is missing on any board is told. Crate `ecad-isolation`, used by `ecad_finish::doubts`, so the same words come from `ecad fab`, `ecad make` and the window's page with the factory files. `ecad make` writes no files then, unless `--anyway`.
- **We never say that a board is safe or certified.** Gaps are one of many things that this takes. The first text on a board with the mains ends with `ASK`.

## How it works

1. `circuits`: nets are joined through all parts, except from one side of an isolating part to the other. Those are power modules and relays (`ecad_bench::sides`), optocouplers, digital isolators, transformers (by name, then by the two rows of pads). What is left apart are the circuits.
2. What carries the mains: names that can only mean it (`AC_L`, `230VAC`, `MAINS`), `L` and `N` on one part, the mains pins of power modules, IEC 60320 inlets, transformers that name a mains voltage. Contacts of a relay or triac that only go to a plug, without a name of a low voltage, *may* switch the mains and count as such (`is_sure: false`).
3. `gaps`: which circuits need what distance, from the tables in `standard.rs`, as rules between net classes that begin with `isolation `.
4. `lacks`: tries only these rules on a copy of the board and reports the narrowest place of each. Ways along the surface go around slots, those through the air do not.

## How a new board keeps them

1. `make_room` (`pins.rs`), before anything is placed: pads with a hole get up to 0.3 mm smaller if that is all that is missing, and slots of 1 to 1.2 mm go between pins where the way through the air is long enough and that along the surface is not. A slot is a hole without copper in the footprint, so it moves with the part. How long it has to be is tried with our own creepage check on a board with only this part. `Built::notes` says it.
2. `Gaps::try_on`: the gaps as net classes `isolation ...` and rules in a block of `.kicad_dru`, both kept in `board.beside` until `ecad_finish::keep` writes them. So the router, our checks and KiCad go by the same rules. Rules for one part (`... at K1`) allow what its own pins have.
3. Placing (`crates/arrange/src/apart.rs`) reads the wide gaps from the rules, whoever wrote them: pins that are too close count as overlap, and sides that are mixed cost 3 mm of track per millimetre (`mixed`). Without the second, mains tracks passed under the chips on the other layer.
4. `free_areas` (`areas.rs`): rule areas without copper around the mains on all layers, and between the two sides of a part that isolates, made anew after routing. What hung on the copper that they take away gets tracks then (rounds in `build.rs`).
5. `Reasons` answers "Why?" for tracks and parts, in the window and in `ecad why`.
6. No fuse at a plug with the mains is a doubt and holds files back; no varistor before a supply is only a note.
7. `ecad-intent` passes the amperes of a fuse on through contacts, triacs, chokes and plugs with two pins, so the way back is as wide as the way there.

## Distances

- IEC 60664-1, pollution degree 2, material group III (FR-4), overvoltage category II, up to 2000 m; where the numbers were read is in `standard.rs`. For 230 V: 5 mm from the mains to all else (reinforced), 2.5 mm to protective earth and between the wires of the mains.
- Isolated circuits without mains: nobody tells the voltage between them, so 250 V is taken (2.5 mm).
- A project can say it: text variables `MAINS_VOLTS` and `ISOLATION_VOLTS`. Up to 50 V nothing is asked for.
- From layer to layer: 0.4 mm of insulation in one sheet between the mains and what people can touch (IEC 62368-1:2014, G.13.5, read in a quote on electrondepot.com). Two layers are 1.5 mm apart, the outer ones of four layers only 0.2 mm.

## Traps

- `/PCIE_TX_AC_N` is not the neutral wire: a net with a `..._P` beside it is half of a pair.
- Transformers with less than 2 mm between their sides are for radio signals and isolate nothing on purpose. Capacitors below size 1206 across an isolation are in the way of a signal, so they join both sides. If that is wrong on a board with the mains, the text about joined sides tells it.
- A capacitor or a resistor from 0.9 MΩ across an isolation doesn't join it.

- What only opens a wire (fuse, contact, triac) has the same wire on both ends, but a switch with two poles does not, nor one that joins both wires of a plug (`wires`).
- Pins of a relay's coil lie on both sides of its contact as a rule. Then no area without copper is made between its sides: the way from one end of the coil to the other has to go somewhere.
- The check rounds, so the rules ask for 0.01 mm more than needed.

## Checked

- New boards from schematics, all connected and without errors in KiCad 11: a supply module with two isolated converters, a relay for a lamp (two and four layers), a triac with two optocouplers, a transformer supply with earth. Smallest gaps: 5.01 mm around the mains (3.52 mm in a straight line where a slot makes the way along the surface longer), 2.54 mm to earth. KiCad 11 finds 101 errors by the same rules on the board as it was made before, and 2 on the relay board if its slots are taken away.
- 646 boards of KiCad's demos, professionals and our own runs (`cargo run --release -p ecad-isolation --example look -- BOARD...`): only the 230 V board and radio boards with optocouplers between two grounds 0.5 mm apart get a text.

## Not done

- `ecad route` and tracks laid by hand on a board that was not made by us only go by the gaps if the project has them as rules. The warning before the files comes all the same.
- Tracks end at 3 mm (`WIDTHS` of the router). At 10 A that gets warm on usual copper.
- The rules write the way along the surface as clearance as well, as the router did not know slots when this was made.
