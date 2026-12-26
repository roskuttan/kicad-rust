# The whole way, compared with boards of professionals

A finished board is taken back to its schematic, `ecad make` places and routes it again, and the same questions are asked of both boards.

```sh
E=target/release/examples   # cargo build --release -p ecad-cli -p ecad-finish --examples --bins
$E/start_over BOARD FOLDER          # outline, layers, holes and connectors are given
$E/start_over BOARD FOLDER --free   # only the schematic and the footprints
ecad make FOLDER/NAME.kicad_sch --anyway --seconds 2400
$E/compare BOARD FOLDER/NAME.kicad_pcb
```

Boards: folder `demos` of KiCad's repository. Large ones are to run alone on the machine, as the time limit decides what is reached.

## Numbers (2026-12-25, 4 cores)

Original / ours. Rule faults are those of `ecad drc`; KiCad 11 finds the same kinds.

| Board | Size mm² | Layers | Track mm | Vias | Open | Rule faults | Time |
| --- | --- | --- | --- | --- | --- | --- | --- |
| ecc83-pp, 20 connections | 2414 / 2436 | 2 / 2 | 211 / 151 | 0 / 0 | 0 / 0 | 0 / 0 | 4 s |
| complex_hierarchy, 112 | 8057 / 4920 | 2 / 2 | 1266 / 584 | 0 / 0 | 0 / 0 | 0 / 4 silkscreen | 14 s |
| pic_programmer, 125 | 15852 / 10912 | 2 / 2 | 1746 / 845 | 6 / 0 | 0 / 0 | 0 / 0 | 15 s |
| StickHub, 226 | 605 / 1408 | 2 / 2 | 741 / 468 | 87 / 56 | 0 / 0 | 0 / 0 | 13 s |
| CM5 carrier, 391, frame given | 3055 | 6 / 6 | 2777 / 2258 | 444 / 154 | 0 / 0 | 4 / 4 of the given parts | 53 s |
| CM5 carrier, only the schematic | 3055 / 4368 | 6 / 4 | 2777 / 1474 | 444 / 158 | 0 / 0 | 4 / 0 | 38 s |
| Baseboard for Jetson AGX Thor, 3,382, frame given | 17898 | 10 / 10 | 36804 / 26688 | 3235 / 1756 | 0 / 1 | 3 / 16 | 37 min |
| vme-wren, 5,028, frame given | 35820 | 12 / 12 | 62120 / 27778 | 4374 / 2343 | 0 / **832** | 41 / 90 | 42 min, stopped by the limit |

KiCad 11 counts the same on both Thor boards (3 courtyards; ours 1 courtyard of given parts, 15 solder mask bridges, 1 open).

## What it says
- We are weaker in signals: `ecad-advice` has 138 tips on our Thor board and none on the original (52 ground vias missing at layer changes, 45 gaps in the ground, 23 pairs of unequal length, 10 impedances, 8 thin supplies). Much of our shorter track and fewer vias is that missing work, so it is not a pure win.
- New boards are larger than those of people who use both sides (StickHub, CM5).
- The router does not know solder mask openings that are larger than their pad (15 faults at the optical connector of the Thor board).
- vme-wren: placing takes 3 to 4 minutes, a round of the router 2 to 4. 491 of the 832 open connections are at the one large FPGA. People put 357 parts on the back there, mostly under that chip.
- Weak points of the originals: courtyards that overlap (CM5, Thor), copper too near the edge (CM5), 34 lengths out of their own range (vme-wren).
- After these runs parts also keep off copper marks such as fiducials: 6 faults less on vme-wren, not in the table.

## In work (2026-12-26, on the branch, not merged)
- Capacitors go under chips with a field of pins, on the back (`under_chips` in `problem.rs`, `Part::flip`). On vme-wren the 57 capacitors of the FPGA are 8 mm from their pins on average instead of 22. Not routed to the end yet, so whether more gets connected is open.
- New boards of up to 200 parts are tried again smaller while everything still gets connected (`place_and_route_with` in `trial.rs`, factor 0.86). Written, neither compiled nor measured yet. Aim: the CM5 carrier, 4368 mm² against 3055.
- To do: tests of `ecad-arrange`, the table above again, a unit test for `under_chips`.
- Then fast signals on the Thor board. Ground vias and gaps in planes are in work in the autorouter, so measure again once that is on main.
- Some capacitors are given to the wrong chip on large boards: on the original vme-wren 11 of the FPGA's 57 lie more than 30 mm away (`share_out` in `roles/src/bond.rs`).
