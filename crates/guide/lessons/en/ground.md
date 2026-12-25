# Ground: the way back
short: Current always runs in a loop. Ground is the shared way back to the supply, and all voltages are measured from it.

```figure 320x110
battery 50,60
line wire 2 50,57 50,25 230,25 230,45
line wire 2 230,75 230,95 50,95 50,63
frame part 205,45 50,30 2
text center text 230,60 chip
flow accent 50,45 50,25 230,25 230,45
flow quiet 230,75 230,95 50,95 50,70
text center accent 140,14 there
text center quiet 140,84 and back
```

If two boards or devices exchange signals, their grounds must be connected too. Otherwise nobody knows what 0 and 1 mean.

On the board, ground is mostly not a track but a whole area of copper, because everything returns through it.

see: ground-plane, power
