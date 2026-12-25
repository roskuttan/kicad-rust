# Quiet tracks beside loud ones
short: When the voltage on a track jumps, it pulls its neighbours along a little. Most do not mind, but weak signals do.

```figure 320x118
line copper 5 20,30 300,30
line copper 5 20,44 300,44
line copper 5 20,88 300,88
text left text 24,14 loud
text left warning 24,60 weak, and too near
text left quiet 24,104 far enough
```

Two tracks side by side form a small capacitor. The longer they run together and the nearer they are, the more gets across.

Loud are the pin of a switching regulator that leads to its coil, which jumps by the whole supply, and clocks. Weak are the pins of a crystal, and the feedback of a regulator, which it steers by.

rule: Keep a weak track 2 mm away from loud ones, or put ground between them. With a ground layer right below, 1 mm is enough. Crossing is fine, running along is not.

see: crystal, return-path, ground-plane
