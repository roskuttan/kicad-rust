# Footprints: the part on the board
short: A symbol says what a part does. The footprint says what it needs on the board: pads to solder, holes, and its outline.

```figure 320x110
line part 2 30,55 44,55
line part 2 76,55 90,55
frame part 44,48 32,14 1
text center quiet 60,92 symbol
line quiet 1.5 110,55 140,55
line quiet 1.5 134,50 140,55 134,60
box copper 170,40 22,30 5
box copper 216,40 22,30 5
line silk 1.5 196,38 212,38
line silk 1.5 196,72 212,72
frame quiet 162,30 84,50 2
text center quiet 204,92 footprint
text left copper 262,48 pads
text left silk 262,64 outline
```

One part comes in many packages. A resistor can be 0603, which is 1.6 × 0.8 mm, or 0805 with 2.0 × 1.25 mm, or have long legs for holes. Take the one that you will buy.

rule: For soldering by hand, 0805 and larger is comfortable, 0603 works with practice. Smaller ones are for machines.

try: Select a part and press Shift P to choose a footprint with a picture.

see: update, courtyard
