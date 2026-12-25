use ecad_sexpr::{Doc, ErrorKind, Kind, Style};

fn doc(s: &str) -> Doc {
    Doc::parse(s).unwrap()
}

#[test]
fn lays_out_like_kicad() {
    let d = doc("(a (b 1 2)(c \"x y\" (d)) (pts (xy 1 2) (xy 3 4)))");
    assert_eq!(
        d.write(Style::Normal),
        "(a\n\t(b 1 2)\n\t(c \"x y\"\n\t\t(d)\n\t)\n\t(pts\n\t\t(xy 1 2) (xy 3 4)\n\t)\n)\n"
    );
}

#[test]
fn compact_style_keeps_fonts_on_one_line() {
    let d = doc("(t (effects (font (size 1 1) (thickness 0.15)) (justify left)))");
    assert_eq!(
        d.write(Style::CompactText),
        "(t\n\t(effects\n\t\t(font (size 1 1) (thickness 0.15))\n\t\t(justify left)\n\t)\n)\n"
    );
}

#[test]
fn keeps_tokens_exactly() {
    let src = "(a \"q\\\"u\\\\\" 1.50 -0 1e5 |b64+/=| \"line\\n\" (unknown_future_token yes))";
    let d = doc(src);
    assert!(d.same_tokens(&doc(&d.write(Style::Normal))));
    assert_eq!(d.text(d.arg(d.root(), 0).unwrap()), "q\"u\\");
    assert_eq!(d.raw(d.arg(d.root(), 1).unwrap()), "1.50");
}

#[test]
fn comments_are_kept_before_the_list_and_skipped_inside() {
    let d = doc("# first\n#second\n(a\n  # not a token\n 1#2)\n");
    assert_eq!(d.comments(), ["# first", "#second"]);
    assert_eq!(d.write(Style::Normal), "# first\n#second\n(a 1#2)\n");
}

#[test]
fn edits() {
    let mut d = doc("(net 1 \"GND\" (keep me))");
    let root = d.root();
    let name = d.arg(root, 1).unwrap();
    d.set_str(name, "V\"CC");
    let num = d.arg(root, 0).unwrap();
    assert!(d.remove(root, num));
    assert!(!d.remove(root, num));
    let extra = d.new_from_text("(uuid \"abc\")").unwrap();
    d.append(root, extra);
    let z = d.new_atom("z");
    d.insert_after(name, z);
    assert_eq!(d.write(Style::Normal), "(net \"V\\\"CC\" z\n\t(keep me)\n\t(uuid \"abc\")\n)\n");
}

#[test]
fn removing_every_child_leaves_an_empty_list() {
    let mut d = doc("(a b)");
    let root = d.root();
    let b = d.arg(root, 0).unwrap();
    let a = d.children(root).next().unwrap();
    assert!(d.remove(root, b) && d.remove(root, a));
    assert_eq!(d.children(root).count(), 0);
    let c = d.new_atom("c");
    d.append(root, c);
    assert_eq!(d.write(Style::Normal), "(c)\n");
}

#[test]
fn deep_nesting_does_not_overflow_the_stack() {
    let n = 200_000;
    let d = doc(&("(".repeat(n) + &")".repeat(n)));
    assert_eq!(d.node_count(), n);
    let mut e = doc("(x)");
    let copy = e.import(&d, d.root());
    assert_eq!(e.kind(copy), Kind::List);
    assert!(d.same_tokens(&d.clone()));
}

#[test]
fn errors_say_where() {
    let e = Doc::parse("(a\n  \"never ends)").unwrap_err();
    assert_eq!((e.kind, e.line, e.column), (ErrorKind::UnterminatedString, 2, 3));
    assert_eq!(Doc::parse("(a\n (b)").unwrap_err().kind, ErrorKind::UnclosedList);
    assert_eq!(doc("(a)\n )").trailing_text().map(|e| (e.line, e.column)), Some((2, 2)));
    assert_eq!(Doc::parse(")").unwrap_err().kind, ErrorKind::ExpectedList);
    assert_eq!(Doc::parse("a").unwrap_err().kind, ErrorKind::ExpectedList);
    assert_eq!(Doc::parse(" \n").unwrap_err().kind, ErrorKind::Empty);
    assert_eq!(Doc::parse("(a \"x\\").unwrap_err().kind, ErrorKind::UnterminatedString);
}

#[test]
fn reads_rule_files() {
    let (d, roots) = Doc::parse_many("(version 1)\n# why\n(rule a)\n(rule b)").unwrap();
    assert_eq!(roots.iter().map(|&r| d.head(r).unwrap()).collect::<Vec<_>>(), ["version", "rule", "rule"]);
    assert_eq!(Doc::parse_many("(a) b").unwrap_err().kind, ErrorKind::ExpectedList);
}

#[test]
fn edits_can_be_taken_back_and_repeated() {
    let mut doc = Doc::parse("(a (b 1) (c 2) (d 3) (e 4))").unwrap();
    let before = doc.write(Style::default());
    let root = doc.root();
    let (b, c, d) = (
        doc.find(root, "b").unwrap(),
        doc.find(root, "c").unwrap(),
        doc.find(root, "d").unwrap(),
    );

    doc.record_changes();
    let one = doc.arg(b, 0).unwrap();
    doc.set_atom(one, "10");
    doc.set_atom(one, "11");
    doc.remove_where(root, |_, n| n == c || n == d);
    let copy = doc.copy(b);
    doc.append(root, copy);
    let mut changes = doc.take_changes();
    let after = doc.write(Style::default());
    assert!(doc.same_tokens(&Doc::parse("(a (b 11) (e 4) (b 11))").unwrap()));

    for _ in 0..2 {
        doc.exchange(&mut changes);
        assert_eq!(doc.write(Style::default()), before);
        doc.exchange(&mut changes);
        assert_eq!(doc.write(Style::default()), after);
    }
}

#[test]
fn the_ends_of_a_list_can_be_removed() {
    let mut doc = Doc::parse("(a 1 2 3 4 5)").unwrap();
    let root = doc.root();
    doc.remove_where(root, |doc, n| matches!(doc.raw(n), "a" | "3" | "5"));
    assert!(doc.same_tokens(&Doc::parse("(1 2 4)").unwrap()));
    doc.remove_where(root, |_, _| true);
    assert!(doc.same_tokens(&Doc::parse("()").unwrap()));
}

#[test]
fn a_bracket_that_kicad_forgot_is_put_back() {
    let d = doc("(pad (teardrops (curved_edges no)filter_ratio 0.9) (enabled yes)) (uuid \"1\"))");
    assert!(d.same_tokens(&doc("(pad (teardrops (curved_edges no) (filter_ratio 0.9) (enabled yes)) (uuid \"1\"))")));
    assert!(d.trailing_text().is_none());
}
