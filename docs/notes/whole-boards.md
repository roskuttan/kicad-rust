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

## Numbers (2026-12-26): boards made from the schematic alone

Original / before / now, all without open connections. Times with three boards at once.

| Board | Size mm² | Track mm | Vias | Rule faults | Time |
| --- | --- | --- | --- | --- | --- |
| ecc83-pp | 2414 / 2520 / 1872 | 211 / 142 / 136 | 0 / 1 / 0 | 0 / 1 / 1 silkscreen | 17 s |
| complex_hierarchy | 8057 / 5040 / 5040 | 1266 / 609 / 638 | 0 / 1 / 0 | 0 / 4 / 0 | 39 s |
| pic_programmer | 15852 / 10912 / 9512 | 1746 / 845 / 955 | 6 / 0 / 4 | 0 / 0 / 0 | 70 s |
| StickHub | 605 / 1408 / 1064 | 741 / 542 / 554 | 87 / 59 / 63 | 0 / 1 / 1 thermal | 129 s |
| multichannel_mixer | 12210 / 12408 / 12408 | 1959 / 1404 / 1136 | 29 / 59 / 37 | 24 / 0 / 0 | 55 s |
| CM5 carrier | 3055 / 4368 / 4368 | 2777 / 1609 / 1537 | 444 / 180 / 149 | 2 / 0 / 0 | 162 s |

- New boards of up to 200 parts are tried again 14 % smaller, as long as everything gets connected and tracks, vias and pulls grow less than the area shrinks (until 26 December: than the sides; `place_and_route_with` in `trial.rs`). The estimate decides first, as routing takes most of the time: on the CM5 carrier it says 6892 after 3537, and routing that one took 3 minutes for nothing.
- StickHub and CM5 stay larger than the originals, which have parts on both sides and, for CM5, 6 layers.
- Which chip a capacitor belongs to: example `owners` compares the guess with finished boards. With the schematic 82 % are right (79 % before), without it 63 %. So `compare` and other checks have to give the schematic to `Roles::with_hints`; an earlier remark here about 11 wrong ones on vme-wren came from not doing so.

## Smaller boards may have more track (2026-12-26)
Since boards end near their parts and a smaller one may have as much more track as its area shrinks. Made from the schematic alone; KiCad 11 finds no errors and nothing open on any.

| Board | Sides decide | Area decides |
| --- | --- | --- |
| pic_programmer | 124 × 88 mm, 2 vias | 116 × 82 mm, 3 vias |
| sidloc-rffe | 40 × 28 mm, 28 vias | 36 × 26 mm, 42 vias |
| StickHub | 42 × 30 mm, 59 vias | 38 × 28 mm, 60 vias |
| high-current-power | 34 × 24 mm, 9 vias | 34 × 24 mm, 16 vias |
| ecc83-pp, bmps, complex_hierarchy, multichannel_mixer | 48 × 36, 32 × 24, 78 × 56, 122 × 86 mm | the same |

## Capacitors under chips with a field of pins (2026-12-26)
- They may go to the back if the chip has at least 100 pins (40 if the board has small parts on both sides anyway) and there are more than two copper layers: `under_chips` in `problem.rs`, `Part::flip`.
- vme-wren, 417 capacitors: 2.1 mm from their chip on average instead of 3.4, 6 instead of 27 are more than 10 mm away. In the original: 6.6 mm and 51, by the same guess of who belongs to whom.
- It does not help the router there. With only the nets of the FPGA (1,200 connections) and no pairs, 708 wires are in conflict after 12 rounds with them and 645 without, in one try each. The original placement is no easier (772 after 5 rounds, ours 810 and 785). What holds this board up is the router, not the placement.
- vme-wren with `--seconds 1500` gives no tracks at all: the router is stopped while it plans the pairs, and keeps nothing of that.

## Warmth and the last rule faults (2026-12-26, later)
All from the schematic alone. °C above the air, by the heat simulation of the board with all chips at their most: at the parts that mind it, and inside of the warmest part.

| Board | Parts that mind: original / before / now | Warmest: original / before / now | Rule faults now |
| --- | --- | --- | --- |
| CM5 carrier | 67 / 50 / 37 | 222 / 220 / 221 | 2 of the router |
| StickHub | 42 / 34 / 32 | 83 / 72 / 71 | 0 |
| One-Air-Max | 12 / 4 / 4 | 39 / 48 / 49 | 24, inside of the given footprints |
| pic_programmer | 1 / 1 / 1 | 2 / 2 / 2 | 0 |

- multichannel_mixer, complex_hierarchy and ecc83-pp make next to no heat, and have no rule faults. ecc83-pp is now 1728 mm².
- The warmest part of the CM5 carrier is the computer module, which the simulation gives 15 W and no heat sink.
- Pads that hang on too few spokes are mended after filling (`spokes.rs` in `ecad-finish`): such a pad is left out of a piece of copper that leads nowhere, or its spokes are turned.
- Printed lines beside the courtyard take room for parts with up to 10 pads. For all parts, the CM5 carrier became 40 % larger.
- The two faults of the CM5 carrier: a track 0.15 mm beside a via of a pair that needs 0.2 mm. Passed on to the autorouter.

## Equal circuits alike, without repeated sheets (2026-12-26)
All from the schematic alone, before / now:

| Board | Found | mm² | Tracks mm | Vias |
| --- | --- | --- | --- | --- |
| complex_hierarchy | 2 × 29 parts (repeated sheet) | 5040 / 4368 | 699 / 676 | 2 / 0 |
| multichannel_mixer | 4 × 26 (repeated sheet) | 12408 / 10736 | 1136 / 1359 | 37 / 27 |
| StickHub | 6 × 5 and 7 × 2 | 1064 / 1064 | 534 / 553 | 64 / 52 |
| pic_programmer | 3 × 4 and 2 × 3 | 10912 / 10912 | 870 / 908 | 6 / 3 |
| One-Air-Max | 6 × 3 and two of 2 × 3 | 13328 / 13328 | 2676 / 2649 | 206 / 177 |
| CM5 carrier | none large enough | 4368 / 4368 | 1686 / 1681 | 162 / 164 |

- Everything is connected on all of them. The repeated sheets gain because a channel may now be turned on its own.
- Copper that hangs on one pin only and leads nowhere is taken away by an area that no zone fills (`drop_dead_ends` in `spokes.rs`), if the pin has too few spokes otherwise. One pin of One-Air-Max needed it. A via was tried first, but there was no ground on the other side to lead to.
- **Checked with KiCad 11** (`pcb drc --severity-error`): no error and nothing open on CM5 carrier, StickHub, multichannel_mixer, pic_programmer, complex_hierarchy and ecc83-pp. One-Air-Max has 24, the same as we find, each one between two things of the same given footprint (F2, Q1, Q2, U6).
- The CM5 carrier had two faults of the router in earlier runs and none in this one. The two versions of the code gave slightly different tracks, so they may come back.
- One run each. Other layouts of the same board differ by several percent.

## Boards of other kinds, by professionals (2026-12-26)
Published open hardware: satellite radios, instruments, power supplies, an FPGA board. All from the schematic alone, `--seconds 120`, two at a time on 4 cores. Original / ours.

| Board | mm² | Copper layers | Tracks mm | Vias | Open | Rule faults of ours, by KiCad 11 |
| --- | --- | --- | --- | --- | --- | --- |
| 6-Channel-Power-Meter | 5111 / 3744 | 4 / 2 | 1389 / 998 | 136 / 28 | 0 / 0 | 0 |
| Helmholtz-Cage-PCB | 12379 / 4756 | 4 / 2 | 1141 / 509 | 528 / 7 | 0 / 0 | 0 |
| Pi-COMMS | 3547 / 1836 | 2 / 4 | 843 / 377 | 165 / 31 | 0 / 0 | 10 mask bridges, 2 given footprints |
| bmps | 1706 / 1408 | 2 / 2 | 289 / 187 | 84 / 7 | 0 / 2 | 1 thermal |
| clock-gen-main-board | 3500 / 5040 | 2 / 2 | 444 / 229 | 1 / 1 | 0 / 0 | 0 |
| fpga-emmc-test-board | 4016 / 3400 | 6 / 4 | 1548 / 778 | 313 / 77 | 0 / 0 | 0 |
| gs-coupler-detector | 4443 / 3168 | 4 / 4 | 390 / 178 | 320 / 0 | 0 / 0 | 0 |
| gs-lna-sma | 2114 / 2944 | 4 / 4 | 125 / 104 | 138 / 0 | 0 / 0 | 8 at edge sockets |
| high-current-power | 1725 / 936 | 2 / 2 | 251 / 212 | 112 / 5 | 0 / 0 | 0 |
| rf-detector | 1918 / 2240 | 4 / 4 | 145 / 67 | 205 / 2 | 0 / 0 | 0 |
| rf-switch-devboard | 6696 / 6528 | 6 / 4 | 449 / 310 | 3241 / 8 | 0 / 0 | 0 |
| sidloc-rffe | 1725 / 936 | 4 / 4 | 437 / 388 | 162 / 30 | 0 / 0 | 0 |
| sidloc-transceiver | 1725 / 2240 | 4 / 4 | 1549 / 1037 | 305 / 135 | 0 / 0 | 12 mask bridges |
| skyrunner_PCB | 7581 / 5332 | 4 / 2 | 1861 / 1362 | 234 / 59 | 0 / 1 | 2 thermals, 3 given footprints |
| vhs-rf-amp-ada4857 | 1066 / 936 | 2 / 2 | 196 / 102 | 29 / 1 | 0 / 0 | 20 at edge sockets |
| Rocket_Motor_Controller | 6092 / 5940 | 4 / 2 | 3613 / 2530 | 465 / 143 | 0 / 0 | 37 mask bridges, 2 thermals, 3 given footprints |
| librewave-ecp5, outline given | 1470 / 1470 | 8 / 4 | 2093 / 2195 | 684 / 292 | 2 / 0 | 2 hole distances in a pair |
| GNSS_BOARD | 8330 / 5332 | 6 / 4 | 3381 / 2654 | 427 / 264 | 0 / 0 | 1 mask bridge (our own check) |

- **Fewer vias is not all gain.** Radio boards need rows of ground vias beside their tracks and under chips. Ours lack them; that belongs to the signal guide.
- Sockets that are soldered to the edge have their pads at the edge. The person who made vhs-rf-amp accepted the same findings in the project file.
- The three largest had `--seconds 300`.
- Mask bridges are at test points and holes whose mask opening is larger than their pad: the router does not know those. The two open connections of bmps are at a chip with pins every 0.4 mm. Both passed on to the autorouter.
- Three kinds of trouble that KiCad's demos did not show, now solved in `ecad-arrange`:
  - A footprint may draw the outline of the whole board (librewave). It was taken for a part as large as the board, and all others overlapped it.
  - Metal shields (`shield.rs`): the frame's outline is no obstacle inside. Parts of its circuit go under it, up to 55 % full, no connectors or test points.
  - Parts cover more than 75 % of a given outline: small ones (up to 25 mm²) may go to the back.
- A search four times as long gives 5 to 7 % less track, but two of five boards came out larger, so it stays as it was.

## Next
- Boards of professionals: satnogs-comms, more radio boards once ground vias are laid by themselves. clock-gen-main-board comes out larger than the original.
- vme-wren again when the router is faster, and fast signals on the Thor board when ground vias and gaps are on main.
