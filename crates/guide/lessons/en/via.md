# Vias: from one side to the other
short: A via is a small hole with copper on its wall. It takes a track from the front to the back, so that it can pass under others.

```figure 320x96
box copper 20,28 130,9 1
box board 20,37 280,30 0
box back 140,67 160,9 1
box paper 146,26 10,52 0
box copper 140,28 6,48 1
box copper 156,28 6,48 1
flow accent 24,24 143,24 143,72 296,72
text left copper 22,14 front
text right back 298,88 back
```

Each via costs a little room on both sides, but no money. Use them freely for ordinary signals. Supplies with much current want several next to each other.

rule: 0.3 mm hole and 0.6 mm copper is made everywhere at no extra cost, and carries about 1 A.

A fast signal that changes layers wants a ground via close by, so that its way back can change over as well.

see: layers, tracks, return-path
