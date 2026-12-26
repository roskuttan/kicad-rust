# 3D board view
On kicad-rust main since 2026-12-25: `ecad-solid` (PR 19), `ecad-space` (PR 22), `ecad-render3d` (PR 36), shown in the app window (PR 44, `crates/app/src/space.rs`, Alt 3).

- `solid`: reads STEP (kernel OCCT-Rust, as in PartScript, git dependency, about 220 MB to download, plus an own parser and a simple mesher as fallback) and VRML 1 and 2 into coloured triangles.
- `space`: the board as a body, holes, where models stand; `Shelf` reads models in the background (on the app's shared threads, a few at a time) and keeps them on disk. Raise `VERSION` in `shelf.rs` whenever `ecad-solid` gives other triangles, or old ones stay in the cache.
- `casing` (from 2026-12-26): bodies drawn from the dimensions of the data sheet: bent leads, seam, mark of the first pin, laser printing, solder on the pads. Kinds: leads at the sides, QFN, balls, resistor, capacitor, DIP, pin header. The dimensions are one line of text in the field `Body` of the footprint, and `ecad_casing::footprint` writes it when the height is known. `Marking` (or else `Value`) is printed on the part, `\n` starts a new line. Leads through the board count from the first pin, all others from the middle. Not drawn yet: diodes, coils, TO-220, SOT-223, connectors with a box; those keep the plain estimate of `space/src/made.rs`.
- `render3d`: wgpu. The board's face is put together per pixel from coverage, so it is sharp at any zoom. 24 pictures are averaged while nothing moves.
- App: `App::in_space()` says whether 3D is shown, the state is in `App.depth`. The selection is the shared `doc.selection`. A new command that only makes sense on the flat board goes into `Command::is_flat`, and then leaves 3D first. Code that flies the flat camera or draws marks must call `leave_space()` first.
- PR 61: works with OpenGL too (check with `WGPU_BACKEND=gl`). Do not use `sample_mask` in shaders, it is not valid there. If drawing fails, the app returns to the flat board with a message.

- The colour of the solder mask comes from the board's stackup (`space/src/look.rs`), green if it says nothing. A black one looked like bare copper until 2026-12-26. The named colours follow a photo of real boards, not KiCad's viewer. A new choice of layers keeps the colours and the finish.
- The dots under "Solder mask" in the 3D panel, or `ecad mask BOARD COLOR [-o FILE]`, set it (`Edit::set_mask_color` in `board/src/stackup.rs`). KiCad 11 writes that colour into the gerber job file. A list of layers that has only colours is no choice of layers (`has_chosen_stack`).

## Checks
- Mask: `cargo test --release -p ecad-render3d --test mask -- --nocapture` draws a board in seven colours and measures them.
- Positions: `kicad-cli pcb export glb --subst-models`, then `cargo run --release -p ecad-space --example against_kicad -- BOARD BOARD.glb ...`. 2,275 parts on 19 demo boards the same within 0.12 mm (2026-12-25). KiCad's export puts parts on the back about 0.09 mm lower than we do; accepted.
- Bodies: `cargo run --release -p ecad-space --example bodies -- BOARD.kicad_pcb`, then `shot3d` of that board. Look at the leads from close by after each change.
- Models: `--example look` in `solid`. 903 of 907 library models without loss.
- Pictures without a window: `cargo run --release -p ecad-render3d --example shot3d -- BOARD PICTURE.png [turn= tilt= zoom= at= fast flat choose=U1]`; of the app: example `shot` with the steps `alt key 3 up models`. In the cloud this needs `apt-get install mesa-vulkan-drivers`.
- Models are found with `KICAD10_3DMODEL_DIR` (KiCad's packages3D). The test `finds_moved_and_renamed_files` fails while such a variable is set.
- Always set CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16, or tests take over 10 minutes to build.

## Not done
Backdrills and countersinks, taking the board apart by layers, models renamed in newer KiCad libraries (DSUB). Runs on a real graphics card (RTX 3050, Vulkan, Wayland).
