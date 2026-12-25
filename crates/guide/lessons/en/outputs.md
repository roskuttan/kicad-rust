# Outputs must not fight
short: Only one part at a time may drive a net. If one output says high and another says low, a large current runs through both.

```figure 320x90
frame part 20,25 60,40 2
frame part 240,25 60,40 2
text center text 50,45 high
text center text 270,45 low
line wire 2 80,45 240,45
flow error 80,45 240,45
text center error 160,28 short circuit
```

Two kinds of outputs may share a net. Open collector or open drain outputs only pull down, and a resistor pulls up, as on an I²C bus. Three-state outputs can let go, as long as the design makes sure that only one is active.

see: net, open-pin
