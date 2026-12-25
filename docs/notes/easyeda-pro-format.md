# EasyEDA Pro files (code: `crates/easyeda/src/pro`)
Unit 1 mil (sheets 10 mil). Boards y up; sheets and symbols y up in version 2, down in version 3.
- Version 2 (`.epro`, `.zip`, `.elibz`): `project.json` or `device.json`, `SHEET/<schematic>/<id>.esch`, `PCB/*.epcb`, `SYMBOL/*.esym`, `FOOTPRINT/*.efoo`, `BLOB/*.eblob`, `POUR/*.ecop` and `FONT/*.efon` (names are base64 of `<board>_<pour or 0>`). A JSON list per line; the names of its values are in `row.rs`.
- Version 3 (`.epro2`, `.elibz2`): `project2.json` or `device2.json`, and one `.epru` or `.elibu` with all documents: `{"type","id","ticket"}||{values}|`. A higher ticket replaces an earlier line, an empty value deletes it.
- docType of symbols: 2 part, 18 power, 19 port, 20 page frame, 22 short. A "device" ties symbol, footprint and values together.
- Layers: 1/2 copper, 3/4 silk, 5/6 mask, 7/8 paste, 9/10 assembly, 11 outline, 12 all, 13 document, 14 mechanical, 15-46 inner, 47 hole, 48 body, 50/51 leads, 57 ratline, 71-100 custom.

## Boards, what is easy to get wrong
- Poured copper is in tenths of a unit and is drawn smaller than it is: by fineness/2 mil in version 3, by 4 mil in version 2. `fill=false` entries are spokes. Files without poured copper exist.
- REGION prohibitType: 2 parts, 3 vias, 5 tracks, 6 fills, 7 copper, 8 planes; `CONSTRAINT` = area with rules.
- FONT rows hold the letters of texts in other fonts as outlines (unit 10 mil, y down from the top left). The usual font is 0.55 x 0.6 of its size, others about 0.6 x 0.7.
- Pictures on the back are mirrored left to right about their start. KiCad's import turns them the wrong way.
- NET `netType` is the net class.

## Rules
- Rules belong to a net, class, pair, length group, region or pour (`RULE_SELECTOR`, `ruleKeyValue`; version 2: numbers of kinds, 7 = copper).
- Table of distances, rows: track, SMD pad, TH pad, SMD test, TH test, via, fill, zone, slot, line, text, edge, hole. Short tables leave rows out (8: 0-6 and edge).
- Distances of copper areas: version 3 in the SAFE rule `Copper_<name>`, version 2 in the copper rule itself. A net's own copper rule holds against other nets' areas too.
- Lengths do not count vias. Distances are rounded to 0.1 mil.

## Results (2026-12-25)
Five real projects from KiCad's test data: 0 parity differences in all boards of version 2; the one of version 3 has 11 parts only on the sheet and 9 pins without pads, in the original too. What KiCad 11 finds else is real or rounding (0.1007 for 0.1016 mm).
