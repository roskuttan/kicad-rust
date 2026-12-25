# A crystal close to its chip
short: A crystal keeps the beat for a chip. Its signal is weak, so the way to the chip should be as short as it can be.

```figure 320x120
frame part 24,28 88,68 6
text center text 68,62 chip
line copper 4 112,48 190,48
line copper 4 112,76 190,76
frame accent 190,36 46,52 6
text center accent 213,62 12M
line copper 4 236,48 268,48
line copper 4 236,76 268,76
dot quiet 268,48 5
dot quiet 268,76 5
text center quiet 254,106 two capacitors
```

The chip pushes a little, the crystal swings, and the chip listens. Long tracks between them catch noise from around, and the beat gets restless. They also send some of the beat out as radio waves.

rule: Within 10 mm of the chip, the two small capacitors right beside the crystal, and no other tracks between or below them.

Put the crystal down right after the chip, before all other small parts, so that the place is still free.

see: placement, noise, decoupling
