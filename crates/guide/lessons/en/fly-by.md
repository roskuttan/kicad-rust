# One line from chip to chip
short: Addresses and commands of DDR3 and newer memories pass one chip after the other and end in a resistor behind the last one.

```figure 320x100
box part 20,40 24,24 3
box part 90,20 24,24 3
box part 160,20 24,24 3
box part 230,20 24,24 3
line copper 3 44,52 290,52
line copper 3 102,44 102,52
line copper 3 172,44 172,52
line copper 3 242,44 242,52
line copper 3 290,40 290,64
flow accent 44,52 290,52
text center quiet 32,82 processor
text center quiet 172,82 memories
text center quiet 290,82 end
```

Each place where a track splits throws a part of the signal back. The echo runs to the other chips and spoils what they see there, even if the way they are on is perfect.

So the track passes close to each chip, with only a very short side way to its ball. At the end a resistor takes the signal in, so that nothing comes back. Each chip gets its commands a little later than the one before; the controller finds out by itself how much.

rule: Keep side ways below 2 mm. Put the resistors behind the last chip, not between two of them.

see: impedance, return-path
