# Values: 10k, 100n, 4k7
short: The value says which part to buy and solder. 10k is 10,000 ohms, 100n is 100 nanofarads.

```figure 320x86
text left quiet 10,14 p
text left quiet 50,14 n
text left quiet 90,14 u
text left quiet 130,14 m
text left quiet 210,14 k
text left quiet 250,14 M
line quiet 1 10,30 310,30
text left text 10,46 10⁻¹²
text left text 50,46 10⁻⁹
text left text 90,46 10⁻⁶
text left text 130,46 10⁻³
text left text 170,46 1
text left text 210,46 1,000
text left text 250,46 1,000,000
text left accent 10,72 4k7 = 4.7 k = 4,700
```

A letter in place of the point cannot get lost in a bad copy, so 4k7 is common for 4.7k.

rule: Parts come in fixed steps, for resistors 10, 12, 15, 18, 22, 27, 33, 39, 47, 56, 68, 82 and so on. Take the nearest one.

try: Select a part and press V to change its value.

see: led, decoupling
