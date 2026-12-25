//! A small design with two sheets, supply pins, a bus, a module that is used twice, and variants.

use ecad_import::schematic::{LabelKind, Page, Power, SymbolThing, Way};
use ecad_import::{Import, Schematic};
use std::collections::BTreeMap;

const LIBRARY: &str = r#"<libraries><library name="Own"><packages>
    <package name="R"><smd name="1" x="-1" y="0" dx="1" dy="1" layer="1"/><smd name="2" x="1" y="0" dx="1" dy="1" layer="1"/></package>
    <package name="IC"><smd name="1" x="0" y="0" dx="1" dy="1" layer="1"/><smd name="2" x="2" y="0" dx="1" dy="1" layer="1"/>
      <smd name="3" x="4" y="0" dx="1" dy="1" layer="1"/><smd name="4" x="6" y="0" dx="1" dy="1" layer="1"/>
      <smd name="5" x="8" y="0" dx="1" dy="1" layer="1"/></package></packages>
  <symbols>
    <symbol name="R"><wire x1="-2.54" y1="0" x2="2.54" y2="0" width="0.254" layer="94"/>
      <text x="-2.54" y="1.5" size="1.778" layer="95">&gt;NAME</text><text x="-2.54" y="-3" size="1.778" layer="96">&gt;VALUE</text>
      <pin name="1" x="-5.08" y="0" visible="off" length="short" direction="pas"/>
      <pin name="2" x="5.08" y="0" visible="off" length="short" direction="pas" rot="R180"/></symbol>
    <symbol name="GATE"><pin name="I" x="-5.08" y="0" length="short" direction="in"/>
      <pin name="O" x="5.08" y="0" length="short" direction="out" rot="R180"/></symbol>
    <symbol name="PWR"><pin name="VCC" x="0" y="5.08" length="short" direction="pwr" rot="R270"/>
      <pin name="GND" x="0" y="-5.08" length="short" direction="pwr" rot="R90"/></symbol>
    <symbol name="GND"><pin name="GND" x="0" y="2.54" visible="off" length="short" direction="sup" rot="R270"/>
      <text x="0" y="-2" size="1.778" layer="96">&gt;VALUE</text></symbol></symbols>
  <devicesets>
    <deviceset name="R" prefix="R" uservalue="yes"><gates><gate name="G$1" symbol="R" x="0" y="0"/></gates>
      <devices><device name="0603" package="R"><connects><connect gate="G$1" pin="1" pad="1"/><connect gate="G$1" pin="2" pad="2"/></connects>
      <technologies><technology name=""/></technologies></device></devices></deviceset>
    <deviceset name="74*00" prefix="IC"><gates><gate name="A" symbol="GATE" x="0" y="0"/><gate name="P" symbol="PWR" x="20" y="0" addlevel="request"/></gates>
      <devices><device name="D" package="IC"><connects><connect gate="A" pin="I" pad="1"/><connect gate="A" pin="O" pad="2 5"/>
        <connect gate="P" pin="VCC" pad="4"/><connect gate="P" pin="GND" pad="3"/></connects>
      <technologies><technology name="HC"/><technology name="LS"/></technologies></device></devices></deviceset>
    <deviceset name="GND" prefix="GND"><gates><gate name="1" symbol="GND" x="0" y="0"/></gates>
      <devices><device name=""><technologies><technology name=""/></technologies></device></devices></deviceset>
  </devicesets></library></libraries>"#;

/// Puts the rest of a schematic around what is in `parts` and `sheets`.
fn design(before: &str, parts: &str, sheets: &str) -> Import {
    let text = format!(
        r#"<?xml version="1.0"?><eagle version="9.6.2"><drawing><layers>
        <layer number="91" name="Nets" visible="yes"/><layer number="94" name="Symbols" visible="yes"/></layers>
        <schematic>{LIBRARY}{before}<parts>{parts}</parts><sheets>{sheets}</sheets></schematic></drawing></eagle>"#
    );
    crate::import("a", text.as_bytes(), &|_| None).expect("a schematic")
}

/// The pins of each net, for nets with more than one.
fn nets(i: &Import) -> BTreeMap<String, String> {
    let circuit = i.circuit().expect("it can be read");
    let mut all: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for c in &circuit.components {
        for t in &c.terminals {
            all.entry(t.net.clone()).or_default().push(format!("{}.{}", c.reference, t.number));
        }
    }
    all.values_mut().for_each(|p| p.sort());
    all.into_iter().filter(|(_, p)| p.len() > 1).map(|(n, p)| (n, p.join(" "))).collect()
}

fn expect(i: &Import, all: &[(&str, &str)]) {
    let own = |(a, b): &(&str, &str)| ((*a).to_owned(), (*b).to_owned());
    assert_eq!(nets(i), all.iter().map(own).collect());
    let notes = i.report.to_string();
    assert!(notes.contains("Checked: all") && !notes.contains("Missing"), "{notes}");
}

fn schematic(i: &Import) -> &Schematic {
    i.schematic.as_ref().unwrap()
}

fn labels(p: &Page) -> Vec<(&str, LabelKind)> {
    p.labels.iter().map(|l| (l.name.as_str(), l.kind)).collect()
}

const PARTS: &str = r#"<part name="R1" library="Own" deviceset="R" device="0603" value="1k"/>
    <part name="R2" library="Own" deviceset="R" device="0603" value="2k"/>
    <part name="IC1" library="Own" deviceset="74*00" device="D" technology="HC"/>
    <part name="GND1" library="Own" deviceset="GND" device=""/>"#;

#[test]
fn nets_and_supplies() {
    // R1 to the input, its other end to ground; the output to the other sheet.
    let i = design(
        "",
        PARTS,
        r#"<sheet><instances><instance part="R1" gate="G$1" x="0" y="0"/><instance part="IC1" gate="A" x="20.32" y="0"/>
        <instance part="GND1" gate="1" x="-5.08" y="-10.16"/></instances><nets>
        <net name="N$1" class="0"><segment><pinref part="R1" gate="G$1" pin="2"/><pinref part="IC1" gate="A" pin="I"/>
          <wire x1="5.08" y1="0" x2="15.24" y2="0" width="0.15" layer="91"/></segment></net>
        <net name="GND" class="0"><segment><pinref part="R1" gate="G$1" pin="1"/><pinref part="GND1" gate="1" pin="GND"/>
          <wire x1="-5.08" y1="0" x2="-5.08" y2="-7.62" width="0.15" layer="91"/></segment></net>
        <net name="!OUT" class="0"><segment><pinref part="IC1" gate="A" pin="O"/>
          <wire x1="25.4" y1="0" x2="35.56" y2="0" width="0.15" layer="91"/><label x="30" y="0.5" size="1.778" layer="95"/></segment></net>
        </nets></sheet>
        <sheet><instances><instance part="R2" gate="G$1" x="0" y="0" rot="MR90"/></instances><nets>
        <net name="!OUT" class="0"><segment><pinref part="R2" gate="G$1" pin="1"/>
          <wire x1="0" y1="-5.08" x2="0" y2="-10.16" width="0.15" layer="91"/></segment></net></nets></sheet>"#,
    );
    // The gate for the supply is on no sheet, and two pads share a pin.
    expect(
        &i,
        &[("GND", "IC1.3 R1.1"), ("Net-(IC1A-I)", "IC1.1 R1.2"), ("~{OUT}", "IC1.2 IC1.5 R2.1")],
    );
    let s = schematic(&i);
    let global = |n| (n, LabelKind::Global);
    assert_eq!(labels(&s.pages[0]), [global("GND"), global("VCC"), global("~{OUT}")]);
    assert_eq!(labels(&s.pages[1]), [global("~{OUT}")]);
    assert_eq!(
        s.pages[0].parts.iter().find(|p| p.field("Reference") == "IC1").unwrap().field("Value"),
        "74HC00D"
    );
    let notes = i.report.to_string();
    assert!(notes.contains("were on no sheet") && notes.contains("IC1 P"), "{notes}");
    // Without a board, the footprints come along.
    let files = i.write();
    assert!(files.files.keys().any(|f| f.ends_with("Own.pretty/R.kicad_mod")));
}

#[test]
fn a_bus() {
    let i = design(
        "",
        r#"<part name="R1" library="Own" deviceset="R" device="0603"/><part name="R2" library="Own" deviceset="R" device="0603"/>"#,
        r#"<sheet><instances><instance part="R1" gate="G$1" x="0" y="0"/><instance part="R2" gate="G$1" x="0" y="-10.16"/></instances>
        <busses><bus name="D[0..1]"><segment><wire x1="20.32" y1="5.08" x2="20.32" y2="-20.32" width="0.76" layer="92"/></segment></bus></busses>
        <nets><net name="D0" class="0"><segment><pinref part="R1" gate="G$1" pin="2"/><wire x1="5.08" y1="0" x2="20.32" y2="0" width="0.15" layer="91"/></segment>
          <segment><pinref part="R2" gate="G$1" pin="1"/><wire x1="-5.08" y1="-10.16" x2="-10.16" y2="-10.16" width="0.15" layer="91"/></segment></net>
        <net name="D1" class="0"><segment><pinref part="R2" gate="G$1" pin="2"/><wire x1="5.08" y1="-10.16" x2="20.32" y2="-10.16" width="0.15" layer="91"/></segment></net>
        </nets></sheet>"#,
    );
    expect(&i, &[("/D0", "R1.2 R2.1")]);
    let page = &schematic(&i).pages[0];
    assert_eq!(page.entries.len(), 2);
    let mut names = labels(page);
    names.sort_by_key(|l| l.0);
    assert_eq!(names.iter().map(|l| l.0).collect::<Vec<_>>(), ["D0", "D0", "D1", "D[0..1]"]);
}

#[test]
fn modules() {
    let module = r#"<modules><module name="DIVIDER" prefix="" dx="20.32" dy="20.32">
        <ports><port name="IN" side="left" coord="5.08" direction="in"/><port name="MID" side="right" coord="0" direction="out"/></ports>
        <parts><part name="R1" library="Own" deviceset="R" device="0603"/><part name="R2" library="Own" deviceset="R" device="0603"/>
          <part name="GND1" library="Own" deviceset="GND" device=""/></parts>
        <sheets><sheet><instances><instance part="R1" gate="G$1" x="0" y="0"/><instance part="R2" gate="G$1" x="20.32" y="0"/>
          <instance part="GND1" gate="1" x="25.4" y="-7.62"/></instances><nets>
          <net name="IN" class="0"><segment><pinref part="R1" gate="G$1" pin="1"/><wire x1="-5.08" y1="0" x2="-10.16" y2="0" width="0.15" layer="91"/></segment></net>
          <net name="MID" class="0"><segment><pinref part="R1" gate="G$1" pin="2"/><pinref part="R2" gate="G$1" pin="1"/>
            <wire x1="5.08" y1="0" x2="15.24" y2="0" width="0.15" layer="91"/></segment></net>
          <net name="GND" class="0"><segment><pinref part="R2" gate="G$1" pin="2"/><pinref part="GND1" gate="1" pin="GND"/>
            <wire x1="25.4" y1="0" x2="25.4" y2="-5.08" width="0.15" layer="91"/></segment></net></nets></sheet></sheets></module></modules>"#;
    // The first one's output is the input of the second one, which stands on its head.
    let i = design(
        module,
        r#"<part name="R1" library="Own" deviceset="R" device="0603"/>"#,
        r#"<sheet><moduleinsts><moduleinst name="A" module="DIVIDER" x="0" y="0"/>
          <moduleinst name="B" module="DIVIDER" x="0" y="-50.8" rot="R180" offset="100"/></moduleinsts>
        <instances><instance part="R1" gate="G$1" x="-30.48" y="5.08"/></instances><nets>
        <net name="START" class="0"><segment><pinref part="R1" gate="G$1" pin="2"/><portref moduleinst="A" port="IN"/>
          <wire x1="-25.4" y1="5.08" x2="-15.24" y2="5.08" width="0.15" layer="91"/></segment></net>
        <net name="N$1" class="0"><segment><portref moduleinst="A" port="MID"/><portref moduleinst="B" port="IN"/>
          <wire x1="15.24" y1="0" x2="15.24" y2="-55.88" width="0.15" layer="91"/></segment></net></nets></sheet>"#,
    );
    expect(
        &i,
        &[
            ("/START", "A:R1.1 R1.2"),
            ("/A/MID", "A:R1.2 A:R2.1 R101.1"),
            ("/B/MID", "R101.2 R102.1"),
        ],
    );
    let s = schematic(&i);
    assert_eq!((s.pages.len(), s.uses().len()), (2, 3));
    let sides = |i: usize| s.pages[0].sheets[i].pins.iter().map(|p| p.side).collect::<Vec<_>>();
    assert_eq!((sides(0), sides(1)), (vec![Way::Left, Way::Right], vec![Way::Right, Way::Left]));
}

#[test]
fn versions_with_other_parts() {
    let i = design(
        r#"<variantdefs><variantdef name="Small" current="no"/></variantdefs>"#,
        r#"<part name="R1" library="Own" deviceset="R" device="0603" value="1k"><variant name="Small" populate="no"/></part>
        <part name="R2" library="Own" deviceset="R" device="0603" value="1k"><variant name="Small" value="5k"/></part>"#,
        r#"<sheet><instances><instance part="R1" gate="G$1" x="0" y="0"/><instance part="R2" gate="G$1" x="0" y="-10.16"/></instances></sheet>"#,
    );
    let s = schematic(&i);
    assert_eq!(s.variants, ["Small"]);
    let [r1, r2] = s.pages[0].parts.as_slice() else { panic!() };
    assert!(r1.variants[0].not_fitted && !r2.variants[0].not_fitted);
    assert!(r2.variants[0].fields.contains(&("Value".to_owned(), "5k".to_owned())));
}

/// A schematic and its board: the names of nets and the paths of parts are those of the schematic.
#[test]
fn a_board_with_its_schematic() {
    let head = r#"<?xml version="1.0"?><eagle version="9.6.2"><drawing><layers><layer number="1" name="Top"/><layer number="16" name="Bottom"/></layers>"#;
    let classes = r#"<classes><class number="0" name="default" width="0" drill="0"/><class number="1" name="Wide" width="1" drill="0"/></classes>"#;
    let board = format!(
        r#"{head}<board>{LIBRARY}{classes}<elements><element name="R1" library="Own" package="R" value="1k" x="0" y="0"/>
        <element name="R2" library="Own" package="R" value="2k" x="10" y="0"/></elements><signals>
        <signal name="N$1" class="1"><contactref element="R1" pad="2"/><contactref element="R2" pad="1"/></signal>
        </signals></board></drawing></eagle>"#
    );
    let sheets = format!(
        r#"{head}<schematic>{LIBRARY}{classes}<parts>{PARTS}</parts><sheets><sheet><instances>
        <instance part="R1" gate="G$1" x="0" y="0"/><instance part="R2" gate="G$1" x="20.32" y="0"/></instances><nets>
        <net name="N$1" class="1"><segment><pinref part="R1" gate="G$1" pin="2"/><pinref part="R2" gate="G$1" pin="1"/>
        <wire x1="5.08" y1="0" x2="15.24" y2="0" width="0.15" layer="91"/></segment></net></nets></sheet></sheets></schematic></drawing></eagle>"#
    );
    let other = |name: &str| (name == "a.sch").then(|| sheets.clone().into_bytes());
    let i = crate::import("a", board.as_bytes(), &other).unwrap();
    let b = i.board.as_ref().unwrap();
    assert!(b.nets.contains(&"Net-(R1-Pad2)".to_owned()), "{:?}", b.nets);
    let wide = i.rules.classes.iter().find(|c| c.name == "Wide").unwrap();
    assert_eq!(wide.nets, ["Net-(R1-Pad2)"]);
    let notes = i.report.to_string();
    assert!(
        notes.contains("the schematic and the board agree on all 1 nets of the 2 parts"),
        "{notes}"
    );
    // The other way round it is the same.
    let other = |name: &str| (name == "a.brd").then(|| board.clone().into_bytes());
    let again = crate::import("a", sheets.as_bytes(), &other).unwrap();
    assert_eq!(again.write().files, i.write().files);
    // Alone, the schematic still knows its classes.
    let alone = crate::import("a", sheets.as_bytes(), &|_| None).unwrap();
    let wide = alone.rules.classes.iter().find(|c| c.name == "Wide").unwrap();
    assert_eq!((wide.nets.len(), wide.track_width), (1, Some(1_000_000)));
}

#[test]
fn a_library() {
    let own = LIBRARY.replace("<libraries>", "").replace("</libraries>", "");
    let own = own.replace(
        r#"<technology name="LS"/>"#,
        r#"<technology name="LS"><attribute name="MPN" value="SN74LS00"/></technology>"#,
    );
    let text = format!(
        r#"<?xml version="1.0"?><eagle version="9.6.2"><drawing><layers><layer number="1" name="Top"/>
        <layer number="16" name="Bottom"/></layers>{own}</drawing></eagle>"#
    );
    let library = crate::import_library(text.as_bytes()).expect("a library");
    let field = |name: &str, field: &str| {
        let s = library.symbols.iter().find(|s| s.name == name).expect(name);
        let f = s.fields.iter().find(|f| f.name == field);
        f.map_or("none", |f| f.value.as_str()).to_owned()
    };
    let names: Vec<&str> = library.symbols.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["R0603", "74HC00D", "74LS00D", "GND"]);
    assert_eq!([field("R0603", "Reference"), field("R0603", "Footprint")], ["R", "R"]);
    assert_eq!([field("74LS00D", "Value"), field("74LS00D", "Footprint")], ["74LS00D", "IC"]);
    assert_eq!([field("74HC00D", "MPN"), field("74LS00D", "MPN")], ["none", "SN74LS00"]);
    assert_ne!(library.symbols[3].power, Power::No);
    // Two pads on a short pin: only one number shows, the other pin lies under it.
    let pins = library.symbols[1].items.iter().filter_map(|i| match &i.thing {
        SymbolThing::Pin(p) => Some((p.number.as_str(), p.hidden)),
        _ => None,
    });
    let pins: Vec<_> = pins.collect();
    assert_eq!(pins, [("1", false), ("2", false), ("5", true), ("4", false), ("3", false)]);
    let footprints: Vec<String> = library.footprint_docs().into_iter().map(|(n, _)| n).collect();
    assert_eq!(footprints, ["IC", "R"]);
    // A library is no design, and a design no library.
    assert!(crate::import("a", text.as_bytes(), &|_| None).is_none());
    let board = r#"<eagle version="9"><drawing><board/></drawing></eagle>"#;
    assert!(crate::import_library(board.as_bytes()).is_none());
}
