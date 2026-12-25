# The way back
short: Every signal sends a current back to where it came from. A fast one comes back in the copper right below its track, so this copper should have no gaps there.

```figure 320x118
box back 20,12 280,88 4
box paper 154,12 12,62 0
line copper 6 50,40 270,40
flow accent 50,40 270,40
flow warning 270,48 172,48 172,84 148,84 148,48 50,48
dot copper 50,40 8
dot copper 270,40 8
text center text 100,28 signal
text center text 222,80 the way back
text center quiet 160,112 a gap in the ground below
```

With a gap in the way, the current has to walk around it. Signal and way back then form a loop, and a loop is an antenna: it sends noise out and picks noise up. The signal itself is held up too, and part of it bounces back.

The same happens where a track changes to a layer with another area of ground below it. The way back has to change over as well, and it needs a via to do so.

```figure 320x104
box board 20,20 280,64 0
line copper 5 30,18 160,18
line back 4 30,38 290,38
line back 4 30,66 290,66
line copper 5 160,86 290,86
box paper 152,34 16,36 0
line copper 5 160,18 160,86
line back 5 188,38 188,66
flow accent 30,18 160,18 160,86 290,86
flow warning 290,66 188,66 188,38 30,38
text left text 206,53 ground via
text right quiet 146,53 ground layers
```

rule: Lead fast tracks around gaps. Where one changes layers, put a ground via beside it, the closer the better.

Slow signals, such as buttons, LEDs and most sensors, don't care. That is why there is no tip about them.

see: ground-plane, via, impedance
