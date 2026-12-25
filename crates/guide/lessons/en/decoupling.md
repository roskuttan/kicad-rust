# Small capacitors next to chips
short: A chip takes its current in very short bursts. A capacitor right at its supply pin delivers them, because the supply itself is too far away.

```figure 320x112
frame part 190,25 90,62 3
text center text 235,56 chip
box copper 178,34 12,8 1
box back 178,70 12,8 1
box copper 128,34 20,10 2
box copper 128,68 20,10 2
frame part 124,30 28,52 2
line copper 4 148,38 180,38
line back 4 148,74 180,74
line copper 4 20,38 128,38
flow accent 180,74 138,74 138,38 180,38
text center quiet 72,26 from the supply
text center quiet 138,98 100n
```

The shorter the way from pin to capacitor and back to ground, the better it works. That matters more than its exact value. On boards with whole layers for supply and ground it can be farther away, because those lead the current there with next to no delay.

rule: One capacitor of 100 nF for each supply pin of each chip, within 2 to 3 mm, and one of about 10 µF where the supply comes in.

see: power, ground-plane, placement
