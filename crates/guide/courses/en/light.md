# Light an LED
short: Your first board: a connector, a resistor and a lamp. From an empty page to files that you can order.
minutes: 15
level: 1

```figure 132x88
box board 4,4 124,80 6
line copper 3 24,30 24,18 50,18
line copper 3 78,18 100,18 100,36
line copper 3 24,54 24,70 100,70 100,52
flow warning 24,30 24,18 100,18 100,70 24,70 24,54
frame silk 14,20 20,44 2
dot metal 24,30 6
dot paper 24,30 2.5
dot metal 24,54 6
dot paper 24,54 2.5
box metal 46,13 8,10 1
box metal 74,13 8,10 1
frame silk 52,12 24,12 1
dot error 100,44 12
dot warning 100,44 6
text center silk 64,33 R1
text center silk 64,54 LED
```

## Put down an LED
goal: part Device:LED*
do: place LED
lesson: schematic
Press {Part}, or the button here, and search for LED. Click on the page to put it down. Esc puts a tool away.

## Add a resistor
goal: part Device:R|Device:R_US|Device:R_Small*
do: place R
lesson: led
It keeps the LED from burning out. Put it beside the LED. R rotates it while it hangs on the pointer.

## Add a connector for the power
goal: part Connector*:*01x02*|Device:Battery*
do: place Conn_01x02_Pin
lesson: power
Two pins are enough: one for plus, one for minus. A pin header, a screw terminal or a battery will do.

## Wire plus to the resistor
goal: joined Connector*:*|Device:Battery*.* Device:R*.* or joined Connector*:*|Device:Battery*.* Device:LED*.A
do: wire
lesson: net
Click the end of a pin, then the end of the other one. The first pin of the connector is our plus.

## Join the resistor and the LED
goal: joined Device:R*.* Device:LED*.A or joined Connector*:*|Device:Battery*.* Device:LED*.A
goal: joined Device:R*.* Device:LED*.*
do: wire
lesson: led
Connect the other end of the resistor to the LED. Current flows the way the triangle points: in at A, out at K.

## Close the loop
goal: joined Connector*:*|Device:Battery*.* Device:LED*.K or joined Connector*:*|Device:Battery*.* Device:R*.*
goal: joined Connector*:*|Device:Battery*.* Device:LED*.K or joined Connector*:*|Device:Battery*.* Device:LED*.A
goal: apart Device:LED*.A Device:LED*.K
do: wire
lesson: ground
Current only flows in a loop. Wire the last free pin of the LED back to the other pin of the connector.

## Give the resistor its value
goal: valued Device:R*
do: value
lesson: value
Click the resistor and press V. 330 fits a supply of 5 V. For 3.3 V take 150.

## Leave no pin open
goal: stage Schematic
do: next
lesson: open-pin
Everything that is still open is listed below, on the step Schematic.

## Choose footprints and fill the board
goal: stage Parts
do: next
lesson: footprint
Each part needs its form for the board. The usual ones can be soldered by hand, and you can choose others.

## Outline the board, place parts
goal: stage Place
do: next
lesson: placement
Let the app find good places, and choose the layout you like. Then move with M what you want elsewhere.

## Connect everything with copper
goal: stage Route
do: next
lesson: tracks
Thin lines show what belongs together. Let the app lay all tracks at once, or press {Track} and lead them from pad to pad.

## Check it
goal: stage Check
do: next
lesson: checks
The check looks for what a manufacturer would send back.

## Get your files
goal: stage Make
do: next
lesson: files
That is a real board. Upload the folder to a board house, and in a week or two you hold it in your hand.
