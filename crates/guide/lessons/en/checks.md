# Checks before you order
short: The program compares the board with the schematic and with what a manufacturer can make. An error found here costs a click, one found later costs a week.

```figure 320x84
line copper 8 40,30 130,30
line copper 8 40,44 130,44
line error 1.5 85,34 85,40
text left error 142,37 too close
box copper 220,24 40,26 4
frame accent 212,16 56,42 3
text center quiet 240,74 room around it is fine
```

The most common finds are copper too close to other copper, connections that are missing, and parts too near to the edge.

rule: 0.2 mm for tracks and gaps is made everywhere at the lowest price, 0.15 mm by most.

A check cannot know what you want. It does not see that a connector is the wrong way round. Print the board on paper at full size and lay the parts on it. That finds what no program can.

see: tracks, courtyard, files
