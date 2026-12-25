# Scripts for schematics

Python syntax: `=`, `def`, `for`, `while`, `if`, lists, f-strings, `print`, `assert`; no imports,
classes or dicts. A line with only a value prints it. A result that nothing uses is an error.

A script runs as a whole: with a mistake nothing changes, otherwise it is one step to undo, also over
several sheets. A comment in the first line names that step. Variables end with the script.

**Count in grid steps** of 1.27 mm (50 mil), not in mm: then all pins stand on whole numbers. **x is
right, y is up**, from the lower left corner of the page; A4 is 233 x 165 steps. A point is `[x,y]`, a
box `[x0,y0,x1,y1]`. Parts stand at 0, 90, 180 or 270 degrees, counterclockwise.

```kern
# Add a sensor with its pull-ups
u=add("My:Sensor","U?",60,80)
a=add("Device:R","R?",80,95,value="4k7")
b=add("Device:R","R?",86,95,value="4k7")
wire(u.pin("SDA"),a.pin(2))
wire(u.pin("SCL"),b.pin(2))
power("+3V3",a.pin(1),b.pin(1),u.pin("VDD"))
power("GND",u.pin("GND"))
label("SDA",u.pin("SDA"))
nc(u.pin("RST"))
u
unconnected()
overlaps()
```

**One rule**: a word without arguments reads, with arguments it sets. `u.at` is a point, `u.at(10,20)`
moves the part there. Setting gives the thing back, so it goes on: `u.at(10,20).rot(90).value("X")`.

**Find** `part("U1")`, `part("U1B")` for one unit; `parts("R*",value="10k",lib="Device:*",net="GND",sheet="/")`,
every argument optional, `*` and `?` in patterns; `net("GND")`; `nets("*USB*")`; `wires(net=)`
`labels("SDA*")` `texts()`; `symbols("*LM358*")` searches the libraries; `selected` is what is selected
in the window, `parts(selected)` only the parts in it. Wherever a net is wanted, its name does.

**Part** `add("Library:Name","R?",x,y,rot=,mirror=,value=,footprint=,unit=)`; `R?` takes the next number.
`.at(x,y,rot=)` also takes a point or a pin; `.at(x=5)` keeps y. `.move(dx,dy)` and `.turn(deg)` are
relative, `.rot(deg)` and `.mirror(True)` absolute. **Its wires follow**, and it stays connected as it was.
`.ref` `.value` `.footprint` `.field("MPN")` `.set("MPN","X1")` `.dnp(True)` do not populate, `.bom(False)` not in
the parts list, `.lib` `.unit` `.units` `.sheet` `.pins` `.pin(1)` `.nets` `.box` `.size` `.delete()`.

**Pin** by number, or by name if only one has it: `u.pin("SDA")`; `u.pins("GND*")` finds all. `.at`, `.out`
is the way that a wire leaves, as `[1,0]` for right; `.name` `.number` `.kind` `.part` `.net` `.nc`.

**Connect** `wire(a,b)` finds its own way around parts and other nets. With points between them it goes
straight from one to the next: `wire(a,[70,82],b)`. `label("SDA",a,b)` connects by name on one sheet, and
`kind="global"` on all sheets; `kind="hier"` meets the pin of that name on the sheet's box. On a pin, a
label gets a short wire. `power("GND",a,b)` puts a power symbol at each. `nc(pin)` says that a pin stays
open. Wires that meet get their junctions, and lose them, by themselves.

Few parts in a row: wires. Buses, far apart, on other sheets: labels.

**Net** `.pins` `.parts` `.wires` `.labels` `.name`. **Wire** `.ends` `.net`. **Label** `.text` `.kind` `.net` `.name`. A
label or a note has `.text("..")` `.at(x,y)` `.move(dx,dy)` `.rot` `.delete()`. `text("Set to 5 V",x,y,size=2)`, size
in mm, writes a note. `delete(a,list,...)` deletes many things.

**Sheets** `sheets()`; `sheet()` is the one that new things go on, at first the top one; `on("Power")`
chooses another for the rest of the script. `.name` `.number` `.size` `.box` is what is drawn on, `.parts` `.sheets` below it, `.pins` of its box.

```kern
# Give each supply pin its capacitor
u=part("U1")
[x0,y0,x1,y1]=sheet().box
for i,p in enumerate(u.pins("VDD*")):
    c=add("Device:C","C?",x1+8+8*i,y0+6,value="100n")
    wire(p,c.pin(1))
    power("GND",c.pin(2))
print(net("+3V3").pins)
```

**Checks** `unconnected()`: pins that nothing else is connected to, also when they have a label that no
other pin has. `overlaps()`: pairs of parts on top of each other. A thing alone in a line prints all
about it.

**Good habits** Look first, with short scripts that only print: `sheet()`, `parts()`, then
`part("U1").pins`. Leave room: 8 steps between small parts, 20 around a chip. Put inputs left, outputs
right, supplies up, grounds down. Afterwards read `net("..").pins`, `unconnected()` and `overlaps()`.
