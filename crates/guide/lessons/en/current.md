# How much a track can carry
short: A track gets warm from the current in it, and some of the voltage is lost on the way. Both get less the wider it is.

```figure 320x110
line copper 22 20,46 120,46
line warning 6 120,46 200,46
line copper 22 200,46 300,46
flow paper 20,46 300,46
text center quiet 70,84 stays cool
text center text 160,84 gets warm here
text center quiet 250,84 stays cool
```

Copper is only 35 µm thick on an ordinary board, thinner than a sheet of paper, and often half of that on inner layers. So for a lot of current it has to be wide.

A short thin piece at a pad does no harm, because the wide copper on both sides takes its heat away. A long one gets as warm as it can.

rule: At 10 °C warmer than the board, an outer track carries 1 A with 0.3 mm, 2 A with 1 mm and 3 A with 2 mm. From there on, pour an area of copper instead.

Only the first part of a supply carries all of its current. Behind each branch it is less, and tracks to a single chip can be thin.

see: tracks, power, ground-plane
