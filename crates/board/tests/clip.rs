//! Copying a part of a board to another one.

use ecad_board::{Board, Layer, NetId};
use ecad_geom::pt;
use ecad_sexpr::{NodeId, Style};
use std::collections::HashSet;

const NEW: &str = r#"(kicad_pcb (version 20260710) (generator "x")
(layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (2 "B.Cu" signal) (5 "F.SilkS" user) (7 "B.SilkS" user))
(footprint "R" (layer "F.Cu") (uuid "f1") (transform (translate 10 10) (rotate 90) (scale 1 1))
  (property "Reference" "R1" (at 0 -2 90) (layer "F.SilkS") (uuid "p1"))
  (path "/abc")
  (pad "1" smd rect (at 1 0 90) (size 1 2) (layers "F.Cu") (net "A") (uuid "a1")))
(footprint "C" (layer "B.Cu") (uuid "f2") (transform (translate 20 10) (rotate 30) (scale 1 1))
  (property "Reference" "C1" (at 0 -2 30) (layer "B.SilkS") (uuid "p2"))
  (pad "1" smd rect (at 1 0 30) (size 1 2) (layers "B.Cu") (net "B") (uuid "a2")))
(segment (start 0 0) (end 5 0) (width 0.2) (layer "F.Cu") (net "A") (uuid "s1"))
(segment (start 5 0) (end 5 5) (width 0.2) (layer "In1.Cu") (net "A") (uuid "s2"))
(group "both" (uuid "g1") (members "s1" "f1")))"#;

const OLD: &str = r#"(kicad_pcb (version 20211014) (generator pcbnew)
(layers (0 "Top" signal) (31 "Bottom" signal) (36 "B.SilkS" user) (37 "F.SilkS" user))
(net 0 "") (net 1 "Z") (net 2 "A"))"#;

fn all(b: &Board) -> Vec<NodeId> {
    let parts = b.footprints.iter().map(|f| f.node);
    let groups = b.others.iter().filter(|o| o.0 == "group").map(|o| o.1);
    parts.chain(b.tracks.iter().map(|t| t.node)).chain(groups).collect()
}

fn net(b: &Board, id: NetId) -> &str {
    &b.nets[id.0 as usize]
}

fn ids(text: &str) -> Vec<&str> {
    let words = text.split(['(', ')']).filter_map(|w| w.trim().strip_prefix("uuid "));
    words.collect()
}

#[test]
fn an_excerpt_is_a_board_with_only_what_was_chosen() {
    let b = Board::parse(NEW).unwrap();
    let some = Board::parse(b.excerpt(&[b.footprints[1].node])).unwrap();
    assert_eq!((some.footprints.len(), some.tracks.len()), (1, 0));
    assert_eq!(some.footprints[0].reference(), "C1");
    // A group brings its members.
    let group = b.others.iter().find(|o| o.0 == "group").unwrap().1;
    let some = Board::parse(b.excerpt(&[group])).unwrap();
    assert_eq!((some.footprints.len(), some.tracks.len()), (1, 1));
}

#[test]
fn pasting_twice_makes_things_of_their_own() {
    let mut b = Board::parse(NEW).unwrap();
    let before = b.doc.write(Style::Normal);
    let clip = Board::parse(b.excerpt(&all(&b))).unwrap();
    for _ in 0..2 {
        let pasted = b.edit("Paste", |e| e.paste(&clip)).unwrap();
        assert_eq!((pasted.nodes.len(), pasted.left_out), (5, 0));
    }
    assert_eq!((b.footprints.len(), b.tracks.len()), (6, 6));
    let text = b.doc.write(Style::Normal);
    let ids = ids(&text);
    assert_eq!(ids.iter().collect::<HashSet<_>>().len(), ids.len(), "{text}");
    let members: Vec<_> = text.split("(members").skip(1).collect();
    assert_eq!(members.len(), 3);
    assert_eq!(members.iter().filter(|m| m.contains("\"s1\"")).count(), 1);
    b.undo();
    b.undo();
    assert_eq!(b.doc.write(Style::Normal), before);
}

#[test]
fn an_older_board_gets_them_in_its_own_form() {
    let from = Board::parse(NEW).unwrap();
    let mut to = Board::parse(OLD).unwrap();
    let pasted = to.edit("Paste", |e| e.paste(&from)).unwrap();
    // There is no inner layer here.
    assert_eq!((pasted.nodes.len(), pasted.left_out), (4, 1));
    let text = to.doc.write(Style::Normal);
    for word in ["uuid", "transform", "property", "\"F.Cu\"", "\"B.Cu\"", "(net \"A\")"] {
        assert!(!text.contains(word), "{word} in {text}");
    }
    let again = Board::parse(text.as_str()).unwrap();
    for board in [&to, &again] {
        assert_eq!(board.footprints.len(), 2);
        for (new, old) in board.footprints.iter().zip(&from.footprints) {
            assert_eq!(new.reference(), old.reference());
            assert_eq!(new.side, old.side);
            assert_eq!(new.transform.translate, old.transform.translate);
            let (a, b) = (new.transform.rotate.0, old.transform.rotate.0);
            assert!((a - b).rem_euclid(360.0) < 1e-6, "{a} {b}");
            assert_eq!(new.pads[0].position, old.pads[0].position);
            assert_eq!(net(board, new.pads[0].net), net(&from, old.pads[0].net));
            assert_eq!(new.texts[0].position, old.texts[0].position);
        }
        assert_eq!(board.tracks[0].layer, Layer::F_CU);
        assert_eq!(net(board, board.tracks[0].net), "A");
        assert!(text.contains("(path \"/abc\")"), "{text}");
    }
}

#[test]
fn a_newer_board_gets_them_in_its_own_form() {
    let from = Board::parse(
        r#"(kicad_pcb (version 20211014) (generator pcbnew)
(layers (0 "Top" signal) (31 "Bottom" signal) (36 "B.SilkS" user) (37 "F.SilkS" user))
(net 0 "") (net 1 "Z") (net 2 "A")
(footprint "R" locked (layer "Bottom") (tstamp f1) (at 10 10 90)
  (fp_text reference "R1" (at 0 -2 90) (layer "B.SilkS") (tstamp p1)
    (effects (font (size 1 1) (thickness 0.1)) (justify mirror)))
  (pad "1" smd rect (at 1 0 90) (size 1 2) (layers "Bottom") (net 2 "A") (tstamp a1)))
(segment (start 0 0) (end 5 0) (width 0.2) (layer "Top") (net 1) (tstamp s1)))"#,
    )
    .unwrap();
    let mut to = Board::parse(NEW).unwrap();
    let pasted = to.edit("Paste", |e| e.paste(&from)).unwrap();
    assert_eq!((pasted.nodes.len(), pasted.left_out), (2, 0));
    let part = to.footprints.iter().find(|f| f.node == pasted.nodes[0]).unwrap();
    assert_eq!((part.reference(), part.side, part.locked), ("R1", Layer::B_CU, true));
    assert_eq!(part.transform.translate, pt(10_000_000, 10_000_000));
    assert_eq!(part.pads[0].position, from.footprints[0].pads[0].position);
    assert_eq!(net(&to, part.pads[0].net), "A");
    let text = to.doc.write(Style::Normal);
    assert!(!text.contains("tstamp") && !text.contains("\"Bottom\""), "{text}");
    assert_eq!(net(&to, to.tracks.last().unwrap().net), "Z");
}

#[test]
fn copies_of_parts_get_free_names() {
    let mut b = Board::parse(NEW).unwrap();
    let clip = b.clone();
    for _ in 0..2 {
        b.edit("Paste", |e| {
            let pasted = e.paste(&clip)?;
            e.number_copies(&pasted.nodes)
        })
        .unwrap();
    }
    let names: Vec<_> = b.footprints.iter().map(|f| f.reference()).collect();
    assert_eq!(names, ["R1", "C1", "R2", "C2", "R3", "C3"]);
    // One part for each symbol.
    assert_eq!(b.doc.write(Style::Normal).matches("(path").count(), 1);
}

/// Put the paths of boards in a file and name it in `ECAD_BOARDS`.
#[test]
#[ignore = "for lists of boards"]
fn whole_boards_go_over() {
    let list = std::fs::read_to_string(std::env::var("ECAD_BOARDS").unwrap()).unwrap();
    let mut wrong = 0;
    for path in list.lines() {
        let Ok(from) = Board::parse(std::fs::read_to_string(path).unwrap()) else { continue };
        let same = "(kicad_pcb (version 20211014) (generator pcbnew) (layers (0 \"F.Cu\" signal) (31 \"B.Cu\" signal)) (net 0 \"\"))";
        let newest = "(kicad_pcb (version 20260710) (generator \"x\") (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal)))";
        for (name, empty) in [("6", same), ("11", newest)] {
            let mut to = Board::parse(empty).unwrap();
            let clip = Board::parse(from.excerpt(&all(&from))).unwrap();
            let pasted = match to.edit("Paste", |e| e.paste(&clip)) {
                Ok(p) => p,
                Err(e) => {
                    println!("{path} {name}: {e}");
                    wrong += 1;
                    continue;
                }
            };
            let to = Board::parse(to.doc.write(Style::Normal)).unwrap();
            let mut bad = Vec::new();
            for (a, b) in from.footprints.iter().zip(&to.footprints) {
                let pads = a.pads.iter().zip(&b.pads).all(|(p, q)| {
                    let d = p.position - q.position;
                    d.x.abs().max(d.y.abs()) < 100
                        && net(&from, p.net) == net(&to, q.net)
                        && p.number == q.number
                });
                if !pads || a.pads.len() != b.pads.len() || a.side != b.side {
                    bad.push(a.reference().to_owned());
                }
            }
            let parts = from.footprints.len() == to.footprints.len();
            let tracks = from.tracks.len() == to.tracks.len() + pasted.left_out;
            if !bad.is_empty() || !parts || !tracks {
                wrong += 1;
                println!(
                    "{path} {name}: parts {parts} tracks {tracks} {} {:?}",
                    bad.len(),
                    bad.iter().take(3).collect::<Vec<_>>()
                );
            }
        }
    }
    assert_eq!(wrong, 0);
}
