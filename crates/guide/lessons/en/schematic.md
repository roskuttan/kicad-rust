# What a schematic is
short: It says which parts there are and what is connected to what. Where things stand on the page does not matter for the board, so draw it so that it reads well.

```figure 320x110
line wire 2 40,75 40,35 280,35 280,75
line wire 2 40,75 40,90 280,90 280,75
flow accent 40,60 40,35 280,35 280,90 40,90 40,66
battery 40,63
resistor 130,35
led 210,35
text center quiet 130,20 R1 330
text left quiet 226,20 D1 LED
```

Each symbol stands for a part, each line for a connection. Two lines that end on each other are joined. Two lines that cross are not, unless there is a dot.

rule: Let signals run from left to right, supply at the top and ground at the bottom. Others can then read your page at a glance.

try: Press {Part} to search for a part, {Wire} to draw a wire.

see: net, power, led
