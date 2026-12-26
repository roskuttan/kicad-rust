# The board's edge
short: The manufacturer cuts the board along the lines on the layer Edge.Cuts. They must go all the way around without a gap.

```figure 320x110
box mask 60,20 200,70 10
frame warning 60,20 200,70 10
dot paper 74,34 5
dot paper 246,34 5
dot paper 74,76 5
dot paper 246,76 5
text center text 160,55 50 × 20 mm
text center quiet 160,103 holes for screws, 3.2 mm for M3
```

Any shape works, also round ones, and closed shapes inside are cut out. If the board goes into a case, start from the case: its size, the screws, and where the connectors must be.

rule: Keep copper at least 0.3 mm from the edge, and parts about 1 mm or more. Round corners are free and do not scratch.

try: Press {Outline} to choose a shape and type its size.

see: layers, placement
