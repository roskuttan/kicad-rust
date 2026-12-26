# Design rule checks (`ecad-drc`)
Rules, shapes and fills: `design-rules.md`.

## State (2026-12-25)
- Merged: PR 87 (sizes, holes, loose ends, open connections), 95 (clearances, shorts, crossings), 108 (physical distances), 116 (courtyards, texts, line widths), 124 (board edge, outline, silkscreen), 130 (solder mask bridges, items not allowed, padstacks, footprints), 135 (microvias and layer stack, thermal bridges, narrow copper, slivers, text variables, assertions, net classes, track angles, stitching vias).
- Then: `lengths.rs` (length, skew and vias of a connection), `pairs.rs` (gap and uncoupled length of differential pairs), `chains.rs` (net chains: length from end to end, stubs, copper for the return current, tuning profiles), and `fromTo()` in rules.
- Then: `creepage.rs`, the shortest way along the board between the copper of two nets, around slots, holes and the edge. `surface.rs` has the board with its corners, `pile.rs` finds the nearest copper. Curves are polygons that are right to 25 nm. A way only bends at corners that point into the board, so they and the nearest copper are all that is searched. It takes 1 to 3 s more on the largest demo boards, and nothing without a rule. `Finding::path` has the way; the app draws it, `ecad drc --json` lists it.
- Then: `library.rs`, footprints against the same ones in their library: library or footprint not found, and footprints that differ. `alike.rs` compares two footprints as seen from the front and not turned, and `Finding::details` says what differs: the app and `ecad drc` list it. It adds no measurable time; built-in originals are kept while the program runs.
- Then: `parity.rs`, the board against its schematic (parts, settings, fields, nets; the 7 kinds of `PARITY`). `check_against(board, components, everything)` takes the parts of the schematic, `ecad drc` and the app read them from the file next to the board. Without a schematic these kinds count as not checked. Whether a part is in the position files is not compared: KiCad 11 never reports it, in neither direction (tried 2026-12-26), and libraries leave holes and test points out while their symbols say nothing. For the same reason an update keeps a part out if it is not in the parts list either (`attributes` in `update/src/run.rs`).
- Then: accepted findings, and checks while something moves, see below.
- `ecad drc` also tells of printed names and marks that mislead, which are no kind of KiCad: [printed-names](printed-names.md).
- 77 of 78 kinds are there. For the last one, the track geometry of tuning profiles, KiCad has no check either. Next, in this order:
  1. Severities and limits against plain `kicad-cli pcb drc --format json`.
  2. A command and a place in the app to switch teardrops on and off; refill of only some zones.
- `ecad_drc::check(board, everything)` gives findings, `unchecked()` the kinds it does not look for yet. Show that list, never a bare "0 errors". `left_out` counts what is above 100,000 findings of one careless rule.
- All checks together take 2 to 3 s on the largest demo boards.
- How long a connection is and how fast a signal gets there (`Lengths`), and the way between two pads (`Paths`) are in `ecad-connect`. The app can show both.

## Checks while something moves
- `Live` (`live.rs`) is made once for what moves (`Live::new(board, rigid, pulled)`, 0.03 to 0.5 s). `Live::check(change)` makes the change on its own small copy, tells what would be wrong there, and takes it back. About 3 ms for each place, 5 to 14 ms on the largest boards.
- It has no checks of its own. The still things near to what moved are lent to the copy, and the ordinary checks run on it. So it can't say anything else than the full check. `Site::matter` leaves out pairs in which nothing moved.
- Kinds: `Live::KINDS` (clearances, shorts, crossings, holes, edge, courtyards, forbidden areas). Copper of zones is left out, as it flows around anything once it is filled again. Accepted findings are left out too.
- `ecad-compare --live MOVES BOARDS` moves random things and compares with the check of the whole board. It needs no KiCad. On 467 boards with 12 moves each all 59,230 findings are the same. Of a pad near two edges the full check tells the closest only, which can be one on its own part; `Live` also tells the other.
- The nets are those from before the move. When the thing is put down, loose tracks may take another net.
- Commands: `ecad drc BOARD --move PART X Y [ANGLE]`, several times for several parts; the file stays as it is. In the app: rings and words at the foot (`app/src/clashes.rs`).

## Accepted findings and hidden kinds
- `Decisions` (`decisions.rs`) reads them from the project file and writes them back: `exclude`, `include`, `set_severity`, `save`. Commands: `ecad drc BOARD --accept NAME... --why REASON`, `--object NAME...`, `--hide KIND...`, `--show KIND...`; a name is the code in brackets behind a finding, or a kind. The app has "This is fine" and "Hide this kind".
- They are in KiCad's own list, `board.design_settings.drc_exclusions`, in the form that fits the version of the file: texts up to KiCad 10, objects from KiCad 11 on (`exclusion.rs`). What we do not know stays as it is.
- KiCad knows a finding by kind, exact place and items. We also know it if the same items are still near the accepted place (`near.rs`), as copper that is poured anew moves a little and KiCad has other places for some kinds. A mark that has its own finding never counts for a second one.
- The size of a gap is kept in `ecad.accepted_sizes`, which KiCad leaves alone. If the gap gets worse, the finding is open again and says so.
- What a finding said is kept in `ecad.accepted_words`, for those without a size. KiCad has one mark for all that is wrong with a part's settings, so there accepting another value also hides a missing one; here each is decided alone, and other words are another finding.
- What KiCad could not tell apart is only in `ecad.accepted`: missing footprints and an outline without edges have neither items nor a place. In KiCad accepting one missing footprint would hide all of them.

## How they are checked against KiCad
- `ecad-compare --drc [--saved DIR] BOARDS` on 471 boards. KiCad has to run with `--all-track-errors`, with the probe patch (see `design-rules.md`). For the 108 boards with a schematic it also needs the build target `eeschema_kiface`, else it says "Failed to fetch schematic netlist".
- About 562,000 findings are the same as KiCad's. The rest is understood: see below.
- The lines `accepted KIND` tell whether we know a finding again that someone accepted in KiCad 10: 43,000 of 43,400. Most others are findings that KiCad does not have. The other way round, KiCad knows what we accept if both have the same place. Where it differs (zones, silkscreen, solder mask, courtyards) it asks once more.
- KiCad needs the libraries that we have built in. `ecad-compare --libraries DIR BOARDS` writes them; then compare with `KICAD_CONFIG_HOME=DIR KICAD10_FOOTPRINT_DIR=DIR/footprints`.
- Net ties: until file version 20220815 the keyword "net tie" joined all pads of a footprint, `net_tie_pad_groups` came after. `ecad_board::net_tie_groups` reads both, for boards and libraries. Tried 2026-12-26 on a 12-layer board with 691 parts (its library is older than the board): the same 45 parts differ from their library as in KiCad 11, 16 too many before.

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
- Skew and via counts list everything on the connection, KiCad only its last item. Vias count also if their height is not part of the length; KiCad then counts none.
- The gap of a pair has KiCad's tolerance everywhere. KiCad forgets it where layers have different rules, and reports gaps that are off by 1 or 2 nm (92 findings). It also reports some gaps twice.
- Net chains go from one end pad to the other. KiCad 11 loses the end pads when it loads a board and then adds up everything; the probe patch corrects that, so that the rest can be compared. No board of KiCad has examples of chain lengths, stubs and return paths: seven small ones made for this gave the same answers, the most important are in `crates/drc/tests/signals.rs`.

- Ways of creepage go over tracks of other nets. KiCad takes each straight track for a wall and so tells a longer way, or none, for 15 of 74 pairs of nets in its test boards. The others are the same to 0.1 µm, but for one: KiCad makes Bézier curves coarser.
- If creepage rules ask for more than nets, all pairs of items count. KiCad only asks for the two that are nearest.
- Copper that hangs over the edge counts from where it is cut.
- Footprints and their library: 7,284 of 7,288 findings are the same. The other 4 are false alarms of KiCad about round pads without a hole that are turned by 90 degrees. Pads are paired by number and place, not by their order in the file, and the same sentence comes once with a number of times. A library that stands in a table but is not on the disk is called missing; KiCad says that it is not enabled. A missing `${KICAD…_FOOTPRINT_DIR}` library is replaced by the built-in one.

- Two parts with one name in the schematic: KiCad then says of each pad of the footprint that it has no pin. We leave that to `ecad erc`, which names the two parts.
- All fields of a footprint that differ from the schematic are listed, KiCad has only the first.

## Traps
- Never fill a `OnceLock` with work that runs on rayon: a waiting thread steals another check that needs the same cell and waits for itself. This froze 1 of 25 runs (found and fixed before PR 124 was merged). Test new shared caches with some hundred runs on one board.
- KiCad gives loose tracks that touch the same net before it checks, so small test boards need pads at the ends of tracks.
- Fields on layers that the board does not have are not there for KiCad.
