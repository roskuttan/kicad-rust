# Layers of a board
short: A board is a stack: a stiff sheet with copper on both sides, a coloured mask over the copper, and white print on top.

```figure 320x138
box silk 60,14 50,5 1
box mask 20,24 34,10 1
box mask 84,24 150,10 1
box copper 20,38 90,10 1
box copper 150,38 84,10 1
box board 20,52 214,34 2
box back 20,90 214,10 1
box mask 20,104 214,10 1
text left silk 246,16 silkscreen
text left mask 246,30 solder mask
text left copper 246,45 front copper
text left quiet 246,70 FR4, 1.6 mm
text left back 246,96 back copper
text left mask 246,110 solder mask
```

Tracks on the front and the back can cross each other. A via, a small hole with copper inside, joins them. Boards with four and more layers have more copper inside the sheet, mostly for ground and supply.

rule: Two layers are enough for most first boards. Four layers cost more, but make fast signals and dense boards much easier.

try: Press 1 for the front, 2 for the back, and Shift F to look from the other side.

see: via, mask, ground-plane
