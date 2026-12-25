# Scripts for boards

Python syntax: `=`, `def`, `for`, `while`, `if`, lists, f-strings, `print`, `assert`; no imports,
classes or dicts. A line with only a value prints it. A result that nothing uses is an error.

A script runs as a whole: with a mistake nothing changes, otherwise it is one step to undo. A
comment in the first line names that step. The board keeps everything; variables end with the
script.

mm and degrees. **x is right, y is up**, angles are counterclockwise. The origin is the board's drill
origin, or the lower left corner of the page. Look at `board.box` before placing anything. A point is
`[x,y]`, a box `[x0,y0,x1,y1]`.

```kern
# Place the LEDs in a row
[x0,y0,x1,y1]=board.box
leds=parts("D*",value="red")
for i,d in enumerate(leds):
    d.at(x0+5+4*i,y1-3,rot=90)
    track(d.pad(1),d.pad(1).at+[0,-2],w=0.3)
print(len(leds),"placed")
overlaps()
missing("GND")
```

**One rule**: a word without arguments reads, with arguments it sets. `u.at` is a point, `u.at(10,20)`
moves the part there. Setting gives the thing back, so it goes on: `u.at(10,20).side("back").lock()`.

**Find** `part("U1")`; `parts("R*",side="back",value="10k",net="GND")`, every argument optional, `*` and
`?` in patterns; `net("GND")` must exist, or `net("NEW",new=True)`; `nets("*USB*")`; `tracks(net,layer=)`
`vias(net)` `zones(net,layer=)` `drawings(layer=)` `labels(layer=)`; `selected` is what is selected in
the window, `parts(selected)` only the parts in it. Wherever a net is wanted, its name does.

**Board** `board` alone prints a summary; `board.box` `board.size` `board.outline` (a 2D shape)
`board.layers` (copper, front to back).

**Checks** `missing(net)`: connections still to make, as `[a,b,mm]`, shortest first. `overlaps()`: pairs
of parts whose courtyards overlap. A part alone in a line prints all about it.

**Part** `.at(x,y,rot=)` also takes a point or another thing; `.at(x=5)` keeps y. `.move(dx,dy)` and
`.turn(deg)` are relative, `.rot(deg)` absolute. `.side("back")` `.flip()` `.lock()` `.lock(False)`
`.locked` `.ref` `.value` `.field("MPN")` `.set("MPN","X1")` `.footprint` `.pads` `.pad("A1")` `.nets`
`.labels` `.box` `.size` `.courtyard` `.delete()`. New: `add("Resistor_SMD:R_0603_1608Metric","R?",x,y)`
with `rot=`, `side=`, `value=`; `R?` takes the next number; `footprints("*R_0603*")` searches the
libraries.

**Pad** `.at` `.net` `.number` `.part` `.size` `.box` `.rot` `.layers` `.name`; `.net("GND")` connects it.

**Net** `.pads` `.parts` `.tracks` `.vias` `.zones` `.missing` `.length` `.class` `.name`, and from its class
`.w` (track width), `.clearance`, `.via` as `[d,drill]`.

**Copper** `track(a,b,c,...)` goes straight from point to point. Points are `[x,y]`, pads or vias, or
one `path(...)` with curves. Net, layer and width come from the pads and the net class, or `net=`
`layer=` `w=`. It gives a list. `via([x,y],net="GND",d=,drill=)`. Change layers:

```kern
# Cross under on the back
u,j=part("U1").pad(3),part("J1").pad(2)
a,b=u.at+[2,0],j.at-[2,0]
track(u,a)
v,w=via(a,net=u.net),via(b,net=u.net)
track(v,w,layer="B.Cu")
track(w,j)
```

Track: `.w` `.layer` `.net` `.ends` `.length` `.box`. Via: `.at` `.d` `.drill` `.net`. All of them, zones
and drawings too: `.move` `.delete()` `.layers` `.name`; `delete(a,list,...)` deletes many.

**Shapes** are the 2D ones of the language: `rect(w,h,r=)` around the origin or `rect([x0,y0],[x1,y1])`,
`circle(r)`, `poly([x,y],...,r=)`, `slot(w,h)`, `ngon(n,r=)`, `hull(...)`; `+` `-` `&`; `.at(x,y)` moves by that
much, `.rotate(Z,deg)`, `.offset(d)`, `.fillet(r)`. Points: `grid(nx,ny,dx,dy)` `ring(n,r)`.

```kern
# A new outline with copper to its edge
shape=rect([50,60],[110,100],r=3)
edge(shape)
zone(shape.offset(-0.5),"GND",layer=["F.Cu","B.Cu"])
keepout(circle(4).at(60,70),no=["tracks","vias","copper"])
for p in [[54,64],[106,64],[106,96],[54,96]]: draw(circle(1.6).at(p),layer="Edge.Cuts")
text("v1.2",80,62,size=1.5)
```

`edge(shape)` replaces the whole outline. `zone(shape,net,layer=,priority=,clearance=,w=,name=)`, `w` is its
thinnest copper; `.outline` `.priority`. Zones are not filled by scripts. `keepout(shape,layer=,no=,name=)`,
`no` is any of `tracks` `vias` `pads` `copper` `parts`. `draw(shape or path,layer=,w=,fill=)`, silkscreen
without `layer=`. `text("..",x,y,size=,layer=,rot=)`; labels have `.text` `.at` `.rot` `.turn` `.size` `.layer`.

Layers: `F.Cu` `In1.Cu` `B.Cu` `F.SilkS` `B.SilkS` `F.Mask` `F.Fab` `F.CrtYd` `Edge.Cuts` and so on, always
in quotes, as are `"front"` and `"back"`.

**Good habits** Look first, with short scripts that only print. Change little at a time, then check
with `overlaps()` and `missing()`. Compute places from boxes and pads, not from guesses:
`b.at(a.box[2]+0.5+b.size[0]/2,a.at[1])` puts b beside a.
