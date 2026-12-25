# The right width for fast signals
short: A fast signal runs along its track like a wave. Where the track suddenly gets wider or thinner, part of the wave bounces back and disturbs what comes next.

```figure 320x96
line copper 5 20,46 130,46
line copper 18 130,46 200,46
line copper 5 200,46 300,46
flow accent 20,46 300,46
flow warning 130,64 20,64
text center text 72,30 50 Ω
text center text 165,26 25 Ω
text center text 252,30 50 Ω
text center quiet 78,84 part of it bounces back
```

What counts is called impedance and is given in ohms. It comes from the width of the track, from how far the ground below is away, and from what is in between. It is not the resistance that a meter shows.

Chips and cables are made for a certain value: mostly 50 Ω for one track, 90 Ω for the pair of USB, and 100 Ω for the pairs of Ethernet and HDMI.

rule: This matters on long tracks only. A signal that switches within 1 ns notices it from about 25 mm on, one that takes 5 ns from about 130 mm on.

The width for your board is worked out from its layers. If the maker of the board uses other thicknesses, it changes, so fill in the layers as the maker lists them.

see: return-path, pairs, layers
