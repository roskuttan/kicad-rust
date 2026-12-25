# Good placement is most of the work
short: Put parts that are connected close together. If the placement is good, the tracks are short and nearly draw themselves.

```figure 320x116
frame quiet 10,10 145,90 6
frame part 25,25 26,18 2
frame part 110,68 26,18 2
frame part 108,24 26,18 2
line warning 1.2 38,34 123,77
line warning 1.2 121,33 38,34
line warning 1.2 121,33 60,85
frame part 45,76 26,18 2
frame quiet 165,10 145,90 6
frame part 180,45 26,18 2
frame part 224,30 26,18 2
frame part 224,60 26,18 2
frame part 268,45 26,18 2
line accent 1.2 206,54 224,39
line accent 1.2 206,54 224,69
line accent 1.2 250,39 268,54
text center quiet 82,110 long and crossed
text center quiet 238,110 short and clear
```

Start with what must be at one place: connectors at the edge, screw holes, buttons and lamps. Then the main chip, then what belongs to it, such as its capacitors and its crystal, right next to its pins. Everything else follows the thin lines.

Turn a part before you give up on it. A quarter turn often untangles its lines.

try: Click a part, then drag it. Press {Turn} while you hold it to rotate it.

see: decoupling, courtyard, tracks
