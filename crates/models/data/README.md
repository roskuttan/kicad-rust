# The 3D models that are part of the program

`models.pack` has the 3D models of the KiCad libraries, by the KiCad library team and its
contributors, from <https://gitlab.com/kicad/libraries/kicad-packages3D>, commit
`4a6e8abdfbf6755da658a166776997053f93cb63` (2026-12-23).

They are licensed under [CC-BY-SA 4.0 with an exception for designs](LICENSE.md): what you design with
them is yours, without conditions. They were changed for this file: exact surfaces became triangles
that are at most 0.03 mm away from them, with points rounded to 0.002 mm.

To make it again from a newer checkout:

```sh
cargo run --release -p xtask --features pack -- models ../kicad-packages3D
```

Every model is taken out again and compared, triangle by triangle. Those that the program cannot
read are listed and left out.
