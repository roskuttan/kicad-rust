# Fabrication output

- Crates `ecad-fab` (Gerbers, job file, drill files, positions) and `ecad-poly` (polygon sets), on main since 2026-12-25 (PRs 1, 6, 15). `ecad fab BOARD FOLDER` writes everything. The brief for fabrication output is done.
- Decision: `ecad-poly` uses the crate `clipper2-rust`, pinned to 2.0.0 since PR 59, because that version is the Clipper2 3.0.0 that KiCad 11 carries. Later versions give other points and slivers, so don't raise it.
- Check: `cargo run --release -p ecad-fab --example compare -- --cache DIR [--only CASE] [--write DIR] <KiCad qa> <KiCad demos>` with `KICAD_CLI` set. Same as KiCad on 474 boards: 10,601 of 10,690 Gerber layers, all job files and Excellon files, 946 of 948 Gerber position files (KiCad leaves the other two empty).
- Accepted differences: kicad-cli 11 rc1 ignores `render_cache`, so texts in fonts it lacks differ; drill maps and drill charts are not written (charts are on every layer of two boards); boards with repeated references (order); issue4257 (we read variables of the old `.pro`); crosses over turned unplaced parts are 2.5 µm off. KiCad's `%TF,FileFunction` typo and names escaped twice are written correctly here and evened out by the compare tool.
- Not understood yet: on the Allegro import `8851_HW-U1-VCU118` KiCad gives some vias another net than the board file has.
- To check polygon code, KiCad's `libs/kimath` compiles alone with g++ against the wx and boost headers from apt (`apt-get download`, unpack, no install). Good oracle.
- New files are formatted with `rustfmt --edition 2024 --config use_small_heuristics=Max`.
