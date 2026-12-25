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
| StickHub, 226 | 605 / 1408 | 4 / 4 | 741 / 468 | 87 / 56 | 0 / 0 | 0 / 0 | 13 s |
| CM5 carrier, 391, frame given | 3055 | 6 / 6 | 2777 / 2258 | 444 / 154 | 0 / 0 | 4 / 4 of the given parts | 53 s |
| CM5 carrier, only the schematic | 3055 / 4368 | 6 / 4 | 2777 / 1474 | 444 / 158 | 0 / 0 | 4 / 0 | 38 s |
@@BIG

