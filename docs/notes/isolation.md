# Mains and isolation

- State 2026-12-26. Crate `ecad-isolation`, used by `ecad_finish::doubts`, so the same words come from `ecad fab`, `ecad make` and the window's page with the factory files. `ecad make` writes no files then, unless `--anyway`.
- **We never say that a board is safe or certified.** Gaps are one of many things that this takes. The first text on a board with the mains ends with `ASK`.

## How it works

1. `circuits`: nets are joined through all parts, except from one side of an isolating part to the other. Those are power modules and relays (`ecad_bench::sides`), optocouplers, digital isolators, transformers (by name, then by the two rows of pads). What is left apart are the circuits.
2. What carries the mains: names that can only mean it (`AC_L`, `230VAC`, `MAINS`), `L` and `N` on one part, the mains pins of power modules, IEC 60320 inlets, transformers that name a mains voltage. Contacts of a relay or triac that only go to a plug, without a name of a low voltage, *may* switch the mains and count as such (`is_sure: false`).
3. `gaps`: which circuits need what distance, from the tables in `standard.rs`, as rules between net classes that begin with `isolation `.
4. `lacks`: tries only these rules on a copy of the board and reports the narrowest place of each. Ways along the surface go around slots, those through the air do not.

## Distances

- IEC 60664-1, pollution degree 2, material group III (FR-4), overvoltage category II, up to 2000 m; where the numbers were read is in `standard.rs`. For 230 V: 5 mm from the mains to all else (reinforced), 2.5 mm to protective earth and between the wires of the mains.
- Isolated circuits without mains: nobody tells the voltage between them, so 250 V is taken (2.5 mm).
- A project can say it: text variables `MAINS_VOLTS` and `ISOLATION_VOLTS`. Up to 50 V nothing is asked for.

## Traps

- `/PCIE_TX_AC_N` is not the neutral wire: a net with a `..._P` beside it is half of a pair.
- Transformers with less than 2 mm between their sides are for radio signals and isolate nothing on purpose. Capacitors below size 1206 across an isolation are in the way of a signal, so they join both sides. If that is wrong on a board with the mains, the text about joined sides tells it.
- A capacitor or a resistor from 0.9 MΩ across an isolation doesn't join it.

## Checked

- 646 boards of KiCad's demos, professionals and our own runs (`cargo run --release -p ecad-isolation --example look -- BOARD...`): only the 230 V board and radio boards with optocouplers between two grounds 0.5 mm apart get a text.

## Not done

- The gaps are not yet kept while a board is made: rules for placing, routing and filling, no copper under the isolation, slots, a word about missing fuses, "Why?".
- Distances from one layer to the next.
