# Board shapes

- A shape that a person wants wins over the layout we would choose. Without a wish the board stays a rectangle around its parts.
- Crate `ecad-outline`. `Form` is a shape with sizes: rectangle, rounded, circle, ring, L. It is written as one says it: `40x30 r3`, `circle 50`, `ring 60/20`, `L 60x40/30x20 r2 bottom left`. `find` recognises the shape of any board (10 of 19 KiCad demo boards, the others have one of their own), `put` draws another in its place. Holes in the board stay if they still lie on it, the rest is counted and said. `room` guesses how much the parts need: their courtyards times 1.6, close to what people used in the demos.
- Window (`shapes.rs`): key O, or "Shape and size" with the edge selected. Five pictures, sizes to type (Tab goes on), "Make room for the parts" if it is too small. It is shown on the board before it is taken, Enter takes it. It can still be pulled open with the mouse.
- What happens then depends on who made the board (`layers::made`): one that we made is made again in the new shape, parts and tracks too. On one where somebody worked, only the edge changes, and we say how many parts are outside.
- Commands: `ecad shape BOARD [SHAPE]` says or changes it, `ecad make SCHEMATIC --shape SHAPE` makes a board in it.
- An outline drawn on a new board doesn't mean that somebody began with it: `ecad_finish::is_open`. `ecad_update::wait` tells parts that still stand in their rows below the board from parts that a person placed.
- Checked: the blinker as circle 19, ring 40/12, L 34x26/17x10 r2 and 26x20 r4 has no errors in KiCad 11's `pcb drc`.
- A plain rectangle is one `gr_rect`. Round corners are lines and arcs, as older KiCad doesn't know them in a `gr_rect`.
- Next: an outline from a drawing of the case (DXF), then STEP. Placement that uses round shapes well, and says how much an outline must grow, is in work elsewhere.
