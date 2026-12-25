# Design rule checks (`ecad-drc`)
Rules, shapes and fills: `design-rules.md`.

## State (2026-12-25)
- Merged: PR 87 (sizes, holes, loose ends, open connections), 95 (clearances, shorts, crossings), 108 (physical distances), 116 (courtyards, texts, line widths), 124 (board edge, outline, silkscreen), 130 (solder mask bridges, items not allowed, padstacks, footprints).
- Then: microvias and layer stack, thermal bridges, narrow copper, slivers, text variables and reminders, assertions, net classes, track angles and lengths of single pieces, stitching vias.
- 19 of 78 kinds are left. Next, in this order:
  1. Lengths, skew, pairs, vias of a connection, tuning profiles, net chains (`drc_provider_matched_length`, `_diff_pair_coupling`, `_net_chain_tuning_profiles` in KiCad).
  2. Creepage. Footprints against library and schematic.
  3. Accepted findings: `board.design_settings.drc_exclusions` of the project file, old and new form. They have to stay accepted after closing the file.
  4. Severities and limits against plain `kicad-cli pcb drc --format json`; `fromTo()`.
  5. Live checks while dragging, of what moved only. They must not slow down dragging.
  6. Teardrops made anew before a refill, as KiCad does; refill of only some zones.
- `ecad_drc::check(board, everything)` gives findings, `unchecked()` the kinds it does not look for yet. Show that list, never a bare "0 errors". `left_out` counts what is above 100,000 findings of one careless rule.
- All checks together take 1.6 s on the largest demo board.

## How they are checked against KiCad
- `ecad-compare --drc [--saved DIR] BOARDS` on 471 boards. KiCad has to run with `--all-track-errors`, with the probe patch (see `design-rules.md`).
- About 360,000 findings are the same as KiCad's. The rest is understood: see below.

## Wanted differences to KiCad
- All findings of a track, not only the first one.
- The closest place of two zones, and the closest line of the board's edge. KiCad takes the first one that it finds.
- Holes on layers outside of a pad's own set count. KiCad forgets some pairs on the first inner layer.
- Overlapping courtyards have their marker in the middle of what they share.
- Findings at the edge name the true layer. KiCad often gives none or F.Cu.
- Pads that also print silkscreen are checked at the edge.
- Items whose place lies in a forbidden area have their marker at that place.
- Variables of the title block may get their value from the board itself. KiCad's check does not know those and gives false alarms.
- One finding for each angle between two tracks, KiCad gives two. Where a track branches off another one, the sharper side counts; KiCad gets that number wrong.

## Traps
- Never fill a `OnceLock` with work that runs on rayon: a waiting thread steals another check that needs the same cell and waits for itself. This froze 1 of 25 runs (found and fixed before PR 124 was merged). Test new shared caches with some hundred runs on one board.
- KiCad gives loose tracks that touch the same net before it checks, so small test boards need pads at the ends of tracks.
- Fields on layers that the board does not have are not there for KiCad.
