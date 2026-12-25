# Pins that are not connected
short: A pin with nothing on it is most often a forgotten wire. If it is meant to be free, a small cross says so to you, to others and to the checks.

```figure 320x80
frame part 60,15 60,50 2
line part 2 120,28 145,28
line part 2 120,52 145,52
line wire 2 145,28 200,28
dot error 145,52 4
frame part 215,15 60,50 2
line part 2 275,40 295,40
line accent 2 290,35 300,45
line accent 2 300,35 290,45
text left error 153,53 forgotten?
```

The data sheet says what an unused pin needs. Unused inputs of logic chips must often be tied to supply or ground, because an open input can flip by itself. Unused outputs can stay open.

try: Press {Unused} and click the end of a pin to mark it as unused.

see: net, outputs
