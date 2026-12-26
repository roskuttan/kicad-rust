mod advice;
mod around;
mod block;
mod arrange;
mod convert;
mod coil;
mod drag;
mod draw;
mod drc;
mod erc;
mod edge;
mod eye;
mod noise;
mod returns;
mod vna;
mod fab;
mod fanout;
mod files;
mod fill;
mod fix;
mod import;
mod info;
mod intent;
mod make;
mod mask;
mod repair;
mod names;
mod print;
mod join;
mod layers;
mod layouts;
mod mistakes;
mod netlist;
mod new;
mod number;
mod parts;
mod place;
mod roles;
mod route;
mod roundtrip;
mod script;
mod serve;
mod bench;
mod live;
mod shift;
mod signals;
mod simulate;
mod tidy;
mod trace;
mod track;
mod tune;
mod update;
mod variants;
mod shape;
mod why;
mod widths;

use std::process::ExitCode;

const HELP: &str = "\
ecad: tools for KiCad boards and schematics

  ecad roundtrip [-v] PATH...   read and write files, and check that nothing changes
  ecad new FOLDER/NAME          a new project: an empty schematic, and an empty board beside it
  ecad info PATH...             what is on a board, or what we cannot read on many
  ecad import FILE [FOLDER]     make a project of a design from another program: Altium, Eagle,
                                Allegro, OrCAD, PADS (.asc), or EasyEDA (.epro, .epro2, or
                                the .json files that EasyEDA Standard exports, or a zip of them)
  ecad import OLD [FOLDER]      a folder or a zip: all designs in it and below become projects, and
                                its libraries become your own, for every project
      --no-parts                only the designs
      --parts-to FOLDER         keep the libraries there
  ecad convert FILE...          make files of today from .sch and .lib files of KiCad 5 and older
      --replace                 even if there are such files already
  ecad draw FILE PICTURE.png    draw a board or a page of a schematic
      --back  --page NUMBER  --width PIXELS  --at X Y WIDTH_IN_MM
      --colors NAME             dark, light, contrast or kicad, or a colour file of KiCad (.json)
  ecad print FILE OUT.pdf       all pages of a schematic, or all layers of a board in true size
      or OUT.svg                a file for each page or layer
      --page N                  only this page of a schematic
      --layers F.Cu,Edge.Cuts   these layers on one page, the last on top; --back: from behind
      --black  --scale NUMBER   without colours; larger or smaller
      --no-frame                boards without the page frame and title block
  ecad netlist SCHEMATIC        what connects to what, under KiCad's net names
  ecad simulate SCHEMATIC       simulate what the schematic or its workbook asks for
      --run \".tran 1u 10m\"     or an analysis of your own: .op, .dc, .ac or .tran
      --show \"V(/out)\"         signals to show, such as I(R1), P(U1) or db(V(/out)/V(/in))
      --measure \"RMS V(/out)\"  also MIN, MAX, AVG, PP, INTEG, FIND, WHEN and TRIG
      --table FILE.csv          save all values
      --signals                 list the signals that there are
      --netlist                 write the netlist for SPICE instead
  ecad simulate BOARD           power up a whole board: voltages, currents and heat. Parts without
                                a model get one that is common for their kind
      --supply VIN=12           a voltage that you know better
      --load +3V3=0.5           a current that something outside takes, or a part: U1=80m
      --around 40  --wind 1     the temperature around the board, and moving air in m/s
      --picture WARM.png        a picture of how warm both sides get
      --table FILE.csv          save how all supplies come up when the board is plugged in, and what
                                happens to them when all chips take their most at once
      --all  --netlist          list every part and its model; write the netlist for SPICE
      --netlist --over-time     that of the board when it is plugged in
  ecad live BOARD STEP...       run the board as if it lay on the table: which lights shine, what swings
      press SW1  release SW1    a button; on SW2 and off SW2 for a switch
      set RV1=0.3               a knob, from 0 to 1
      set U1.PB0=high           a pin that a program would move: high, low, free, 5Hz, or 1kHz@20
                                for one that is high for 20 % of the time
      pull J1  plug J1          a cable or battery
      say \"text\\n\"           type something to the serial port of the processor
      wait 0.2                  so many seconds between the steps
      serve                     let it run at its real pace until Ctrl+C, so that a browser can open
                                its web page; serve 60 for a minute
      join                      join the Wi-Fi network that the board opens itself
      --wifi NAME  --password TEXT  another router than the one that the program looks for
      --internet                let the program reach the internet
      --program [U1=]FILE.hex   the program of a processor (ATmega328P, STM32F103, ESP32-C6), also
                                .elf or .bin. Without it, the newest one near the board is taken
      --watch A,B               only these nets; --table FILE.csv: save what they do
      --netlist                 write the netlist for SPICE
  ecad erc SCHEMATIC            find electrical mistakes
      --errors                  leave out warnings
      --all  --json             add what the project excluded; print for programs
  ecad number SCHEMATIC         give a number to the parts that have none
      --all  --regroup          to all parts, and also decide again which units go together
      --by-rows  --by-columns  --hundreds  --thousands  --after NUMBER  --try
  ecad tidy SCHEMATIC           make all pages easier to read; what is connected stays the same
      --try                     only tell what would change
  ecad around SCHEMATIC [CHIP...]
                            what is missing around chips, why, and how sure that is
      --add                     also draw it and connect it
  ecad join SCHEMATIC CHIP CHIP [INTERFACE]
                            which pins of two chips belong together, such as I2C or USB
      --add                     also connect them
  ecad mistakes SCHEMATIC       swapped lines, missing pull-ups and levels that are too high
  ecad block SCHEMATIC make NAME PART...
                            give parts a page of their own, with a box and pins in their place
  ecad block SCHEMATIC again NAME
                            use a block once more
  ecad block SCHEMATIC keep NAME [--replace]
                            keep a block for other projects
  ecad block SCHEMATIC put NAME
                            add a block that was kept; `ecad block list` shows them
  ecad block SCHEMATIC ready usb-c [--power-only]
                            add a USB-C input with all that belongs to it
  ecad block SCHEMATIC ready supply --in LOW[-HIGH] --out VOLTS --current AMPS [--air DEGREES]
                            work out a supply from the datasheets, say why, and add it
      --try                     only show it
  ecad trace SCHEMATIC NET PAGE.kicad_sch
                            draw one signal through all sheets on a page of its own
  ecad place SCHEMATIC LIBRARY:NAME [X Y]
                            put a symbol on the first page, or all with LIBRARY:*
  ecad parts find WORDS...      look for a part in all libraries, also those inside the program
      --footprints  --project FOLDER
  ecad parts add FILE...        add parts from zips of part sites, and libraries of KiCad, Altium,
                                Eagle and EasyEDA
      --replace                 instead of parts with the same name
      --to FOLDER               and not to the library of your own
  ecad parts read SHEET.pdf...  make parts from data sheets alone: symbol, footprint, 3D body
      --look                    only show what was read, and what to look at
      --small-pads  --large-pads  --replace  --to FOLDER
  ecad parts get NUMBER         open the page with the data sheet of an order number, and make the
                                part as soon as you have saved the PDF
      --from FOLDER             where the browser saves, if not in the usual folder
      --link                    only show the address
      --replace  --to FOLDER
  ecad parts make NAME          make a part from its datasheet
      --pins TABLE.txt          the pin table, as copied; \"-\" reads it from the input
      --column NUMBER           which of the columns with pin numbers, if there are several
      --package TSSOP pitch=0.65 ...
                            its dimensions; ecad parts packages lists what each needs
      --footprint LIBRARY:NAME  instead of a package
      --small-pads  --large-pads  --description TEXT  --keywords WORDS  --datasheet LINK
      --reference LETTER  --replace  --to FOLDER
  ecad parts packs              packs of parts outside of the program. The search finds their parts,
                                and only what you take of them is loaded
      add ADDRESS...            https://... or a file; again for a newer one
      load NAME...              all of a pack, to work without a network
      remove NAME...
  ecad parts share FILE.pack --licence CC0-1.0
                                make a pack of your own parts for others, 3D files included
      --name TEXT  --credits TEXT  --library NAME ...  --from FOLDER
  ecad parts keep SCHEMATIC     copy the parts it uses into the project, so that it opens anywhere,
                                also in KiCad. The window does it when it saves
  ecad make SCHEMATIC           the whole way: a board with all parts placed and connected, checked,
                                and the files for the factory
      -o BOARD  --to FOLDER     other places for them
      --layers NUMBER           so many copper layers, whatever would be best
      --shape SHAPE|DRAWING     of this shape, with the options of `ecad shape`
      --seconds NUMBER          stop placing and connecting then
      --anyway                  write the files even if something is not finished
  ecad layouts SCHEMATIC        finished boards to choose from: the usual one, the smallest, the cheapest
                                to make and the coolest, each in a folder of its own
      --to FOLDER  --seconds NUMBER
      --round                   circles instead of rectangles
      --keep WHAT               what not to give up for a small board: packages, one-side, tracks,
                                layers, or all
  ecad shape BOARD [SHAPE]      the shape of the board and its sizes, or another one for it:
                                40x30, 40x30 r3, circle 50, ring 60/20, L 60x40/30x20 bottom left
                                or from a drawing of its case, a DXF file
      -o FILE                   into another file
      --line NUMBER             which closed line of the drawing is the board
      --gap MM                  how much smaller the board is than that line
      --unit NAME               what the drawing is in, if it says it wrongly: mm, cm, m, in, mil
  ecad shape DRAWING            the closed lines of a drawing, and which are the board and its holes
  ecad fix FILE [PART WHERE...]  where you want a part, on every board made from this schematic, or on a BOARD:
                                left, right, top or bottom edge, with the millimetres from its end if
                                you like; middle; at X Y; front, back; turned ANGLE; or free
                                (X Y from the upper left corner, y down, to the origin of the footprint)
  ecad heights FILE [front MM] [back MM]
                                how tall parts may be on a side, and how tall they are. A rule area
                                named \"max 5 mm\" says it for a place
  ecad layers SCHEMATIC [NUMBER]
                                which copper layers the board should have, why, how a maker builds
                                them, and what gets worse with fewer; also of a BOARD
  ecad signals BOARD            how wide the tracks of fast signals have to be on each layer and why,
                                and which lines have to be equally long
      --set                     write it as net classes, tuning profiles and rules
      --all                     also signals that somebody chose a net class for
  ecad edge BOARD [NET...]      how clocks and other plain logic arrive: how late, how much they ring, and which
                                resistor calms them
      --rise NS --ohms OHMS     how steep and how strong the chip that sends is, if known
  ecad eye BOARD [NET...]       what each receiver sees of the fast signals, whether that is enough,
                                and what would make it better
      --speed GBIT              other than the usual speed of each kind, in Gbit/s
      --all                     each way, not only those that are too bad
  ecad noise BOARD [NET=MHZ...] which signals and regulators a test house would hear, with which cable, against
                                FCC and CE limits, and what makes them quieter. An estimate, never a pass
      --all                     each of them, not only the ten loudest
  ecad returns BOARD [NET...]   where the current of a signal comes back: how much of it right below the track, how
                                far the rest goes aside, and how large that loop is; without NET all fast ones
  ecad vna BOARD                what a network analyzer would see of the antennas made of copper, and which
                                small parts match them to 50 ohms; about 20 seconds for each.
                                Of coils for NFC: henries, losses, and the capacitor that tunes them
  ecad vna BOARD U1.21 [J3.1]   what comes back from a line and what gets through to the other end
      --band 2400-2483.5        in MHz; else by the names of the parts
      --over MEASURED.s1p       lays the file of a real analyzer over it
      --picture FILE.svg        what comes back, and the Smith chart
      --to FILE.s1p             as a file that other programs read
      --antenna MAKER.s1p       what the maker of a bought antenna measured
      --chip PF                 the capacitor inside the chip of a coil
      --case MM                 a plastic lid so far above the board
      --tolerances              also with insulation that is 5 % off
      --harmonics               how well it sends the overtones of the chip, against FCC and CE limits
  ecad update SCHEMATIC BOARD   what the board needs to match its schematic
      --write                   also change the board, or make it if there is none
      --delete-extra  --by-reference  --keep-footprints  --locked-too
  ecad variants SCHEMATIC       the versions of a design, and what is different in each
  ecad variants SCHEMATIC NAME  make a version of this name, or change it
      --without PART...  --with PART...         parts that are not fitted, or are
      --set PART FIELD=VALUE...  --same PART...  another value, or no difference any more
      --about TEXT  --like NAME  --rename NEW  --delete
      The commands draw, erc, drc, simulate and fab take --variant NAME.
  ecad fill BOARD [-o FILE]     pour the copper of all zones anew, and make the teardrops
  ecad drc BOARD                find what breaks the design rules, and what differs from the
                                schematic next to it
      --errors  --no-schematic  leave out warnings, or the schematic
      --all  --json             add what the project hides and what was accepted; print for programs
      --accept NAME... --why REASON  --object NAME...
                                decide that findings are fine, or that they are not after all;
                                NAME is in brackets behind each, or a kind for all of that kind
      --hide KIND...  --show KIND...  decide which kinds matter in this project
      --move PART X Y [ANGLE]   only tell what would be in the way of a part if it were there, in mm;
                                give several to move them together
  ecad fab BOARD FOLDER         Gerbers, drill files, part positions and test points for making a
                                board
      --drill-origin            measure from the board's drill and place origin
  ecad roles BOARD [SCHEMATIC]  what the parts and nets are for, and what belongs together
  ecad advice BOARD             tips about signals, power and noise
  ecad names BOARD              printed names that are wrong, missing, twice or beside another part,
                                and marks for pin 1 and polarity at the wrong pin
      --fix  -o FILE            correct what has one right answer; into another file
  ecad why BOARD                what could be better on parts, tracks and vias, and why, and how many
                                are fine
  ecad why BOARD PLACE...       why the things there are as they are: what they join or serve, why
                                they go that way, and why this wide; as in R5, 120.5,80 or a net
  ecad arrange BOARD [-o FILE]  find the best places for the parts
      --route                   also route the best few, and take the one that comes out best
      --seconds NUMBER          stop routing then
      --why                     say for each part why it goes there
      --all                     also move connectors and holes that are on the board
      --both-sides  --count LAYOUTS  --effort TIMES  --seed NUMBER
      --layers NUMBER           so many copper layers for a new board, whatever would be best
  ecad mask BOARD COLOR [-o FILE]
                                the colour of the solder mask: green, red, yellow, blue, white,
                                black, purple, or your own as #RRGGBB
  ecad repair BOARD [-o FILE]   repair what breaks the design rules, where tracks and vias can do
                                that, and tell what stays and why. No repair causes a new mistake
      --try                     only tell what it would do
      --seconds NUMBER          stop then, with what is good so far
  ecad route BOARD [-o FILE]    make all connections that are missing, and pour the zones
      --again                   take the old tracks off first, but for locked ones
      --seconds NUMBER          stop then, with what is good so far
      --cores NUMBER            use only so many processor cores
                                what you want of it, if anything; names are those of nets or net
                                classes, with commas between them, and * and ? in them:
      --only NETS  --parts PARTS  --area X,Y,X,Y
                                only these nets, what these parts need, or what is in an area
      --first NETS  --skip NETS
                                lay these before all others; leave these for you
      --layers \"NETS: LAYERS\"  keep them on these layers, but for the way out of their pads, as in
                                \"SPI*: B.Cu; CLK: In1.Cu In2.Cu\"
      --no-vias NETS            keep them on one layer
      --ways \"F.Cu across, B.Cu down\"
                                how most tracks of a layer should run
      --via-price MM            how much further tracks go to save a via, 3 if left out
      --vias-in-pads yes        vias may stand in small pads where that saves room; the factory has
                                to fill and cap them
      --widths \"NETS: MM\"       how wide these tracks are where there is room, as in
                                \"+24V: 1 mm; LED*: 0.8 mm\"; with --again, those that were wider
                                than usual stay so without this
      --ground-vias no          none that only join the ground areas of all layers
      --gaps-through MM         gaps from so many millimetres on hold through all layers, 4 if left
                                out; \"no\" is on the same layer only
      --save                    keep all this in the project, for the next time and the window
      --no-wishes               without what the project holds, this time
  ecad track BOARD FROM TO...   lay a track between pads and points such as U1.3 and 120.5,80, and
                                push others aside; \"via\" after a point changes sides there, or
                                goes to the layer that follows, as in 120.5,80 via In2.Cu
      --pair  --single          both lines of a differential pair, or only one; if left out, both
                                where they start next to each other
      --together                also all tracks beside it that go to the same part, side by side
      --with U1.4,U1.5          also tracks from these pads, side by side
      --width MM  --gap MM      other sizes than the signal or current needs
      --one-width               don't get narrower at pads that are smaller than the track
      --layer NAME              where to start if the first pad goes through the board
      --around                  don't push anything
      -o FILE  --try            save it there, or nothing
  ecad drag BOARD FROM TO       drag the track or via at a point, as in 120.5,80 120.5,82, and
                                push others aside; or 120.5,80 by 0,2. Its ends stay connected
      --with POINT              and this one too, which keeps its distance; can be repeated
      --single                  only one line of a differential pair, not both
      --layer NAME              if there are tracks on several layers
      --around                  don't push anything
      --far                     as far as there is room, if there is none at the end
      -o FILE  --try            save it there, or nothing
  ecad move BOARD PART... to X,Y  move a part, or several that keep their distances, with its
                                tracks, and push others aside; or by X,Y. Says what has no room
      --turn DEGREES  --flip    turn it too, or take it to the other side; alone also in its place
      --around                  don't push anything
      --anyway                  also if a track has no room or something gets too close
      -o FILE  --try            save it there, or nothing
  ecad fanout BOARD PART...     lead all pads of a chip out, or only some, such as U1.A3: supplies
                                down to the copper that fills a layer, the rest past the last pads.
                                Says what has no way out, why, and what would help
      --layers F.Cu,In2.Cu      tracks only there; if left out, on all that are no planes
      --width MM  --via D/HOLE  other sizes than what fits best, such as --via 0.45/0.2
      --in-pads                 vias may stand in the pads; the factory has to fill and cap them
      --beyond MM               how far tracks go past the last pads
      -o FILE  --try            save it there, or nothing
  ecad tune BOARD [NET...]      make tracks as long as the rules of the board and its fast pairs
                                need, or only those nets, all as long as the longest of them.
                                Names may have * and ?, and leave out the sheet and bus, as in \"DQ?\"
      --to MM                   this long, not as the longest
      --shape NAME              accordion, trombone or sawtooth; if left out, what fits best
      --height MM  --space MM   how far from the track, and between two legs of a shape
      --chamfer                 cut corners, not round ones
      --again                   take off the shapes that are there first, also good ones
      --list                    only say how long they are
      -o FILE  --try            save it there, or nothing
  ecad intent BOARD             what each net carries: USB, clocks, supplies and their currents
  ecad widths BOARD [--gap MM]  the layer stack, and track widths for usual impedances
  ecad script FILE SCRIPT       read and change a board or a schematic with a script; \"-\" reads
                            it from the input
      -o FILE  save a board there       --try  save nothing
  ecad script --guide [--sheets]
                            how to write scripts for boards or schematics, also for a
                            language model
  ecad serve FILE               a server through which a language model works on a board or a
                            schematic (MCP)
";

type Outcome = Result<ExitCode, Box<dyn std::error::Error>>;

/// Who reads what we print may stop early, such as `head`. That is no fault of ours.
fn end_with_the_reader() {
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |what| {
        let text = what.payload_as_str().unwrap_or_default();
        if text.starts_with("failed printing to std") && text.contains("Broken pipe") {
            std::process::exit(0);
        }
        usual(what);
    }));
}

fn main() -> ExitCode {
    end_with_the_reader();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let outcome: Outcome = match args.as_slice() {
        ["roundtrip", "-v", paths @ ..] if !paths.is_empty() => roundtrip::run(paths, true),
        ["roundtrip", paths @ ..] if !paths.is_empty() => roundtrip::run(paths, false),
        ["info", paths @ ..] if !paths.is_empty() => info::run(paths),
        ["import", words @ ..] if !words.is_empty() => import::run(words),
        ["convert", files @ ..] if !files.is_empty() => convert::run(files),
        ["new", path] => new::run(path),
        ["netlist", schematic] => netlist::run(schematic),
        ["simulate", board, options @ ..] if board.ends_with(".kicad_pcb") => bench::run(board, options),
        ["simulate", schematic, options @ ..] => simulate::run(schematic, options),
        ["live", board, words @ ..] => live::run(board, words),
        ["erc", schematic, options @ ..] => erc::run(schematic, options),
        ["number", schematic, options @ ..] => number::run(schematic, options),
        ["place", schematic, id, place @ ..] => place::run(schematic, id, place),
        ["parts", what, words @ ..] => parts::run(what, words),
        ["variants", schematic, words @ ..] => variants::run(schematic, words),
        ["print", file, out, options @ ..] => print::run(file, out, options),
        ["make", schematic, options @ ..] => make::run(schematic, options),
        ["fix", file, options @ ..] => fix::run(file, options),
        ["heights", file, options @ ..] => fix::heights(file, options),
        ["layouts", schematic, options @ ..] => layouts::run(schematic, options),
        ["layers", path, options @ ..] => layers::run(path, options),
        ["signals", board, options @ ..] => signals::run(board, options),
        ["edge", board, options @ ..] => edge::run(board, options),
        ["eye", board, options @ ..] => eye::run(board, options),
        ["noise", board, options @ ..] => noise::run(board, options),
        ["returns", board, nets @ ..] => returns::run(board, nets),
        ["vna", board, options @ ..] => vna::run(board, options),
        ["update", schematic, board, options @ ..] => update::run(schematic, board, options),
        ["fill", board, options @ ..] => fill::run(board, options),
        ["drc", board, options @ ..] => drc::run(board, options),
        ["fab", board, folder, options @ ..] => fab::run(board, folder, options),
        ["roles", board, options @ ..] => roles::run(board, options),
        ["advice", board] => advice::run(board),
        ["shape", board, options @ ..] => shape::run(board, options),
        ["names", board, options @ ..] => names::run(board, options),
        ["why", board, places @ ..] => why::run(board, places),
        ["arrange", board, options @ ..] => arrange::run(board, options),
        ["mask", board, color, options @ ..] => mask::run(board, color, options),
        ["repair", board, options @ ..] => repair::run(board, options),
        ["route", words @ ..] if !words.is_empty() => route::run(words),
        ["track", board, words @ ..] => track::run(board, words),
        ["drag", board, words @ ..] => drag::run(board, words),
        ["move", board, words @ ..] => shift::run(board, words),
        ["fanout", board, words @ ..] => fanout::run(board, words),
        ["tune", board, words @ ..] => tune::run(board, words),
        ["intent", board] => intent::run(board),
        ["widths", board, options @ ..] => widths::run(board, options),
        ["script", "--guide"] => {
            print!("{}", ecad_script::GUIDE);
            Ok(ExitCode::SUCCESS)
        }
        ["script", "--guide", "--sheets"] => {
            print!("{}", ecad_script::SHEET_GUIDE);
            Ok(ExitCode::SUCCESS)
        }
        ["script", board, script, options @ ..] => script::run(board, script, options),
        ["tidy", schematic, options @ ..] => tidy::run(schematic, options),
        ["around", schematic, words @ ..] => around::run(schematic, words),
        ["join", schematic, a, b, words @ ..] => join::run(schematic, a, b, words),
        ["block", words @ ..] => block::run(words),
        ["mistakes", schematic] => mistakes::run(schematic),
        ["trace", schematic, net, page] => trace::run(schematic, net, page),
        ["serve", file] => serve::run(file),
        ["draw", board, picture, options @ ..] => draw::run(board, picture, options),
        [] | ["help" | "--help" | "-h", ..] => {
            print!("{HELP}");
            Ok(ExitCode::SUCCESS)
        }
        _ => {
            eprint!("{HELP}");
            Ok(ExitCode::from(2))
        }
    };
    outcome.unwrap_or_else(|e| {
        eprintln!("error: {e}");
        ExitCode::FAILURE
    })
}
