# A lamp that blinks
short: A timer chip, a capacitor that fills and empties, and a lamp that blinks once a second.
minutes: 45
level: 2

```figure 132x88
box board 4,4 124,80 6
line copper 3 44,30 28,30 28,14 104,14 104,30
line copper 3 78,30 104,30
line back 3 78,54 104,54 104,66
line copper 3 44,54 24,54 24,70 90,70
flow warning 78,54 104,54 104,66
frame silk 42,22 38,42 3
box metal 38,27 10,6 1
box metal 38,39 10,6 1
box metal 38,51 10,6 1
box metal 74,27 10,6 1
box metal 74,39 10,6 1
box metal 74,51 10,6 1
text center silk 61,43 555
dot error 104,68 9
dot warning 104,68 4.5
dot metal 20,42 8
dot board 20,42 5
```

## Put down the timer chip
goal: part Timer:*555*
do: place NE555P
lesson: schematic
The 555 is a timer from 1972 and still made. Search for NE555P and put it in the middle of the page.

## Add the connector and the lamp
goal: part Connector*:*01x02*|Device:Battery*
goal: part Device:LED*
do: place Conn_01x02_Pin
do: place LED
lesson: power
Put a connector with two pins on the left and an LED on the right.

## Bring in the supply
goal: joined Connector*:*|Device:Battery*.* net:+*|VCC|VDD
goal: joined Connector*:*|Device:Battery*.* net:GND*
do: power +5V
do: power GND
lesson: power
Press {Power} and put +5V on one pin of the connector and GND on the other. All symbols of the same name are joined, without a wire.

## Power the chip
goal: joined Timer:*555*.8 net:+*|VCC|VDD
goal: joined Timer:*555*.1 net:GND*
do: power +5V
do: power GND
lesson: ground
Put +5V on the pin VCC of the chip, and GND on its pin GND.

## Do not hold it in reset
goal: joined Timer:*555*.4 net:+*|VCC|VDD
do: wire
lesson: open-pin
Pin 4, RST, stops the timer when it is low. We never want that, so it goes to +5V as well.

## The first timing resistor
goal: between Device:R* Timer:*555*.7 net:+*|VCC|VDD
do: place R
lesson: value
Place a resistor from +5V to pin 7, DISCH. The capacitor fills through it.

## The second timing resistor
goal: between Device:R* Timer:*555*.7 Timer:*555*.6
do: place R
lesson: value
Another one from DISCH to pin 6, THRES. The capacitor fills and empties through it, so it sets most of the time.

## Watch the capacitor
goal: between Device:C* Timer:*555*.6 net:GND*
do: place C
lesson: ground
Place a capacitor from THRES to GND. The chip lets it fill to two thirds of the supply, then empties it to one third.

## Join both inputs
goal: joined Device:C*.* Timer:*555*.2
do: wire
lesson: net
TRIG looks for one third, THRES for two thirds. Both watch the same capacitor, so wire them together.

## Connect the lamp
goal: between Device:R* Timer:*555*.3 Device:LED*.A or joined Timer:*555*.3 Device:LED*.A
goal: between Device:LED* Device:R*.* net:GND* or between Device:R* Device:LED*.K net:GND*
do: place R
lesson: led
From the output, pin 3, through a resistor to the LED, and from there to GND.

## A capacitor right at the chip
goal: between Device:C* net:+*|VCC|VDD net:GND*
do: place C
lesson: decoupling
The 555 takes a strong pulse of current each time it switches. Put 100n between +5V and GND for that.

## Set the values
goal: valued Device:R*
goal: valued Device:C*
do: value
lesson: value
R1 gets 10k and R2 68k. With 10u at C1 that blinks about once a second. R3 gets 330 for the LED, and C2 at the supply 100n.

## Leave no pin open
goal: stage Schematic
do: next
lesson: open-pin
CONT gets 10n to GND, which keeps noise out. What else is open is listed below, on the step Schematic.

## Choose footprints and fill the board
goal: stage Parts
do: next
lesson: footprint
DIP-8 for the chip and parts with legs (THT) are the easiest to solder.

## Place the parts
goal: stage Placement
do: next
lesson: placement
The chip first, in the middle. Then its 100n right next to VCC, the timing parts around it, connector and LED at the edge.

## Fill the back with ground
goal: stage Tracks
do: zone
lesson: ground-plane
Draw an area on the back with the net GND over the whole board. Then connect the rest with tracks on the front.

## Check it
goal: stage Check
do: next
lesson: checks
The check looks for what a manufacturer would send back.

## Get your files
goal: stage Make
do: next
lesson: files
Well done. This board has all that larger ones have: a chip, its supply, timing, an output and a ground area.
