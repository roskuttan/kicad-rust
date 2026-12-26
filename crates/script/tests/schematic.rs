//! Scripts on a small schematic. Scripts count in steps of 1.27 mm. The page is A4, 165 whole steps
//! high, so that y in a script is 165 less y in the file.

use ecad_schematic::Design;
use ecad_script::{Answer, run_on_sheets};
use ecad_sexpr::Style;
use std::path::PathBuf;

const LIBRARY: &str = r#"(kicad_symbol_lib (version 20241209) (generator "x")
(symbol "R" (pin_numbers (hide yes)) (pin_names (offset 0)) (in_bom yes) (on_board yes)
  (property "Reference" "R" (at 2.032 0 90) (effects (font (size 1.27 1.27))))
  (property "Value" "R" (at 0 0 90) (effects (font (size 1.27 1.27))))
  (property "Footprint" "" (at 0 0 0) (effects (font (size 1.27 1.27)) (hide yes)))
  (symbol "R_0_1" (rectangle (start -1.016 -2.54) (end 1.016 2.54) (stroke (width 0.254) (type default)) (fill (type none))))
  (symbol "R_1_1"
    (pin passive line (at 0 3.81 270) (length 1.27) (name "~" (effects (font (size 1.27 1.27)))) (number "1" (effects (font (size 1.27 1.27)))))
    (pin passive line (at 0 -3.81 90) (length 1.27) (name "~" (effects (font (size 1.27 1.27)))) (number "2" (effects (font (size 1.27 1.27)))))))
(symbol "Chip" (in_bom yes) (on_board yes)
  (property "Reference" "U" (at 0 8.89 0) (effects (font (size 1.27 1.27))))
  (property "Value" "Chip" (at 0 -8.89 0) (effects (font (size 1.27 1.27))))
  (symbol "Chip_0_1" (rectangle (start -7.62 7.62) (end 7.62 -7.62) (stroke (width 0.254) (type default)) (fill (type background))))
  (symbol "Chip_1_1"
    (pin power_in line (at 0 10.16 270) (length 2.54) (name "VDD" (effects (font (size 1.27 1.27)))) (number "1" (effects (font (size 1.27 1.27)))))
    (pin power_in line (at 0 -10.16 90) (length 2.54) (name "GND" (effects (font (size 1.27 1.27)))) (number "2" (effects (font (size 1.27 1.27)))))
    (pin input line (at -10.16 2.54 0) (length 2.54) (name "~{RST}" (effects (font (size 1.27 1.27)))) (number "3" (effects (font (size 1.27 1.27)))))
    (pin bidirectional line (at 10.16 2.54 180) (length 2.54) (name "SDA" (effects (font (size 1.27 1.27)))) (number "4" (effects (font (size 1.27 1.27)))))
    (pin bidirectional line (at 10.16 0 180) (length 2.54) (name "SCL" (effects (font (size 1.27 1.27)))) (number "5" (effects (font (size 1.27 1.27)))))))
(symbol "Two" (in_bom yes) (on_board yes)
  (property "Reference" "U" (at 0 5.08 0) (effects (font (size 1.27 1.27))))
  (property "Value" "Two" (at 0 -5.08 0) (effects (font (size 1.27 1.27))))
  (symbol "Two_1_1" (rectangle (start -2.54 2.54) (end 2.54 -2.54) (stroke (width 0.254) (type default)) (fill (type background)))
    (pin input line (at -5.08 0 0) (length 2.54) (name "A" (effects (font (size 1.27 1.27)))) (number "1" (effects (font (size 1.27 1.27))))))
  (symbol "Two_2_1" (rectangle (start -2.54 2.54) (end 2.54 -2.54) (stroke (width 0.254) (type default)) (fill (type background)))
    (pin input line (at -5.08 0 0) (length 2.54) (name "A" (effects (font (size 1.27 1.27)))) (number "2" (effects (font (size 1.27 1.27))))))))
"#;

struct Project {
    folder: PathBuf,
    design: Design,
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

/// An empty top sheet. With `below`, also a page that two sheets show.
fn project(test: &str, below: bool) -> Project {
    let folder = std::env::temp_dir().join(format!("ecad-script-{test}-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let write = |name: &str, text: &str| std::fs::write(folder.join(name), text).unwrap();
    let page = |uuid: &str, more: &str| {
        format!("(kicad_sch (version 20250114) (generator \"x\") (uuid \"{uuid}\") (paper \"A4\") (lib_symbols) {more})")
    };
    let sheet = |uuid: &str, name: &str, y: u32| {
        format!(
            "(sheet (at 127 {y}) (size 25.4 12.7) (uuid \"{uuid}\") (property \"Sheetname\" \"{name}\" (at 0 0 0))
              (property \"Sheetfile\" \"below.kicad_sch\" (at 0 0 0))
              (pin \"IN\" input (at 127 {}.35 180) (uuid \"p{uuid}\") (effects (font (size 1.27 1.27)) (justify left))))",
            y + 6
        )
    };
    let boxes = if below { sheet("a1", "One", 127) + &sheet("a2", "Two", 152) } else { String::new() };
    write("top.kicad_sch", &page("a0", &boxes));
    write("below.kicad_sch", &page("b0", ""));
    write("My.kicad_sym", LIBRARY);
    write("sym-lib-table", "(sym_lib_table (version 7) (lib (name \"My\") (type \"KiCad\") (uri \"${KIPRJMOD}/My.kicad_sym\") (options \"\") (descr \"\")))");
    let design = Design::load(&folder.join("top.kicad_sch")).unwrap();
    Project { folder, design }
}

impl Project {
    fn run(&mut self, script: &str) -> Answer {
        run_on_sheets(&mut self.design, script, 0, &[])
    }

    /// What a script prints that has no mistakes.
    fn says(&mut self, script: &str) -> String {
        let a = self.run(script);
        assert!(a.ok, "{}", a.text);
        a.text
    }

    fn texts(&self) -> Vec<String> {
        self.design.pages.iter().map(|(_, p)| p.doc.write(Style::Normal)).collect()
    }
}

#[test]
fn builds_a_circuit() {
    let mut p = project("circuit", false);
    let start = p.texts();
    let said = p.says(
        "# Bus with pull-ups
u=add(\"My:Chip\",x=60,y=80,value=\"SENSOR\")
r=[add(\"My:R\",\"R?\",80+6*i,100,value=\"4k7\",footprint=\"R_0402\") for i in range(2)]
wire(u.pin(\"SDA\"),r[0].pin(2))
wire(u.pin(\"SCL\"),r[1].pin(2))
power(\"+3V3\",u.pin(\"VDD\"),r[0].pin(1),r[1].pin(1))
power(\"GND\",u.pin(\"GND\"))
label(\"SDA\",u.pin(\"SDA\"))
label(\"SCL\",r[1].pin(2))
nc(u.pin(\"RST\"))
u
r[1]
net(\"SDA\")
net(\"+3V3\")
unconnected()
overlaps()
[p.name for p in u.pins]",
    );
    assert_eq!(said, "\
u: U1 SENSOR at 60,80, rot 0, box [52,72]..[68,88], My:Chip; pins: 1 VDD +3V3, 2 GND GND, 3 RST -, 4 SDA /SDA, 5 SCL /SCL
r[1]: R2 4k7 at 86,100, rot 0, box [85.2,97]..[86.8,103], My:R, R_0402; pins: 1 +3V3, 2 /SCL
net(\"SDA\"): /SDA, 2 pins: R1.2 U1.4
net(\"+3V3\"): +3V3, 3 pins: R1.1 R2.1 U1.1
unconnected() = []
overlaps() = []
[p.name for p in u.pins] = [VDD,GND,RST,SDA,SCL]
");
    assert_eq!(p.design.undo().unwrap().1, "Bus with pull-ups");
    assert_eq!(p.texts(), start);
}

#[test]
fn turns_moves_and_names() {
    let mut p = project("moves", false);
    let said = p.says(
        "a=add(\"My:R\",\"R?\",20,40)
b=add(\"My:R\",\"R7\",40,40,rot=90,mirror=True)
wire(a.pin(1),b.pin(1))
[a.pin(1).at,a.pin(1).out,b.pin(1).at,b.pin(1).out,b.rot,b.mirror]
a.at(20,60)
net(a.pin(1).net.name).pins
b.rot(0).mirror(False)
[b.rot,b.mirror,b.pin(1).at]
b.ref(\"R?\").value(\"22k\").set(\"MPN\",\"X\").dnp(True)
[b.ref,b.value,b.field(\"MPN\"),b.dnp,b.bom]
text(\"Divider\",10,10,size=2).at(12,10)
delete(a,wires())
parts()
wires()",
    );
    assert_eq!(said, "\
[a.pin(1).at,a.pin(1).out,b.pin(1).at,b.pin(1).out,b.rot,b.mirror] = [[20,43],[0,1],[37,40],[-1,0],90,True]
net(a.pin(1).net.name).pins = [R1.1,R7.1]
[b.rot,b.mirror,b.pin(1).at] = [0,False,[40,43]]
[b.ref,b.value,b.field(\"MPN\"),b.dnp,b.bom] = [R2,22k,X,True,True]
parts() = [R2]
wires() = []
");
}

#[test]
fn numbers_follow_the_rules_of_the_project() {
    let mut p = project("numbers", true);
    let rules = r#"{"schematic": {"annotation": {"method": 0}, "annotate_start_num": 100}}"#;
    std::fs::write(p.folder.join("top.kicad_pro"), rules).unwrap();
    p.design = Design::load(&p.folder.join("top.kicad_sch")).unwrap();
    let said = p.says(
        "a=add(\"My:Two\",\"U?\",20,40)
b=add(\"My:Two\",\"U?\",20,60,unit=2)
[a,b]
a.ref(\"X?\")
[a,b]
add(\"My:R\",\"R5\",40,40).ref
on(\"One\")
add(\"My:R\",\"R?\",40,40).ref
parts(\"R*\")",
    );
    assert_eq!(said, "\
[a,b] = [U101A,U101B]
[a,b] = [X101A,X101B]
R5
R101
parts(\"R*\") = [R5,R101,R102]
");
}

#[test]
fn units_belong_together() {
    let mut p = project("units", false);
    let said = p.says(
        "a=add(\"My:Two\",\"U?\",20,40)
b=add(\"My:Two\",a.ref,20,60,unit=2)
a.value(\"LM\")
b
part(\"U1\").units
part(\"U1B\").pin(1)
label(\"X\",a.pin(1),b.pin(\"2\"))
net(\"X\").pins
b.ref(\"U9\")
parts()",
    );
    assert_eq!(said, "\
b: U1B LM at 20,60, rot 0, box [16,58]..[22,62], My:Two; pins: 2 A -
part(\"U1\").units = [U1A,U1B]
part(\"U1B\").pin(1): U1.1 A input at 16,40, points left, net -
net(\"X\").pins = [U1.1,U1.2]
parts() = [U9A,U9B]
");
}

#[test]
fn works_on_several_sheets() {
    let mut p = project("sheets", true);
    let said = p.says(
        "sheets()
on(\"One\")
r=add(\"My:R\",\"R?\",20,40)
label(\"IN\",r.pin(1),kind=\"hier\")
label(\"BUS\",r.pin(2),kind=\"global\")
parts()
on(\"/\")
one,two=sheet(\"One\"),sheet(\"Two\")
wire(one.pins[0],two.pins[0])
net(\"BUS\")
one.pins[0].net.pins
one
sheet().box
r.sheet",
    );
    assert_eq!(said, "\
sheets() = [/,/One,/Two]
parts() = [R1,R2]
net(\"BUS\"): BUS, 2 pins: R1.2 R2.2
one.pins[0].net.pins = [/One.IN,/Two.IN,R1.1,R2.1]
one: /One page 2, 233 x 165 steps, 1 part, 0 wires, 2 labels, 0 unconnected pins
sheet().box = [99,35.315,120,65]
r.sheet: /One page 2, 233 x 165 steps, 1 part, 0 wires, 2 labels, 0 unconnected pins
");
    let a = p.run("r=add(\"My:R\",\"R?\",20,40)\non(\"One\")\nwire(r.pin(1),[30,30])");
    assert_eq!(a.text, "line 3: this is on another sheet, /\n  fix: start with on(\"/\"), and join sheets by a label with kind=\"global\"\n");
}

#[test]
fn wires_find_a_way() {
    let mut p = project("way", false);
    // Around the chip, over a wire, and past the pin of another resistor.
    let said = p.says(
        "u=add(\"My:Chip\",x=60,y=80)
a=add(\"My:R\",\"R?\",80,90)
wire([75,60],[75,100])
w=wire(u.pin(\"RST\"),a.pin(2))
w
u.pin(\"RST\").net.pins
unconnected()",
    );
    assert_eq!(said, "\
w = [wire 52,82 to 51,82,wire 51,82 to 51,89,wire 51,89 to 79,89,wire 79,89 to 79,86,wire 79,86 to 80,86,wire 80,86 to 80,87]
u.pin(\"RST\").net.pins = [R1.2,U1.3]
unconnected() = [R1.1,U1.1,U1.2,U1.4,U1.5]
");
}

#[test]
fn mistakes_help_and_change_nothing() {
    let mut p = project("mistakes", false);
    p.says("add(\"My:Chip\",x=60,y=80)\nadd(\"My:R\",\"R1\",80,90)\nlabel(\"SDA\",part(\"U1\").pin(4))");
    let start = p.texts();
    for (script, answer) in [
        ("part(\"R2\")", "line 1: there is no part R2\n  fix: did you mean \"R1\"?\n"),
        ("part(\"U1\").pin(\"SDL\")", "line 1: U1 has no pin SDL\n  fix: it has 1 VDD, 2 GND, 3 RST, 4 SDA, 5 SCL\n"),
        ("net(\"SDB\")", "line 1: there is no net SDB\n  fix: did you mean \"/SDA\"?\n"),
        ("add(\"My:Chop\",x=1,y=1)", "line 1: the library My has no Chop\n  fix: did you mean \"My:Chip\"?\n"),
        ("add(\"Mi:R\",x=1,y=1)", "line 1: there is no library Mi\n  fix: did you mean \"My\"?\n"),
        ("add(\"R\",x=1,y=1)", "line 1: R has no library\n  fix: write \"Library:Name\", search with symbols(\"*R*\")\n"),
        ("add(\"My:R\",\"R1\",1,1)", "line 1: R1 is taken\n  fix: write \"R?\" for the next free number\n"),
        ("add(\"My:R\")", "line 1: a new part needs a place\n  fix: usage: add(symbol, ref=, x=, y=, rot=, mirror=, value=, footprint=, unit=)\n"),
        ("part(\"R1\").rot(45)", "line 1: a symbol cannot stand at 45 degrees\n  fix: use 0, 90, 180 or 270\n"),
        ("part(\"R1\").at(500,9000)", "line 1: [500,9000] is far off the sheet\n  fix: count in steps of the grid, sheet().size says how many there are\n"),
        ("sheet(\"Power\")", "line 1: there is no sheet Power\n  fix: there are /\n"),
        ("wire([1,1])", "line 1: a wire needs two ends\n  fix: wire(a.pin(1),b.pin(2)), with points between them if you like\n"),
        ("label(\"A\",[1,1],kind=\"net\")", "line 1: there is no label of the kind net\n  fix: use \"local\", \"global\" or \"hier\"\n"),
        ("a=part(\"R1\")\na.delete()\na.at", "line 3: this is not on the sheet any more\n  fix: do not use what was deleted\n"),
        ("part(\"R1\").at(10,10)\npart(\"R9\")", "line 2: there is no part R9\n  fix: did you mean \"R1\"?\n"),
    ] {
        let a = p.run(script);
        assert!(!a.ok && !a.changed, "{script}");
        assert_eq!(a.text, answer, "{script}");
        assert_eq!(p.texts(), start, "{script}");
    }
}

/// Turning and moving parts keeps what is connected, with labels, power symbols and crosses.
#[test]
fn wires_follow_parts() {
    let mut p = project("follow", false);
    p.says(
        "u=add(\"My:Chip\",x=60,y=80)
a,b,c=[add(\"My:R\",\"R?\",80+6*i,100) for i in range(3)]
wire(u.pin(\"SDA\"),a.pin(2))
wire(u.pin(\"SCL\"),b.pin(2),c.pin(2))
wire(a.pin(1),b.pin(1),c.pin(1))
power(\"+3V3\",b.pin(1))
power(\"GND\",u.pin(\"GND\"))
label(\"RST\",u.pin(\"RST\"))
nc(u.pin(\"VDD\"))",
    );
    let nets = "for n in nets(): print(n.name,n.pins)";
    let before = p.says(nets);
    for change in [
        "part(\"U1\").turn(90)",
        "part(\"U1\").mirror(True)",
        "part(\"U1\").at(60,60,rot=180)",
        "part(\"R2\").at(110,70,rot=90)",
        "part(\"R1\").move(0,40)",
        "part(\"R3\").rot(180)",
        "part(\"U1\").mirror(False).rot(0)",
    ] {
        assert_eq!(p.says(change), "ok\n", "{change}");
        assert_eq!(p.says(nets), before, "{change}");
        assert_eq!(p.says("unconnected()"), "unconnected() = [U1.3]\n", "{change}");
    }
    assert_eq!(p.says("u=part(\"U1\")\n[u.pin(1).nc,u.at,labels()[0].at]"), "[u.pin(1).nc,u.at,labels()[0].at] = [True,[60,60],[52,62]]\n");
}

/// The guide names every word, and its examples run.
#[test]
fn the_guide_is_right() {
    let guide = ecad_script::SHEET_GUIDE;
    let blocks: Vec<&str> =
        guide.split("```kern\n").skip(1).map(|b| b.split("```").next().unwrap()).collect();
    let all = guide.split('`').skip(1).step_by(2).chain(blocks.iter().copied()).collect::<Vec<_>>().join(" ");
    let end = |rest: &str| !rest.starts_with(|c: char| c.is_alphanumeric() || c == '_');
    let named = |w: &str| all.match_indices(w).any(|(i, _)| end(&all[i + w.len()..]));
    let missing: Vec<String> = ecad_script::sheet_words().into_iter().filter(|w| !named(w)).collect();
    assert!(missing.is_empty(), "{missing:?}");

    let mut p = project("guide", false);
    let own = |script: &str| {
        script.replace("My:Sensor", "My:Chip").replace("Device:R", "My:R").replace("Device:C", "My:R")
    };
    let said: Vec<String> = blocks.iter().map(|b| p.says(&own(b))).collect();
    let made = "\
u: U1 Chip at 60,80, rot 0, box [52,72]..[68,88], My:Chip; pins: 1 VDD +3V3, 2 GND GND, 3 RST -, 4 SDA /SDA, 5 SCL Net-(U1-SCL)
unconnected() = []
overlaps() = []
";
    assert_eq!(said, [made, "[C1.1,R1.1,R2.1,U1.1]\n"]);
}
