# Board shapes

- A shape that a person wants wins over the layout we would choose. Without a wish the board stays a rectangle around its parts.
- Crate `ecad-outline`. `Form` is a shape with sizes: rectangle, rounded, circle, ring, L. It is written as one says it: `40x30 r3`, `circle 50`, `ring 60/20`, `L 60x40/30x20 r2 bottom left`. `find` recognises the shape of any board (10 of 19 KiCad demo boards, the others have one of their own), `put` draws another in its place. Holes in the board stay if they still lie on it, the rest is counted and said. `room` guesses how much the parts need: their courtyards times 1.6, close to what people used in the demos.
- Window (`shapes.rs`): key O, or "Shape and size" with the edge selected. Five pictures, sizes to type (Tab goes on), "Make room for the parts" if it is too small. It is shown on the board before it is taken, Enter takes it. It can still be pulled open with the mouse.
- What happens then depends on who made the board (`layers::made`): one that we made is made again in the new shape, parts and tracks too. On one where somebody worked, only the edge changes, and we say how many parts are outside.
- Commands: `ecad shape BOARD [SHAPE]` says or changes it, `ecad make SCHEMATIC --shape SHAPE` makes a board in it.
- An outline drawn on a new board doesn't mean that somebody began with it: `ecad_finish::is_open`. `ecad_update::wait` tells parts that still stand in their rows below the board from parts that a person placed.
- Checked: the blinker as circle 19, ring 40/12, L 34x26/17x10 r2 and 26x20 r4 has no errors in KiCad 11's `pcb drc`.
- A plain rectangle is one `gr_rect`. Round corners are lines and arcs, as older KiCad doesn't know them in a `gr_rect`.
- Next: outlines from STEP files of a case. `room` could give way to `ecad_arrange::fit`, which is more exact but slower.

## From a drawing of the case (DXF)
- Drop the file on the window, or press the sheet beside the five shapes. All closed lines are shown; a click takes one as the board, or cuts out or leaves out a hole. As a command: `ecad shape DRAWING` lists the lines, `ecad shape BOARD DRAWING --line N --gap MM --unit in` and `ecad make --shape DRAWING` use it.
- `dxf.rs` reads text and binary files: lines, arcs, circles, polylines with bulges, ellipses, splines, blocks in blocks, mirrored planes. Words, dimensions, hatches and hidden layers are left out.
- `plan.rs` finds the closed lines: ends within 0.02 mm meet, gaps up to 0.5 mm are closed if both ends are loose, lines that close nothing are left out, and all of that is said.
- Which line is the board: one on a layer that says so (`edge`, `outline`, `pcb` ...), else the inside of a wall if two lines run around each other (then with a gap of 0.5 mm), else the largest that is no sheet of paper. Holes are the lines directly within it.
- The unit is what the drawing says, unless the board would be a speck or as large as a house. Then it is guessed, and the panel says so; a click takes the next unit.
- `inset.rs` makes the board smaller by the gap and keeps straight lines and the centres of arcs. `fit.rs` turns curves into arcs that are off by 1 µm at most: with 3 µm KiCad 11 finds the copper beside an ellipse too near the edge.
- A drawing has all holes, so old ones that are not in it go, and that is said.
- Checked: of 19 KiCad demo boards, 18 come back from KiCad's own DXF with the same area to 0.001 mm² (example `outlines`); the 19th, `constraints`, is not closed on its board either. 1336 drawings of LibreCAD's library are read without a crash, 1045 have something closed. Not tried: files of SolidWorks, Fusion or AutoCAD, and the file dialog in a real window.
