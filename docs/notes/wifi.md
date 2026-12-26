# Wi-Fi on a running board

Goal: a program that uses Wi-Fi works on the simulated board as at home, without any setup, and its web page opens in the browser. The chip's side is in [esp32](esp32.md).

## State
- `ecad-air` (`World`) is what is around the board: a router (`router.rs`), the network behind it (`net.rs`), and a phone that joins networks which boards open themselves (`phone.rs`).
- The router takes the name that a program looks for, and as password what the program has beside the name in its memory. So nobody has to set anything. Who wants to test a wrong password gives the router a name and a password: in the window below "Wi-Fi", or `--wifi NAME --password TEXT`.
- It gives addresses (DHCP), names (DNS), answers pings to itself, and is the clock for every name with `ntp` in it.
- The internet is closed until it is allowed ("Let programs use the internet", `--internet`). What a program wanted is listed (`wants`). Then TCP, UDP and names go through this computer.
- Each board's port 80 is at 127.0.0.1:8080 or one of the next 19, only for this computer. The window has "Open its web page". The command needs the step `serve`, which lets the board run at its real pace.
- A program that opens its own network, as WiFiManager does: "Join it and open its web page", or the step `join`. Its password is found the same way. Checked with a test program: its page took a name and a password, and the board then joined the router.
- Several ESP32-C6 on a board have addresses of their own and hear each other. Espressif's ESP-NOW example runs between two.

## How it works
- The radio is in the chip and goes back in time with it. `World` never does: `Live::carry` gives it only frames that are certain, after each half millisecond while a chip is on the air (`until_air`), after 10 ms while none is.
- `Net` keeps the simulation from running ahead of the world outside only while something outside takes part (`keep_pace`), by 25 ms at most, as a window runs a picture at a time.
- A browser says `Host: 127.0.0.1:8080`, and set-up pages send everybody away who doesn't call them by their address. So `Names` changes `Host`, `Origin`, `Referer` and `Location` on the way. It also leaves out what Chrome only says to its own computer (`Sec-...`): the server of ESP-IDF refuses questions with more than 512 bytes of such lines, and a real board never gets them.
- With channels of 40 MHz the register has the middle of both halves, and another one says in which half the frames go (`megahertz` in `parts/air.rs`).
- The key for frames to all of a network that the chip opens stands under the address of all, not under its own.

## Traps
- A router without a name of its own can't show up in a scan before somebody asks for it. Programs that only listen and then pick a known name (WiFiMulti) need `--wifi NAME`.
- The page answers after up to 0.1 s the first time: a chip that saves power only wakes for each notice of the router, as a real one.

## How it is checked
- `crates/air/tests/world.rs`: router and phone join each other with right and wrong passwords, nobody reads the frames, a frame isn't taken twice, a browser gets a page from a small board made with `smoltcp`. The keys are checked against the examples of IEEE 802.11 and RFC 3394.
- With programs built with ESP-IDF 5.4.1, not in the repository: joining with WPA2, time, 300 kB fetched from a server, a page of 200 kB in 0.15 s, set-up page. A board with web page runs 11 times as fast as real time.

## Known gaps
- WPA3: networks that only let in who can do it, as Espressif's softAP example with its usual settings, are named but can't be joined.
- 802.11b and g only, no Wi-Fi 6 between the parts. Distances and walls: everybody is near.
- Pings to the internet, IPv6, names with `.local`, ports of a board other than 80.
