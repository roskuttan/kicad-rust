# Repairs for the list of mistakes

Crate `ecad-mend`, `ecad repair BOARD [-o FILE] [--try] [--seconds N]`, and F7 in the window (`crates/app/src/repair.rs`). Since 2026-12-26.

- **Nothing is offered that is not proven.** `Mender::mend` tries each way on a copy, pours the copper areas anew and runs all checks again. It counts only if the mistake is gone and nothing new is wrong, or if at most two more repairs settle what is.
- Ways: lay the track or the pair anew here, join what is missing, take away what nothing needs, another width, another size of the via. The cheapest that works is taken; the sentence says what changes.
- `Refusal` says why there is none: locked, only moving parts helps, no way around, or no repair for this kind yet.
- In the window the repair of the shown mistake is worked out in the background and drawn on the board: what is new is lit, where old tracks were is a thin red line. The board changes only with "Repair", in one undo step. "Repair all that can be" goes through all and can be stopped, and keeps what is done. It leaves missing connections to the autorouter; the command takes them too.
- Copper areas of other nets are emptied for the search, or each repair takes seconds. Pins beside the board are left out: the router (`Guide::find`) cannot handle them ("capacity overflow").
- Mistakes about the schematic have "Update the board" or "Number the parts" in this place.

## Checks
- `crates/mend/tests/small.rs`: one mistake at a time. `tests/boards.rs` (ignored, `MEND_BOARDS`): moves 12 tracks of a good board at random and repairs that. KiCad's demos StickHub, kit-dev-coldfire, pic_programmer, complex_hierarchy, interf_u, ecc83-pp_v2: 82 of 83 mistakes repaired, 0.4 to 24 s for each board.
- multichannel_mixer before and after, KiCad 11 with areas filled anew: 16 errors of clearance and narrow copper became 0, nothing new. The 6 left are printed names.
- Demos as they are: One-Air-Max 0 of 697 in 20 s and microwave 0 of 24, as those lie inside footprints. RoyalBlue54L-Feather with 237 mistakes of its own takes over 95 s.

## Next
Repairs that move parts and printed names; the same for schematics; faster on boards with hundreds of mistakes.
