# An area of copper for ground
short: Fill what is left of the board with copper on ground. Each part then has its way back right below it, and the board becomes quieter.

```figure 320x110
box back 20,20 280,70 6
line paper 13 50,75 130,75
line back 7 50,75 130,75
line copper 5 60,45 250,45
flow accent 60,40 250,40
flow quiet 250,51 60,51
dot copper 60,45 7
dot copper 250,45 7
text center text 160,28 signal
text center text 200,68 return, right below
text center quiet 160,103 back side filled with ground
```

Fast signals take their way back directly under the track. If a gap in the copper is in the way, the current makes a detour, and the loop works like an antenna.

rule: On two layers, put tracks on the front and keep the back as one whole area of ground, with as few and short cuts as you can.

try: On the board press P, choose GND and draw around the whole board.

see: ground, layers
