EESchema Schematic File Version 4
EELAYER 30 0
EELAYER END
$Descr A4 11693 8268
encoding utf-8
Sheet 1 2
Title "A \"small\" one"
Date ""
Comment2 "Two"
$EndDescr
$Comp
L Device:R R1
U 1 1 5C000001
P 2000 2000
F 0 "R1" V 1900 2000 50  0000 C CNN
F 1 "10k" V 2000 2000 50  0000 C CNN
F 2 "" V 1930 2000 50  0001 C CNN
F 3 "~" H 2000 2000 50  0001 C CNN
F 4 "ACME" H 2100 2100 50  0001 L BIB "Maker"
	1    2000 2000
	0    1    1    0   
$EndComp
$Comp
L power:VCC #PWR01
U 1 1 5C000001
P 1850 2000
F 0 "#PWR01" H 1850 1850 50  0001 C CNN
F 1 "+3V3" H 1850 2150 50  0000 C CNN
	1    1850 2000
	1    0    0    -1  
$EndComp
$Sheet
S 3000 1800 1000 500 
U 5C000002
F0 "One" 50
F1 "small_part.sch" 50
F2 "~IN~" I L 3000 2000 50 
$EndSheet
$Sheet
S 3000 2800 1000 500 
U 5C000003
F0 "Two" 50
F1 "small_part.sch" 50
F2 "~IN~" I L 3000 2000 50 
$EndSheet
Wire Wire Line
	2150 2000 3000 2000
Wire Notes Line width 20 style dotted rgb(150, 40, 191)
	1000 1000 2000 1000
Connection ~ 2150 2000
Text Label 2200 2000 0    50   ~ 0
A@B
Text Notes 1000 900  2    50   Italic 12
two\nlines
$EndSCHEMATC
