# Tracks: wires made of copper
short: A track connects pads. Keep it short, wide enough for its current, and away from other copper.

```figure 320x100
dot copper 40,65 9
dot copper 280,35 9
line copper 7 40,65 180,65 210,35 280,35
dot paper 40,65 4
dot paper 280,35 4
flow accent 40,65 180,65 210,35 280,35
line quiet 1 120,56 120,74
text center quiet 120,86 width
```

The width decides how much current a track can carry before it gets warm. Signals carry next to nothing, supplies and motors do.

rule: On ordinary copper of 35 µm, 0.25 mm is fine for signals and up to about 0.5 A. Take 0.5 mm for 1 A, 1 mm for 2 A, or wider if there is room.

Bends of 45° are usual because they keep things compact. A square corner does no harm at ordinary speeds.

see: via, ground-plane, placement
