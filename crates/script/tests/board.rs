//! Scripts on a small board. The page is A4, so that y in a script is 210 less y in the file.

use ecad_board::Board;
use ecad_script::{Answer, run};
use ecad_sexpr::Style;

const BOARD: &str = r#"(kicad_pcb (version 20241229) (generator "pcbnew") (paper "A4")
(layers (0 "F.Cu" signal) (2 "B.Cu" signal) (5 "F.SilkS" user) (7 "B.SilkS" user) (25 "Edge.Cuts" user)
 (31 "F.CrtYd" user) (29 "B.CrtYd" user) (35 "F.Fab" user) (33 "B.Fab" user))
(net 0 "") (net 1 "GND") (net 2 "+3V3") (net 3 "LED") (net 4 "/A{slash}B")
(footprint "R_0603" (layer "F.Cu") (uuid "f1") (at 10 200)
  (property "Reference" "R1" (at 0 -1.5) (layer "F.SilkS") (uuid "p1") (effects (font (size 1 1) (thickness 0.15))))
  (property "Value" "10k" (at 0 1.5) (layer "F.Fab") (uuid "p2") (effects (font (size 1 1) (thickness 0.15))))
  (fp_rect (start -1.5 -0.75) (end 1.5 0.75) (stroke (width 0.05) (type solid)) (fill no) (layer "F.CrtYd") (uuid "c1"))
  (pad "1" smd rect (at -0.8 0) (size 0.8 0.9) (layers "F.Cu") (net 2 "+3V3") (uuid "a1"))
  (pad "2" smd rect (at 0.8 0) (size 0.8 0.9) (layers "F.Cu") (net 3 "LED") (uuid "a2")))
(footprint "LED_0603" (layer "F.Cu") (uuid "f2") (at 20 200)
  (property "Reference" "D1" (at 0 -1.5) (layer "F.SilkS") (uuid "p3") (effects (font (size 1 1) (thickness 0.15))))
  (property "Value" "red" (at 0 1.5) (layer "F.Fab") (uuid "p4") (effects (font (size 1 1) (thickness 0.15))))
  (fp_rect (start -1.5 -0.75) (end 1.5 0.75) (stroke (width 0.05) (type solid)) (fill no) (layer "F.CrtYd") (uuid "c2"))
  (pad "1" smd rect (at -0.8 0) (size 0.8 0.9) (layers "F.Cu") (net 1 "GND") (uuid "a3"))
  (pad "2" smd rect (at 0.8 0) (size 0.8 0.9) (layers "F.Cu") (net 3 "LED") (uuid "a4")))
(footprint "Pin" (layer "F.Cu") (uuid "f3") (at 30 190)
  (property "Reference" "J1" (at 0 -1.5) (layer "F.SilkS") (uuid "p5") (effects (font (size 1 1) (thickness 0.15))))
  (property "Value" "Power" (at 0 1.5) (layer "F.Fab") (uuid "p6") (effects (font (size 1 1) (thickness 0.15))))
  (pad "1" thru_hole circle (at 0 0) (size 1.7 1.7) (drill 1) (layers "*.Cu" "*.Mask") (net 1 "GND") (uuid "a5"))
  (pad "2" thru_hole circle (at 2.54 0) (size 1.7 1.7) (drill 1) (layers "*.Cu" "*.Mask") (net 2 "+3V3") (uuid "a6")))
)"#;

fn board() -> Board {
    Board::parse(BOARD).unwrap()
}

fn file(b: &Board) -> String {
    b.doc.write(Style::Normal)
}

fn go(b: &mut Board, script: &str) -> Answer {
    let a = run(b, script, &[]);
    // What it made reads the same after it was saved.
    let again = Board::parse(file(b)).unwrap();
    assert_eq!(again.warnings, b.warnings);
    assert_eq!(
        (again.footprints.len(), again.tracks.len(), again.zones.len(), again.shapes.len()),
        (b.footprints.len(), b.tracks.len(), b.zones.len(), b.shapes.len())
    );
    a
}

fn says(script: &str) -> String {
    go(&mut board(), script).text
}

#[test]
fn looks_around() {
    assert_eq!(says("part(\"R1\").at"), "part(\"R1\").at = [10,10]\n");
    assert_eq!(says("r=part(\"r1\")\nr\nr.box\nr.size\nr.pads\nr.nets"), "\
r: R1 10k at 10,10, rot 0, front, 2 pads, box [8.5,9.25]..[11.5,10.75], R_0603
r.box = [8.5,9.25,11.5,10.75]
r.size = [3,1.5]
r.pads = [R1.1,R1.2]
r.nets = [+3V3,LED]
");
    assert_eq!(says("parts()\nparts(\"?1\",value=\"r*\")\nparts(net=\"GND\")\nnets()"), "\
parts() = [D1,J1,R1]
parts(\"?1\",value=\"r*\") = [D1]
parts(net=\"GND\") = [D1,J1]
nets() = [+3V3,/A/B,GND,LED]
");
    assert_eq!(says("p=part(\"R1\").pad(2)\np\np.net\np.part.ref\np.size"), "\
p: R1.2 at 10.8,10, net LED, F.Cu
p.net: LED, class Default, 2 pads: R1.2 D1.2, 0 tracks, 0 vias, 1 missing connections
R1
p.size = [0.8,0.9]
");
    assert_eq!(says("n=net(\"/A/B\")\nn==net(\"/A{slash}B\")\nn.name"), "n==net(\"/A{slash}B\") = True\n/A/B\n");
    assert_eq!(says("missing()"), "missing() = [[R1.2,D1.2,10],[D1.1,J1.1,14.719],[R1.1,J1.2,25.392]]\n");
    assert_eq!(says("n=net(\"GND\")\nn\nn.w\nn.via"), "\
n: GND, class Default, 2 pads: D1.1 J1.1, 0 tracks, 0 vias, 1 missing connections
n.w = 0.2
n.via = [0.6,0.3]
");
}

#[test]
fn moves_parts() {
    let mut b = board();
    let before = file(&b);
    let a = go(&mut b, "# Tidy up\nr=part(\"R1\")\nr.at(15,20,rot=90)\nr.move(1)\nr.at\nr.pad(1).at\npart(\"D1\").side(\"back\").at(r).move(dy=-5)\npart(\"D1\")");
    assert_eq!(a, Answer { text: "r.at = [16,20]\nr.pad(1).at = [16,19.2]\npart(\"D1\"): D1 red at 16,15, rot 180, back, 2 pads, box [14.5,14.25]..[17.5,15.75], LED_0603\n".into(), ok: true, changed: true });
    assert_eq!(b.footprint("D1").unwrap().pads[0].net.0, 1);
    assert_eq!(b.undo().as_deref(), Some("Tidy up"));
    assert_eq!(file(&b), before);
    assert_eq!(b.next_undo(), None);
    // Places in rows, by what is there.
    let a = go(&mut b, "x=5\nfor p in parts():\n p.at(x+p.size[0]/2,5)\n x=p.box[2]+1\noverlaps()\npart(\"R1\").at(part(\"D1\"))\noverlaps()");
    assert_eq!(a.text, "overlaps() = []\noverlaps() = [[D1,R1]]\n");
}

#[test]
fn a_mistake_changes_nothing() {
    let mut b = board();
    let before = file(&b);
    let a = go(&mut b, "part(\"R1\").at(1,1)\ntrack([0,0],[5,5],net=\"GND\")\npart(\"R7\").at(2,2)");
    assert_eq!(a, Answer { text: "line 3: there is no part R7\n  fix: did you mean \"R1\"?\n".into(), ok: false, changed: false });
    assert_eq!((file(&b), b.tracks.len(), b.next_undo()), (before, 0, None));
    assert_eq!(b.footprint("R1").unwrap().transform.translate, ecad_geom::pt(10_000_000, 200_000_000));
}

#[test]
fn makes_connections() {
    let mut b = board();
    let a = go(&mut b, "a=part(\"R1\").pad(2)\nt=track(a,[15,12],part(\"D1\").pad(2))\nt\nmissing(\"LED\")\nn=net(\"GND\")\n\
        track(part(\"D1\").pad(1),[19.2,18],w=0.5)\nv=via([19.2,18],net=n)\ntrack(v,part(\"J1\").pad(1),layer=\"B.Cu\")\nn.missing\nn.length>21\nv");
    assert_eq!(a.text, "\
t = [track 10.8,10 to 15,12 w 0.2 on F.Cu, net LED,track 15,12 to 20.8,10 w 0.2 on F.Cu, net LED]
missing(\"LED\") = []
n.missing = []
n.length>21 = False
v: via 19.2,18 d 0.6 drill 0.3, net GND
");
    assert!(a.changed);
    assert_eq!((b.tracks.len(), b.vias.len()), (4, 1));
    let a = go(&mut b, "for t in tracks(\"GND\"): t.w(0.4)\ntracks(\"GND\")[0].w\ndelete(tracks(\"LED\"),vias())\nlen(tracks()),len(vias())");
    assert_eq!(a.text, "tracks(\"GND\")[0].w = 0.4\nlen(tracks()),len(vias()) = [2,0]\n");
}

#[test]
fn draws_the_edge_and_zones() {
    let mut b = board();
    let a = go(&mut b, "edge(rect([5,5],[45,35],r=2))\nboard.box\nboard.size\ng=zone(board.outline.offset(-0.5),\"GND\",layer=\"all\",name=\"ground\")\ng\nmissing(\"GND\")\n\
        k=keepout(circle(3).at(25,20),no=[\"tracks\",\"vias\"])\nk\ntext(\"v1.0\",10,30,size=1.5)\ndraw(circle(1).at(8,30),fill=True)\nlabels()");
    assert_eq!(a.text, "\
board.box = [5,5,45,35]
board.size = [40,30]
g: zone \"ground\" GND on F.Cu B.Cu, box [5.5,5.5]..[44.5,34.5], priority 0, not filled
missing(\"GND\") = [[D1.1,J1.1,14.719]]
k: keepout on F.Cu B.Cu, box [22,17]..[28,23], priority 0, not filled
labels() = [\"v1.0\"]
");
    assert_eq!((b.zones.len(), b.zones[0].layers.len(), b.shapes.len()), (2, 2, 9));
    assert_eq!(b.nets[b.zones[0].net.0 as usize], "GND");
    let no = b.zones[1].keepout.unwrap();
    assert_eq!((no.tracks, no.vias, no.copper), (true, true, false));
    // Another edge takes the place of the first.
    let a = go(&mut b, "edge(circle(20).at(25,20)-rect(4,4).at(25,20))\nboard.size\nboard.outline.area<1250");
    assert_eq!(a.text, "board.size = [40,40]\nboard.outline.area<1250 = True\n");
    assert_eq!(b.shapes.len(), 1 + 5);
}

#[test]
fn changes_values_and_texts() {
    let mut b = board();
    let a = go(&mut b, "r=part(\"R1\")\nr.value(\"4k7\").set(\"MPN\",\"RC0603\").ref(\"R9\").lock()\nr\nr.field(\"MPN\")\nl=r.labels[0]\nl\nl.size(0.8).move(0,1)\nl.size\nl.at\npart(\"R9\").pad(1).net(net(\"VBUS\",new=True))\nnets()");
    assert_eq!(a.text, "\
r: R9 4k7 at 10,10, rot 0, front, locked, 2 pads, box [8.5,9.25]..[11.5,10.75], R_0603
RC0603
l: Reference \"R9\" at 10,11.5, rot 0, size 1, F.SilkS
l.size = 0.8
l.at = [10,12.5]
nets() = [+3V3,/A/B,GND,LED,VBUS]
");
    assert!(file(&b).contains("(net 5 \"VBUS\")"));
}

#[test]
fn finds_mistakes() {
    for (script, want) in [
        ("part(\"X\")", "line 1: there is no part X\n  fix: look at parts()\n"),
        ("net(\"GDN\")", "line 1: there is no net GDN\n  fix: did you mean \"GND\"?\n"),
        ("track(part(\"R1\").pad(1),part(\"R1\").pad(2))", "line 1: R1.2 is on net LED, but R1.1 on +3V3\n  fix: connect pads of the same net\n"),
        ("track(part(\"R1\").pad(1),[1,1],layer=\"B.Cu\")", "line 1: R1.1 is on F.Cu, and the track on B.Cu\n  fix: leave layer= out, or change sides with a via\n"),
        ("track([1,1],[2,2],layer=\"F.Silk\")", "line 1: there is no layer F.Silk\n  fix: did you mean \"F.SilkS\"?\n"),
        ("track([1,1],[2,2],layer=\"F.SilkS\")", "line 1: F.SilkS is not a copper layer\n  fix: use F.Cu or B.Cu\n"),
        ("part(\"R1\").pad(3)", "line 1: R1 has no pad 3\n  fix: it has 1 2\n"),
        ("part(\"R1\").side(front)", "line 1: `to` of side must be text, not a selector\n  fix: put the word in quotes\n"),
        ("part(\"R1\").side(\"left\")", "line 1: there is no side left\n  fix: write \"front\" or \"back\"\n"),
        ("board.size", "line 1: the board has no closed outline\n  fix: draw one, such as edge(rect([0,0],[50,40]))\n"),
        ("via(1,2,d=0.3)", "line 1: the hole of 0.3 mm leaves no copper of a via of 0.3 mm\n  fix: give d= larger than drill=\n"),
        ("r=part(\"R1\")\nr.delete()\nr.at(1,1)", "line 3: this is not on the board any more\n  fix: do not use what was deleted\n"),
        ("part(\"R1\").ref(\"D1\")", "line 1: there is a D1 already\n  fix: each part needs a reference of its own\n"),
        ("part(\"R1\").at(5000,0)", "line 1: [5000,0] is too far away\n  fix: stay within 1000 mm of the origin\n"),
        ("b=box(1,2,3)\nb.volume", "line 1: box: not supported: solid bodies are not built in here\n  fix: use 2D shapes such as rect, circle and poly\n"),
    ] {
        assert_eq!(says(script), want, "{script}");
    }
}

#[test]
fn knows_what_is_selected() {
    let mut b = board();
    let nodes = [b.footprints[1].node, b.footprints[0].pads[0].node];
    let a = run(&mut b, "selected\nfor s in selected: s.name", &nodes);
    assert_eq!(a.text, "selected = [D1,R1.1]\nD1\nR1.1\n");
    assert!(!a.changed);
    assert_eq!(b.next_undo(), None);
    let words = b.footprints[1].texts[0].node;
    let a = run(&mut b, "parts(selected)\nparts(selected,value=\"nothing\")", &[nodes[0], words, nodes[1]]);
    assert_eq!(a.text, "parts(selected) = [D1,R1]\nparts(selected,value=\"nothing\") = []\n");
}

#[test]
fn measures_from_the_drill_origin() {
    let with = BOARD.replace("(net 0 \"\")", "(setup (aux_axis_origin 5 205)) (net 0 \"\")");
    let mut b = Board::parse(with).unwrap();
    assert_eq!(go(&mut b, "part(\"R1\").at").text, "part(\"R1\").at = [5,5]\n");
}

/// Every word is explained, and what the guide shows has no mistakes that can be found without its
/// board.
#[test]
fn the_guide_is_right() {
    let guide = ecad_script::GUIDE;
    let code: String = guide.split('`').skip(1).step_by(2).collect::<Vec<_>>().join(" ");
    let blocks = guide.split("```kern\n").skip(1).map(|b| b.split("```").next().unwrap());
    let blocks: Vec<&str> = blocks.collect();
    let all = code + &blocks.join(" ");
    let missing: Vec<String> = ecad_script::words()
        .into_iter()
        .filter(|w| {
            let end = |rest: &str| !rest.starts_with(|c: char| c.is_alphanumeric() || c == '_');
            !all.match_indices(w.as_str()).any(|(i, _)| end(&all[i + w.len()..]))
        })
        .collect();
    assert!(missing.is_empty(), "{missing:?}");
    assert_eq!(blocks.len(), 3);
    for b in blocks {
        assert_eq!(ecad_script::check(b), "", "{b}");
    }
    assert_eq!(ecad_script::check("part(\"R1\").att(1,2)"), "line 1: a part has no `.att`\n  fix: did you mean .at?\n");
}

#[test]
fn adds_parts_from_libraries() {
    let folder = std::env::temp_dir().join(format!("ecad-script-{}", std::process::id()));
    std::fs::create_dir_all(folder.join("Small.pretty")).unwrap();
    let table = "(fp_lib_table (version 7) (lib (name \"Small\") (type \"KiCad\") (uri \"${KIPRJMOD}/Small.pretty\") (options \"\") (descr \"\")))";
    std::fs::write(folder.join("fp-lib-table"), table).unwrap();
    let part = "(footprint \"C_0402\" (version 20241229) (generator \"x\") (layer \"F.Cu\")
      (property \"Reference\" \"REF**\" (at 0 -1) (layer \"F.SilkS\") (effects (font (size 1 1) (thickness 0.15))))
      (property \"Value\" \"C_0402\" (at 0 1) (layer \"F.Fab\") (effects (font (size 1 1) (thickness 0.15))))
      (pad \"1\" smd rect (at -0.5 0) (size 0.5 0.6) (layers \"F.Cu\")) (pad \"2\" smd rect (at 0.5 0) (size 0.5 0.6) (layers \"F.Cu\")))";
    std::fs::write(folder.join("Small.pretty/C_0402.kicad_mod"), part).unwrap();
    std::fs::write(folder.join("b.kicad_pcb"), BOARD).unwrap();
    let mut b = Board::open(&folder.join("b.kicad_pcb")).unwrap();
    let a = go(&mut b, "footprints(\"Small:*0402\")\nc=add(\"Small:C_0402\",\"C?\",12,30,rot=90,value=\"100n\")\nc.pad(1).net(\"GND\")\nadd(\"Small:C_0402\",\"C?\",15,30,rot=90,side=\"back\")\nc\npart(\"C2\")\nc.pad(1).at");
    assert_eq!(a.text, "\
footprints(\"Small:*0402\") = [Small:C_0402]
c: C1 100n at 12,30, rot 90, front, 2 pads, box [11.7,29.25]..[12.3,30.75], Small:C_0402
part(\"C2\"): C2 C_0402 at 15,30, rot 90, back, 2 pads, box [14.7,29.25]..[15.3,30.75], Small:C_0402
c.pad(1).at = [12,29.5]
");
    let a = go(&mut b, "add(\"Small:C_0403\",\"C?\")");
    assert_eq!(a.text, "line 1: the library 'Small' has no 'C_0403'\n  fix: search with footprints(\"*C_0403*\")\n");
    assert_eq!(b.undo().as_deref(), Some("Script"));
    assert_eq!(b.footprints.len(), 3);
    std::fs::remove_dir_all(folder).unwrap();
}
