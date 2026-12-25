# Light an LED
short: Your first board: a connector, a resistor and a lamp. From an empty page to files that you can order.
minutes: 15
level: 1

## Put down an LED
goal: part Device:LED*
do: place LED
lesson: schematic
Press A, or the button here, and search for LED. Click on the page to put it down, then press Esc.

## Add a resistor
goal: part Device:R|Device:R_US|Device:R_Small*
do: place R
lesson: led
It keeps the LED from burning out. Put it to the left of the LED. R rotates it while it hangs on the pointer.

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
goal: joined Device:R*.* Device:LED*.*
do: wire
lesson: led
Connect the other end of the resistor to the LED. Current enters the LED at A and leaves it at K.

## Close the loop
goal: joined Connector*:*|Device:Battery*.* Device:LED*.K or joined Connector*:*|Device:Battery*.* Device:R*.*
goal: joined Connector*:*|Device:Battery*.* Device:LED*.K or joined Connector*:*|Device:Battery*.* Device:LED*.A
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
Each part needs its form for the board. For soldering by hand take parts with legs (THT) or size 0805.

## Give the board an edge, and place the parts
goal: stage Placement
do: next
lesson: placement
Bring the parts close together so that the thin lines are short, with the connector at the edge.

## Connect everything with copper
goal: stage Tracks
do: next
lesson: tracks
Follow the thin lines from pad to pad. This board needs no more than one side.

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
