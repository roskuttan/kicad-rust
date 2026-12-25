# Why an LED needs a resistor
short: An LED does not limit its own current. Without a resistor in line it takes far too much and burns out.

```figure 320x118
line wire 2 40,75 40,35 280,35 280,100 40,100 40,75
flow accent 40,60 40,35 280,35 280,100 40,100 40,68
battery 40,64
resistor 120,35
led 210,35
text left quiet 62,65 5 V
text center text 120,16 3 V left here
text center quiet 212,58 2 V used here
```

A red LED takes about 2 V whatever the current is. The rest of the supply falls on the resistor, and that sets the current: current = rest ÷ resistance. With 5 V and 330 Ω that is 3 V ÷ 330 Ω = 9 mA, bright enough and safe.

rule: Up to 20 mA is usual for small LEDs, and 2 to 10 mA is plenty for a lamp that only shows something. Blue and white ones take about 3 V.

The LED only works one way round. Current goes in at A (anode) and out at K (cathode), where the symbol has its bar.

see: value, power
