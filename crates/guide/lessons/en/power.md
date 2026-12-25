# Where the power comes in
short: Every chip needs a supply and a way back. Something on the board has to bring both: a connector, a battery or a regulator.

```figure 320x110
frame part 20,35 44,40 2
text center text 42,55 USB
frame part 130,35 60,40 2
text center text 160,50 regulator
text center quiet 160,64 5 V to 3.3 V
frame part 256,35 44,40 2
text center text 278,55 chip
line copper 3 64,45 130,45
line copper 3 190,45 256,45
flow accent 64,45 130,45
flow accent 190,45 256,45
line wire 2 42,75 42,95 278,95 278,75
line wire 2 160,75 160,95
flow quiet 278,95 42,95
text right quiet 314,95 GND
```

Look at the voltage that each part takes, in its data sheet under “recommended operating conditions”. A chip for 3.3 V can be destroyed by 5 V.

Supply symbols such as +5V and GND are names for nets: all symbols with the same name are joined, on every page.

rule: A linear regulator turns the voltage it takes away into heat: 5 V to 3.3 V at 0.5 A is 0.85 W, and that is already hot for a small part.

try: Press {Power} to place a supply or ground symbol.

see: ground, decoupling
