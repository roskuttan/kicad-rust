use ecad_board::{Board, EditError, Layer};
use ecad_geom::{Angle, pt};
use ecad_sexpr::Style;

const NAMED: &str = r#"(kicad_pcb (version 20260710) (generator "x")
(layers (0 "F.Cu" signal) (2 "B.Cu" signal) (5 "F.SilkS" user) (7 "B.SilkS" user))
(footprint "R" (layer "F.Cu") (uuid "f1") (transform (translate 10 10) (rotate 90) (scale 1 1))
  (property "Reference" "R1" (at 0 -2 90) (layer "F.SilkS") (uuid "p1"))
  (pad "1" smd rect (at 1 0 90) (size 1 2) (layers "F.Cu") (net "A") (uuid "a1")))
(segment (start 0 0) (end 5 0) (width 0.2) (layer "F.Cu") (net "A") (uuid "s1"))
(segment (start 5 0) (end 5 5) (width 0.2) (layer "F.Cu") (net "A") (uuid "s2"))
(gr_text "Hi" (at 1 1) (layer "F.SilkS") (uuid "t1") (effects (font (size 1 1) (thickness 0.1))))
(group "both" (uuid "g1") (members "s1" "s2")))"#;

const NUMBERED: &str = r#"(kicad_pcb (version 20211014) (generator pcbnew)
(layers (0 "Top" signal) (31 "Bottom" signal))
(net 0 "") (net 1 "A")
(segment (start 0 0) (end 5 0) (width 0.2) (layer "Top") (net 1) (tstamp s1))
(zone (net 1) (net_name "A") (layer "Bottom") (tstamp z1) (polygon (pts (xy 0 0) (xy 1 0) (xy 1 1)))))"#;

fn text(b: &Board) -> String {
    b.doc.write(Style::Normal)
}

fn board(s: &str) -> Board {
    Board::parse(s).unwrap()
}

#[test]
fn a_group_moves_once() {
    let mut b = board(NAMED);
    let group = b.others.iter().find(|o| o.0 == "group").unwrap().1;
    let nodes = [group, b.tracks[0].node];
    b.edit("Move", |e| e.translate(&nodes, pt(1_000_000, 0))).unwrap();
    assert_eq!(b.tracks[0].start, pt(1_000_000, 0));
    assert_eq!(b.tracks[1].end, pt(6_000_000, 5_000_000));
}

#[test]
fn a_new_item_joins_the_group_of_another() {
    let mut b = board(NAMED);
    let old = b.tracks[1].node;
    let new = b.edit("Cut", |e| {
        let new = e.add("(segment (start 5 0) (end 6 0) (width 0.2) (layer \"F.Cu\") (uuid \"s3\"))")?;
        e.join_group(new, old)?;
        e.delete(&[old])?;
        Ok(new)
    });
    let out = text(&b);
    assert!(out.contains("(members \"s1\" \"s3\")"), "{out}");
    // Things outside of groups stay alone.
    let label = b.texts[0].node;
    b.edit("Join", |e| e.join_group(new.unwrap(), label)).unwrap();
    assert_eq!(text(&b), out);
}

#[test]
fn part_of_a_footprint_moves_on_the_board() {
    let mut b = board(NAMED);
    let label = b.footprints[0].texts[0].node;
    let before = b.footprints[0].texts[0].position;
    b.edit("Move", |e| e.translate(&[label], pt(3_000_000, 1_000_000))).unwrap();
    assert_eq!(b.footprints[0].texts[0].position, before + pt(3_000_000, 1_000_000));
    assert_eq!(b.footprints[0].transform.translate, pt(10_000_000, 10_000_000));
    let r = b.edit("Flip", |e| e.flip(&[label], pt(0, 0)));
    assert!(matches!(r, Err(EditError::PartOfAnother(_))));
}

#[test]
fn a_failed_edit_changes_nothing() {
    let mut b = board(NAMED);
    let before = text(&b);
    let (track, root) = (b.tracks[0].node, b.doc.root());
    let r = b.edit("Move", |e| {
        e.delete(&[track])?;
        e.translate(&[root], pt(1, 1))
    });
    assert!(matches!(r, Err(EditError::NotAnItem(_))));
    assert_eq!(text(&b), before);
    assert_eq!(b.tracks.len(), 2);
    assert_eq!(b.undo(), None);
}

#[test]
fn deletes_and_brings_back() {
    let mut b = board(NAMED);
    let before = text(&b);
    let nodes = [b.tracks[0].node, b.footprints[0].pads[0].node];
    b.edit("Delete", |e| e.delete(&nodes)).unwrap();
    assert_eq!((b.tracks.len(), b.footprints[0].pads.len()), (1, 0));
    assert!(!text(&b).contains("\"s1\""), "the group still names it");
    assert_eq!(b.next_undo(), Some("Delete"));
    assert_eq!(b.undo().as_deref(), Some("Delete"));
    assert_eq!(text(&b), before);
    assert_eq!((b.tracks.len(), b.footprints[0].pads.len()), (2, 1));
    // The same nodes as before, so what was selected still is.
    assert_eq!([b.tracks[0].node, b.footprints[0].pads[0].node], nodes);
    assert_eq!(b.redo().as_deref(), Some("Delete"));
    assert_eq!(b.tracks.len(), 1);
}

#[test]
fn copies_have_their_own_ids() {
    let mut b = board(NAMED);
    let group = b.others.iter().find(|o| o.0 == "group").unwrap().1;
    let copies = b.edit("Duplicate", |e| e.duplicate(&[group])).unwrap();
    assert_eq!((copies.len(), b.tracks.len()), (3, 4));
    let out = text(&b);
    assert_eq!(out.matches("\"s1\"").count(), 2, "its id and its place in the old group");
    let copy =
        b.others.iter().filter(|o| o.0 == "group").map(|o| o.1).find(|n| *n != group).unwrap();
    // The new group holds the new tracks.
    b.edit("Move", |e| e.translate(&[copy], pt(0, 1_000_000))).unwrap();
    let moved = b.tracks.iter().filter(|t| copies.contains(&t.node)).all(|t| t.start.y > 0);
    assert!(moved && b.tracks.iter().any(|t| t.start.y == 0));
}

#[test]
fn a_new_edit_forgets_what_was_undone() {
    let mut b = board(NAMED);
    let t = [b.tracks[0].node];
    b.edit("One", |e| e.translate(&t, pt(1, 0))).unwrap();
    b.undo();
    assert_eq!(b.next_redo(), Some("One"));
    b.edit("Two", |e| e.rotate(&t, pt(0, 0), Angle(90.0))).unwrap();
    assert_eq!(b.redo(), None);
    b.edit("Nothing", |_| Ok(())).unwrap();
    assert_eq!(b.next_undo(), Some("Two"));
}

#[test]
fn sets_values() {
    let mut b = board(NAMED);
    let (track, label, pad) =
        (b.tracks[0].node, b.footprints[0].texts[0].node, b.footprints[0].pads[0].node);
    let added = b
        .edit("Set", |e| {
            e.set_width(track, 350_000)?;
            e.set_layer(track, Layer::B_CU)?;
            e.set_net(track, "New \"net\"")?;
            e.set_net(pad, "")?;
            e.set_text(label, "R2")?;
            e.set_locked(track, true)?;
            e.add("(via (at 1 2) (size 0.6) (drill 0.3) (layers \"F.Cu\" \"B.Cu\") (net \"A\"))")
        })
        .unwrap();
    let t = &b.tracks[0];
    assert_eq!((t.width, t.layer, t.locked), (350_000, Layer::B_CU, true));
    assert_eq!(b.nets[t.net.0 as usize], "New \"net\"");
    assert_eq!(b.footprints[0].reference(), "R2");
    assert_eq!(b.nets[b.footprints[0].pads[0].net.0 as usize], "");
    assert_eq!(b.vias[0].node, added);
    let again = board(&text(&b));
    assert_eq!(again.tracks[0].width, 350_000);
    assert_eq!(again.vias.len(), 1);
}

#[test]
fn older_files_number_their_nets_and_name_their_layers() {
    let mut b = board(NUMBERED);
    let before = text(&b);
    let (track, zone) = (b.tracks[0].node, b.zones[0].node);
    b.edit("Net", |e| {
        e.set_net(track, "B")?;
        e.set_net(zone, "B")?;
        e.flip(&[track], pt(0, 0))
    })
    .unwrap();
    let out = text(&b);
    assert!(out.contains("(net 2 \"B\")") && out.contains("(net_name \"B\")"), "{out}");
    let again = board(&out);
    for b in [&b, &again] {
        assert_eq!(b.nets[b.tracks[0].net.0 as usize], "B");
        assert_eq!(b.nets[b.zones[0].net.0 as usize], "B");
        assert_eq!(b.tracks[0].layer, Layer::B_CU);
    }
    assert!(out.contains("(layer \"Bottom\")") && !out.contains("(layer \"B.Cu\")"));
    b.undo();
    assert_eq!(text(&b), before);
}

#[test]
fn an_edit_sees_what_it_did() {
    let mut b = board(NAMED);
    let before = text(&b);
    let (track, part) = (b.tracks[0].node, b.footprints[0].node);
    let work = |e: &mut ecad_board::Edit| {
        e.translate(&[part], pt(1_000_000, 0))?;
        e.set_net(track, "New")?;
        assert_eq!(e.board().footprints[0].transform.translate, pt(10_000_000, 10_000_000));
        assert_eq!(e.refresh().footprints[0].transform.translate, pt(11_000_000, 10_000_000));
        let via = e.add("(via (at 1 2) (size 0.6) (drill 0.3) (layers \"F.Cu\" \"B.Cu\") (net \"A\"))")?;
        assert_eq!(e.refresh().vias.len(), 1);
        e.translate(&[via], pt(0, 1_000_000))?;
        e.delete(&[track])
    };
    b.edit("Work", work).unwrap();
    assert_eq!((b.vias[0].position, b.tracks.len()), (pt(1_000_000, 3_000_000), 1));
    assert_eq!(b.undo().as_deref(), Some("Work"));
    assert_eq!((text(&b), b.vias.len(), b.tracks.len()), (before.clone(), 0, 2));
    assert_eq!(b.footprints[0].transform.translate, pt(10_000_000, 10_000_000));
    b.redo();
    assert_eq!((b.vias.len(), b.tracks.len()), (1, 1));
    b.undo();

    let mut b = board(NAMED);
    for stop in [true, false] {
        if stop {
            let r = b.edit("Work", |e| {
                work(e)?;
                e.refresh();
                Err::<(), _>(EditError::Stopped)
            });
            assert!(matches!(r, Err(EditError::Stopped)));
        } else {
            b.try_out(work).unwrap();
        }
        assert_eq!((&text(&b), b.vias.len(), b.tracks.len()), (&before, 0, 2));
        assert_eq!(b.nets, ["", "A"]);
        assert_eq!(b.footprints[0].transform.translate, pt(10_000_000, 10_000_000));
        assert_eq!(b.next_undo(), None);
    }
}

#[test]
fn what_follows_from_a_change_is_undone_with_it() {
    let mut b = board(NAMED);
    let before = text(&b);
    let t = [b.tracks[0].node];
    let new = b.edit("One", |e| {
        e.translate(&t, pt(1, 0))?;
        e.add("(via (at 1 2) (size 0.6) (drill 0.3) (layers \"F.Cu\" \"B.Cu\") (net \"A\"))")
    });
    let new = [new.unwrap()];
    b.edit_along("Two", |e| {
        e.translate(&t, pt(0, 5))?;
        e.translate(&new, pt(7, 0))
    })
    .unwrap();
    let after = text(&b);
    for _ in 0..2 {
        assert_eq!(b.undo().as_deref(), Some("One"));
        assert_eq!((text(&b), b.next_undo()), (before.clone(), None));
        assert_eq!(b.redo().as_deref(), Some("One"));
        assert_eq!(text(&b), after);
        assert_eq!(b.vias.last().unwrap().position, pt(1_000_007, 2_000_000));
    }
    // With nothing to belong to, it is a change of its own.
    b.undo();
    b.edit_along("Three", |e| e.translate(&t, pt(9, 0))).unwrap();
    assert_eq!((b.next_undo(), b.next_redo()), (Some("Three"), None));
}

#[test]
fn a_board_that_takes_the_place_of_another_goes_with_one_undo() {
    let part = r#"(gr_text "HI" (at 1 1) (layer "F.SilkS") (effects (font (size 1 1))))"#;
    let texts = |b: &Board| b.texts.len();
    let mut old = Board::blank();
    old.edit("One", |e| e.add(part)).unwrap();
    old.edit("Two", |e| e.add(part)).unwrap();
    old.undo();

    let mut new = Board::blank();
    for _ in 0..3 {
        new.edit("Step", |e| e.add(part)).unwrap();
    }
    let mut b = new.in_place_of(old, "All at once");
    assert_eq!((texts(&b), b.next_undo()), (3, Some("All at once")));
    // What follows from it belongs to it.
    b.edit_along("Follows", |e| e.add(part)).unwrap();
    assert_eq!(b.next_undo(), Some("All at once"));
    b.edit("Later", |e| e.add(part)).unwrap();
    assert_eq!(b.undo().as_deref(), Some("Later"));
    assert_eq!(b.undo().as_deref(), Some("All at once"));
    // What was undone before that is gone, and the way on leads to the new board.
    assert_eq!((texts(&b), b.next_undo(), b.next_redo()), (1, Some("One"), Some("All at once")));
    b.undo();
    assert_eq!((texts(&b), b.redo().as_deref()), (0, Some("One")));
    assert_eq!(b.redo().as_deref(), Some("All at once"));
    assert_eq!((texts(&b), b.next_redo()), (4, Some("Later")));
    b.redo();
    assert_eq!(texts(&b), 5);
    b.undo();
    b.undo();
    b.edit("Another way", |e| e.add(part)).unwrap();
    assert_eq!(b.next_redo(), None);
}
