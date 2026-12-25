# Assembly variants

- Kept in the files the way KiCad 10/11 keeps them. The default is the variant with the empty name. The chosen one is never saved.
- Schematic (`ecad-schematic`): `design.variants()`, `choose_variant(name)`, then `design.symbol(part)` and `sheet_symbol(sheet)` give items as they are in it (read these, not `page.symbols`, for anything shown). Change: `edit_all(.., |all| all.vary("R1", "Lite", Vary::Setting(Setting::Fitted, Some(false))))`, `Vary::Field`, `Vary::Same`; also `copy_`, `rename_`, `delete_`, `describe_variant`; `save_variants()` writes the names to the project file.
- Board (`ecad-board`): the same names; attributes and fields of footprints are those of the chosen variant. `Edit::vary(footprint, ..)`. `set_text` and `set_field` always change the default, so with a variant chosen use `vary`.
- Update from schematic: `ecad_update::apply(board, components, &design.variants(), ..)`. If a variant names another footprint, it gets its own footprint with the same reference, set "do not populate" in all other variants.
- Factory files: `ecad_fab::assembly` gives positions and parts list for the default and each variant. Parts that are not fitted are in neither.
- Files of KiCad 8 and 9 are raised to KiCad 10 when a variant is added; older ones are refused.
- Commands: `ecad variants SCHEMATIC [NAME ...]`; `--variant NAME` on draw, erc, drc, simulate, fab.
- 2026-12-25 checks against KiCad 11 with random variants: 33 of 33 projects have the same netlists and position files.
- KiCad's own check reports "duplicate footprints" for footprints that stand in for a variant. That is KiCad's behaviour, not our mistake.
- The window can switch between them (PR 125).
- Not done: `${VARIANT}` in design rules.
