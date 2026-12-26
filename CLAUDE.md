# Falkonda: start here

The app is called Falkonda where people see it (`ecad_app::NAME`); the command `ecad`, the crates, folders
and files keep their names. A native port of KiCad to Rust, with features KiCad and Altium don't have. `README.md` lists all crates
and commands. The notes in `docs/notes/` hold what the code doesn't say: state, decisions, traps, and how
each part is checked. Read the note of an area before you touch it.

The notes were written on 2026-12-25 and can lag behind the code. Look at `git log` and at the open
branches (`git branch -r`) before you start something that a note calls "next".

## Goals

- One step from a schematic to a finished board, ready for the factory.
- The best autorouter and part placement there is, without a language model and with almost no setup.
- Easy enough for a beginner, complete enough for industry. Easy never means fewer features.
- Everything works both in the window and as a command (`ecad ...`), on the same engine.
- Native and very fast. Open source only.

## Rules

- Rust for everything, scripts included.
- The parsed file is the source of truth. What we don't understand is kept and written back.
- Check every part against the real KiCad 11 (`ecad-compare`), and report numbers honestly, also bad ones.
- Merge a pull request without asking when it is complete and its tests pass. Take main in with
  `git merge`, and look at `git diff origin/main --stat` before each pull request.
- Push after each step, also unfinished work, to your own branch.
- This repository is public: no personal details in commits, pull requests or notes.
- Don't run `cargo fmt` on the whole repository: it reformats files laid out by hand. Format one crate at a
  time, only where its note says so.
- Read `crates/app/DESIGN.md` before you draw any screen.
- **When a step is done, bring the note of its area up to date in the same pull request.**

## Build and test

```sh
export CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16   # or builds take very long
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0                          # or target/ grows to 36 GB
cargo test -p ecad-board      # one crate at a time
cargo run --release -p ecad-app -- project.kicad_pro
```

Pictures of the window without a screen: example `shot` of `ecad-app`, needs `mesa-vulkan-drivers`.
How to get a KiCad 11 to compare with: [build-kicad-11](docs/notes/build-kicad-11.md).

## Notes

| Area | Note |
| --- | --- |
| Layout of the code, editing boards and schematics | [port-architecture](docs/notes/port-architecture.md) |
| The window | [app-window](docs/notes/app-window.md), [guided-path](docs/notes/guided-path.md) |
| Schematics | [schematic-parts](docs/notes/schematic-parts.md), [neat-schematics](docs/notes/neat-schematics.md), [electrical-checks](docs/notes/electrical-checks.md), [assembly-variants](docs/notes/assembly-variants.md) |
| Rules, copper fills, design checks | [design-rules](docs/notes/design-rules.md), [isolation](docs/notes/isolation.md), [design-checks](docs/notes/design-checks.md), [repairs](docs/notes/repairs.md), [printed-names](docs/notes/printed-names.md) |
| Placing and routing | [part-placement](docs/notes/part-placement.md), [board-shapes](docs/notes/board-shapes.md), [whole-boards](docs/notes/whole-boards.md), [layouts](docs/notes/layouts.md), [fixed-places](docs/notes/fixed-places.md), [autorouter](docs/notes/autorouter.md), [autorouter-tests](docs/notes/autorouter-tests.md), [router](docs/notes/router.md), [length-tuning](docs/notes/length-tuning.md) |
| Signals, power, EMC | [signal-guide](docs/notes/signal-guide.md), [fast-signals](docs/notes/fast-signals.md), [signal-eyes](docs/notes/signal-eyes.md), [antennas](docs/notes/antennas.md), [noise](docs/notes/noise.md), [stackups](docs/notes/stackups.md) |
| Simulation | [simulation](docs/notes/simulation.md), [board-simulation](docs/notes/board-simulation.md), [processors](docs/notes/processors.md), [esp32](docs/notes/esp32.md), [python](docs/notes/python.md), [wifi](docs/notes/wifi.md), [devices](docs/notes/devices.md), [chips-by-pins](docs/notes/chips-by-pins.md), [motors](docs/notes/motors.md) |
| Libraries | [part-library](docs/notes/part-library.md), [datasheets](docs/notes/datasheets.md) |
| Files of other programs and old KiCad | [importers](docs/notes/importers.md), [allegro-format](docs/notes/allegro-format.md), [pads-format](docs/notes/pads-format.md), [easyeda-import](docs/notes/easyeda-import.md), [easyeda-pro-format](docs/notes/easyeda-pro-format.md), [old-kicad-files](docs/notes/old-kicad-files.md) |
| Factory files, PDF | [schematic-to-factory](docs/notes/schematic-to-factory.md), [fabrication-output](docs/notes/fabrication-output.md) |
| 3D | [board-3d](docs/notes/board-3d.md) |
| Scripts | [scripting](docs/notes/scripting.md) |

## In work and next

| Area | Next |
| --- | --- |
| Design checks | Teardrops switched on and off by a command and in the window (in work); then refill of only some zones |
| Autorouter | Pairs in the best way (in work), no fast tracks over gaps in the ground, fewer rounds on full boards, 12-layer boards, graphics card, blind vias, numbers against other routers |
| Placement | Vias in pads and buried vias for very small boards, names placed alike in equal circuits, vme-wren again once the router is faster |
| Router | Whole buses at once when a big chip moves; blind and buried vias where pads are led out |
| Fast signals | Results shown on the running board (next), antennas on boards under 0.8 mm |
| Simulation | Doom on the ESP32-C6 (in work), its Bluetooth, then the other ESP32; seven-segment digits, more speed where motors are switched quickly, more analog switches, converters and LED drivers, models from chip makers; STM32F4, RP2040, nRF52 (ATmega328P, STM32F103 and ESP32-C6 run) and ready modules; tolerances, static discharge, lost voltage in colours, digital parts of SPICE |
| Importers | The rest of PADS (its own files, schematics, libraries), then others by use; STEP out |
| Factory files | IPC-2581, ODB++, searchable text on boards |
| Window | Where the current of a fast signal flows |
| Not started | Factory check with panels and cost, compare two versions of a design, several people on one board (on a server people run themselves), several boards in one project, rigid-flex, test and bring-up helper |
| Never tried | Windows, macOS |
