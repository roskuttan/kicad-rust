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
lesson: power
Put a connector with two pins on the left and an LED on the right.

## Bring in the supply
goal: joined Connector*:*|Device:Battery*.* net:+*|VCC|VDD
goal: joined Connector*:*|Device:Battery*.* net:GND*
do: power +5V
lesson: power
Press {Power} and put +5V on one pin of the connector and GND on the other. All symbols of the same name are joined, without a wire.

## Power the chip
goal: joined Timer:*555*.VCC net:+*|VCC|VDD
goal: joined Timer:*555*.GND net:GND*
do: power +5V
lesson: ground
VCC of the chip goes to +5V, GND to GND.

## Do not hold it in reset
goal: joined Timer:*555*.R net:+*|VCC|VDD
do: wire
lesson: open-pin
Pin 4, named R, stops the timer when it is low. We never want that, so it goes to +5V as well.

## The first timing resistor
goal: joined Device:R*.* Timer:*555*.DIS
goal: joined Device:R*.* net:+*|VCC|VDD
do: place R
lesson: value
Place a resistor from +5V to the pin DIS. The capacitor fills through it.

## The second timing resistor
goal: joined Device:R*.* Timer:*555*.THR
do: place R
lesson: value
Another one from DIS to THR. The capacitor fills and empties through it, so it sets most of the time.

## Watch the capacitor
goal: joined Timer:*555*.THR Device:C*.*
goal: joined Device:C*.* net:GND*
do: place C
lesson: ground
Place a capacitor from THR to GND. The chip lets it fill to two thirds of the supply, then empties it to one third.

## Join both inputs
goal: joined Device:C*.* Timer:*555*.TR
do: wire
lesson: net
TR looks for one third, THR for two thirds. Both watch the same capacitor, so wire them together.

## Connect the lamp
goal: joined Timer:*555*.Q Device:R*.* or joined Timer:*555*.Q Device:LED*.*
goal: joined Device:R*.* Device:LED*.*
do: place R
lesson: led
From the output Q through a resistor to the LED, and from there to GND.

## A capacitor right at the chip
goal: joined Device:C*.* net:+*|VCC|VDD
do: place C
lesson: decoupling
The 555 takes a strong pulse of current each time it switches. Put 100n between +5V and GND for that.

## Set the values
goal: valued Device:R*
goal: valued Device:C*
do: value
lesson: value
10k and 68k for the timing, 10u for its capacitor, 330 for the LED, 100n at the supply. That blinks about once a second.

## Leave no pin open
goal: stage Schematic
do: next
lesson: open-pin
CV gets 10n to GND, which keeps noise out. What else is open is listed below, on the step Schematic.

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
