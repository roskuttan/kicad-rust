# Nets: what is connected
short: A net is everything that is joined by wires. All of its pins become one piece of copper on the board.

```figure 320x100
line wire 2 30,50 150,50 150,25 250,25
line wire 2 150,50 150,75 250,75
dot wire 150,50 3.5
resistor 60,50
frame part 250,15 40,20 2
frame part 250,65 40,20 2
text center quiet 60,32 R1
text left quiet 296,25 U1
text left quiet 296,75 U2
text center accent 190,50 one net
```

A net can have a name. Wires with the same label are joined, even without a line between them. That keeps a page free of long wires.

try: Click a wire and press N. The whole net lights up, on the schematic and on the board.

see: schematic, tracks
