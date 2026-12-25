# Two tracks for one signal
short: USB, Ethernet and HDMI send a signal over two tracks at once, one always the opposite of the other. Keep the two side by side and equally long, from end to end.

```figure 320x100
line copper 4 20,34 120,34 140,44 300,44
line copper 4 20,66 120,66 140,56 300,56
flow accent 20,34 120,34 140,44 300,44
flow accent 300,56 140,56 120,66 20,66
dot copper 20,34 7
dot copper 20,66 7
text left text 34,20 plus
text left text 34,84 minus
text center quiet 220,76 same width, same gap
```

The receiver looks only at the difference between the two. Noise from outside hits both alike and cancels out, and so does most of what the pair itself sends out.

This works as long as both halves arrive together. If one track is longer, its half comes late, and for a moment they no longer cancel out. A small wiggle in the shorter track makes up for it, best near the place where the difference came about.

```figure 320x70
line copper 4 20,46 90,46 96,34 108,34 114,46 126,46 132,34 144,34 150,46 300,46
line copper 4 20,56 300,56
text center quiet 200,20 a wiggle makes up the length
```

rule: Width and gap together give the impedance, so keep both the same all the way. Pull the tracks apart only right at the pads.

see: impedance, return-path
