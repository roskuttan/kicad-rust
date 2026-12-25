use ecad_board::{Board, Footprint};
use ecad_geom::Pt;
use ecad_sexpr::{Doc, Style};
use std::fs;
use std::path::Path;

const LIBRARY: &str = r#"(footprint "Two" (version 20260101) (generator "test") (layer "F.Cu")
  (property "Reference" "REF**" (at 0 -2 0) (layer "F.SilkS") (uuid "00000000-0000-0000-0000-000000000001")
    (effects (font (size 1 1) (thickness 0.15))))
  (property "Value" "Two" (at 0 2 0) (layer "F.Fab") (uuid "00000000-0000-0000-0000-000000000002")
    (effects (font (size 1 1) (thickness 0.15))))
  (attr smd)
  (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (uuid "00000000-0000-0000-0000-000000000003"))
  (pad "2" smd rect (at 4 0) (size 1 1) (layers "F.Cu" "F.Mask") (uuid "00000000-0000-0000-0000-000000000004")))"#;

/// The same two pads, turned by 90 degrees and with another origin.
fn turned() -> String {
    LIBRARY
        .replace("\"Two\"", "\"Turned\"")
        .replace("(at 0 0)", "(at 1 2)")
        .replace("(at 4 0)", "(at 1 -2)")
}

fn board(version: u32) -> Board {
    Board::parse(format!(
        r#"(kicad_pcb (version {version}) (generator "test") (general (thickness 1.6)) (paper "A4")
  (layers (0 "F.Cu" signal) (31 "B.Cu" signal) (37 "F.SilkS" user) (36 "B.SilkS" user) (39 "F.Mask" user)
    (38 "B.Mask" user) (49 "F.Fab" user) (48 "B.Fab" user))
  (net 0 "") (net 1 "A"))"#
    ))
    .unwrap()
}

fn doc(s: &str) -> Doc {
    Doc::parse(s).unwrap()
}

fn pads(f: &Footprint) -> Vec<Pt> {
    f.pads.iter().map(|p| p.position).collect()
}

#[test]
fn a_library_footprint_becomes_part_of_the_board() {
    for version in [20171130, 20211014, 20221018, 20241229, 20260901] {
        let mut board = board(version);
        let before = board.doc.write(Style::Normal);
        let node = board.edit("Add", |e| e.add_footprint(&doc(LIBRARY), "Lib:Two")).unwrap();
        let f = &board.footprints[0];
        assert_eq!((f.node, f.lib_id.as_str(), f.pads.len()), (node, "Lib:Two", 2));
        let written = board.doc.write(Style::Normal);
        assert!(
            !written.contains("00000000-0000-0000-0000-00000000000"),
            "every part gets its own id"
        );
        assert_eq!(written.contains("(property \"Reference\""), version >= 20230620, "{version}");
        assert_eq!(Board::parse(written).unwrap().footprints[0].reference(), "REF**");
        board.undo();
        assert_eq!(board.doc.write(Style::Normal), before);
    }
}

#[test]
fn pads_stay_where_they_are_when_the_footprint_changes() {
    for back in [false, true] {
        let mut board = board(20241229);
        let old = board.edit("Add", |e| {
            let node = e.add_footprint(&doc(LIBRARY), "Lib:Two")?;
            e.set_field(node, "Reference", "R5")?;
            e.rotate(&[node], Pt::default(), ecad_geom::Angle(30.0))?;
            e.translate(&[node], Pt { x: 50_000_000, y: 40_000_000 })?;
            if back {
                e.flip(&[node], Pt { x: 50_000_000, y: 40_000_000 })?;
            }
            Ok::<_, ecad_board::EditError>(node)
        });
        let old = old.unwrap();
        let was = board.footprints[0].clone();
        board.edit("Net", |e| e.set_net(was.pads[1].node, "A")).unwrap();
        let source = turned();
        board.edit("Change", |e| e.replace_footprint(old, &doc(&source), "Lib:Turned")).unwrap();
        assert_eq!(board.footprints.len(), 1);
        let now = &board.footprints[0];
        assert_eq!((now.reference(), now.side), ("R5", was.side));
        assert_eq!(board.nets[now.pads[1].net.0 as usize], "A");
        for (a, b) in pads(now).into_iter().zip(pads(&was)) {
            assert!((a.x - b.x).abs() <= 2 && (a.y - b.y).abs() <= 2, "{a:?} {b:?}");
        }
    }
}

/// Puts the footprints of the files in `ECAD_FOOTPRINTS` on each board of `ECAD_BOARDS`, and
/// writes the boards to the folder `ECAD_OUT`, for KiCad to read.
#[test]
fn boards_of_every_version() {
    let list = |name| std::env::var(name).ok().map(|f| fs::read_to_string(f).unwrap());
    let (Some(boards), Some(files)) = (list("ECAD_BOARDS"), list("ECAD_FOOTPRINTS")) else {
        return;
    };
    let Ok(out) = std::env::var("ECAD_OUT") else { return };
    let sources: Vec<Doc> = files.lines().map(|f| doc(&fs::read_to_string(f).unwrap())).collect();
    for path in boards.lines() {
        let Ok(mut board) = Board::open(Path::new(path)) else { continue };
        let done = board.edit("Add", |e| {
            for (i, source) in sources.iter().enumerate() {
                let node = e.add_footprint(source, &format!("Lib:N{i}"))?;
                e.set_field(node, "Maker", "Somebody")?;
                e.rotate(&[node], Pt::default(), ecad_geom::Angle(90.0))?;
                if i % 2 == 0 {
                    e.flip(&[node], Pt::default())?;
                }
                if i % 3 == 0 {
                    e.replace_footprint(node, &sources[(i + 1) % sources.len()], "Lib:Other")?;
                }
            }
            Ok::<_, ecad_board::EditError>(())
        });
        done.unwrap_or_else(|e| panic!("{path}: {e}"));
        let name = format!("{}.kicad_pcb", board.version);
        fs::write(Path::new(&out).join(name), board.doc.write(Style::Normal)).unwrap();
    }
}
