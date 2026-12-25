# How warm a board gets
short: All power that goes into a board ends as heat. A few parts make most of it, and copper carries it away to where air can take it.

```figure 320x110
line copper 6 30,60 290,60
box part 130,44 60,18 3
flow warning 100,60 60,60
flow warning 220,60 260,60
flow warning 160,38 160,14
text center quiet 160,90 copper spreads it, air takes it
```

The part that gets warm is nearly always one that turns a voltage into a lower one, drives a motor or lights, or sends radio. What it loses is the voltage across it times its current: a linear regulator from 5 V to 3.3 V at 0.3 A turns half a watt into heat.

Heat leaves a small part through its pads. So the way to keep it cool is copper: a wide area at the pad, and vias to an area on the other side.

rule: In still air a board of 5 by 5 cm gets about 20 °C warmer for each watt, one of 10 by 10 cm about 5 °C. The place at a warm part gets much warmer than that.

Most chips can take 125 °C inside. A lithium battery should not be charged above 45 °C, so keep it away from warm parts.

The board under power shows where the heat goes. It takes the current of most chips from what is common for their kind, so tell it what you know better, such as the voltage at a connector.

see: power, current, ground-plane
