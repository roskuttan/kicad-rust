//! What is printed on a board, against the parts that are really there.
//!
//! No rule check looks at this: a board with "C1" beside C5 passes them all, and is then soldered or
//! repaired wrongly. Names that follow their part can't be wrong, but texts that someone typed can,
//! and any name can stand beside another part. Marks for pin 1 and for the plus side come from the
//! footprint, which can differ from the symbol.

use crate::text::list;
use ecad_arrange::labels::{self, body, gap, letters, seems_of};
use ecad_board::{Board, Footprint, Layer, Text};
use ecad_geom::{MM, Nm, Pt, Rect, pt};
use ecad_guide::{Basis, Fix, Level, Mark, Tip};
use ecad_roles::{Kind, NetKind, Roles};
use ecad_sexpr::NodeId;
use ecad_shape::item::{self, drawing};
use std::collections::{BTreeMap, HashMap, HashSet};

const MAX_ERROR: Nm = 20_000;
const SILK: [Layer; 2] = [Layer::F_SILK, Layer::B_SILK];
/// A text that someone typed counts for the parts around it up to here.
const REACH: f64 = 3.0;
/// Names were left out on purpose if fewer parts than this have one.
const MOST: f64 = 0.7;

fn middle(r: &Rect) -> Pt {
    pt(r.min.x / 2 + r.max.x / 2, r.min.y / 2 + r.max.y / 2)
}

struct Part<'a> {
    f: &'a Footprint,
    name: String,
    kind: Kind,
    /// Its pads and what is drawn of its body, on the front and on the back.
    body: [Rect; 2],
}

struct Print<'a> {
    text: &'a Text,
    side: usize,
    bounds: Rect,
    /// The part that it is a piece of.
    of: Option<usize>,
    /// Whether it is the part's name whatever that is.
    follows: bool,
}

struct Picture<'a> {
    parts: Vec<Part<'a>>,
    prints: Vec<Print<'a>>,
    by_name: HashMap<String, Vec<usize>>,
}

impl<'a> Picture<'a> {
    fn of(board: &'a Board, roles: &Roles) -> Picture<'a> {
        let part = |(f, r): (&'a Footprint, &ecad_roles::Part)| Part { f, name: f.reference().trim().to_owned(), kind: r.kind, body: body(f) };
        let parts: Vec<Part> = board.footprints.iter().zip(&roles.parts).map(part).collect();
        let mut by_name: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, p) in parts.iter().enumerate().filter(|(_, p)| !p.f.pads.is_empty() && letters(&p.name).is_some()) {
            by_name.entry(p.name.clone()).or_default().push(i);
        }
        let print = |text: &'a Text, of: Option<usize>| {
            let side = SILK.iter().position(|&l| l == text.layer).filter(|_| text.visible)?;
            let bounds = item::text(text, &text.text, MAX_ERROR).bounds();
            let follows = text.field.as_deref() == Some("Reference") || text.text.contains("${REFERENCE}");
            (!bounds.is_empty()).then_some(Print { text, side, bounds, of, follows })
        };
        let own = board.footprints.iter().enumerate().flat_map(|(i, f)| f.texts.iter().map(move |t| (t, Some(i))));
        let all = own.chain(board.texts.iter().map(|t| (t, None)));
        Picture { prints: all.filter_map(|(t, of)| print(t, of)).collect(), parts, by_name }
    }

    /// Whether the right name of a part is on the board, wherever.
    fn is_named(&self, part: usize) -> bool {
        let name = &self.parts[part].name;
        self.prints.iter().any(|p| (p.of == Some(part) && p.follows) || p.text.text.trim() == name)
    }

    /// The nearest part on a side whose name has the same letters as `like`, and how far away it is. Nobody
    /// takes a "C5" for the name of a chip.
    fn nearest(&self, side: usize, r: &Rect, like: &str, but: Option<usize>) -> Option<(usize, f64)> {
        let is_one = |(i, p): &(usize, &Part)| {
            Some(*i) != but && !p.body[side].is_empty() && letters(&p.name) == Some(like) && !is_silent(p.kind)
        };
        let all = self.parts.iter().enumerate().filter(is_one).map(|(i, p)| (i, gap(r, &p.body[side])));
        // Of several that it lies on, the one whose middle is nearest.
        let far = |i: usize| middle(&self.parts[i].body[side]).distance(middle(r));
        all.min_by(|a, b| a.1.total_cmp(&b.1).then(far(a.0).total_cmp(&far(b.0))))
    }
}

/// Parts that nobody looks for by name.
fn is_silent(kind: Kind) -> bool {
    matches!(kind, Kind::MountingHole | Kind::Fiducial | Kind::Graphic | Kind::NetTie | Kind::TestPoint | Kind::Shield)
}

/// Tips about names and marks on the board that would mislead whoever solders or repairs it.
pub fn names(board: &Board, roles: &Roles) -> Vec<Tip> {
    let picture = Picture::of(board, roles);
    let mut tips = typed(&picture);
    tips.extend(twice(&picture));
    tips.extend(strayed(board, &picture));
    tips.extend(missing(&picture));
    tips.extend(marks(board, roles, &picture));
    tips
}

/// Texts that someone typed and that are the name of another part, or of none.
fn typed(p: &Picture) -> Vec<Tip> {
    let mut tips = Vec::new();
    for print in p.prints.iter().filter(|t| !t.follows) {
        let text = print.text.text.trim();
        let Some(like) = letters(text) else { continue };
        // The part that people will take it for.
        let part = match print.of {
            // Names of pins, such as D1 on a header, have other letters than the part.
            Some(i) if letters(&p.parts[i].name) == Some(like) => i,
            Some(_) => continue,
            None => match p.nearest(print.side, &print.bounds, like, None) {
                Some((i, far)) if far < REACH => i,
                _ => continue,
            },
        };
        let right = &p.parts[part].name;
        let is_near = |&i: &usize| gap(&print.bounds, &p.parts[i].body[print.side]) < REACH;
        // Beside its own part, or between several, it can well be right.
        if right == text || (print.of.is_none() && p.by_name.get(text).is_some_and(|all| all.iter().any(is_near))) {
            continue;
        }
        // A loose text can mean anything, as long as the part has its right name too.
        if print.of.is_none() && p.is_named(part) && !p.by_name.contains_key(text) {
            continue;
        }
        let where_else = match p.by_name.contains_key(text) {
            true => format!("{text} is another part, somewhere else on the board"),
            false => format!("there is no {text}"),
        };
        let says = format!("This text was typed by hand and does not follow the part. The part there is {right}, and {where_else}. Whoever solders or repairs the board will take the wrong one.");
        let tip = Tip::new("wrong-name", Level::Problem, format!("{right} is printed as {text}")).says(says);
        let tip = tip.about([p.parts[part].f.node, print.text.node]).marks(outline(print)).at(middle(&print.bounds));
        let (node, named, right) = (print.text.node, p.is_named(part), right.clone());
        let fix = match named {
            true => Fix::board("Take the wrong name away", move |e| e.delete(&[node])),
            false => Fix::board(&format!("Print {right}"), move |e| e.set_text(node, &right)),
        };
        tips.push(tip.fix(fix));
    }
    tips
}

fn outline(p: &Print) -> Vec<Mark> {
    let r = &p.bounds;
    let around = vec![r.min, pt(r.max.x, r.min.y), r.max, pt(r.min.x, r.max.y), r.min];
    vec![Mark::line(around).on(SILK[p.side])]
}

/// Parts that share one name.
fn twice(p: &Picture) -> Option<Tip> {
    let several: BTreeMap<&String, &Vec<usize>> = p.by_name.iter().filter(|(_, all)| all.len() > 1).collect();
    let (first, all) = several.first_key_value()?;
    let title = match several.len() {
        1 => format!("{} parts are called {first}", all.len()),
        n => format!("{n} names are used for several parts"),
    };
    let names: Vec<&str> = several.keys().map(|n| n.as_str()).collect();
    let says = format!("Nobody can tell from the print which is which, and neither can the machine that places them: {}.", list(&names));
    let nodes = several.values().flat_map(|all| all.iter().map(|&i| p.parts[i].f.node));
    Some(Tip::new("same-name", Level::Problem, title).says(says).about(nodes))
}

/// Names that stand beside another part than their own.
fn strayed(board: &Board, p: &Picture) -> Option<Tip> {
    let mut found: Vec<(usize, usize, &Print)> = Vec::new();
    for print in p.prints.iter().filter(|t| t.text.field.as_deref() == Some("Reference")) {
        let Some(part) = print.of.filter(|&i| p.by_name.contains_key(&p.parts[i].name) && !is_silent(p.parts[i].kind)) else { continue };
        let Some(like) = letters(&p.parts[part].name) else { continue };
        let own = &p.parts[part].body[print.side];
        let Some((other, _)) = p.nearest(print.side, &print.bounds, like, Some(part)) else { continue };
        if !seems_of(&print.bounds, own, &p.parts[other].body[print.side]) {
            continue;
        }
        // The other one has its own name, and this one is no use to anybody who looks for that one.
        found.push((part, other, print));
    }
    let first = found.first()?;
    let name = |i: usize| p.parts[i].name.as_str();
    let title = match found.len() {
        1 => format!("The name {} stands beside {}", name(first.0), name(first.1)),
        n => format!("{n} names stand beside other parts"),
    };
    let pairs: Vec<String> = found.iter().map(|f| format!("{} beside {}", name(f.0), name(f.1))).collect();
    let pairs: Vec<&str> = pairs.iter().map(String::as_str).collect();
    let says = format!("They are nearer to another part of the same kind than to their own, so they seem to be its name: {}.", list(&pairs));
    let of: HashSet<NodeId> = found.iter().map(|f| p.parts[f.0].f.node).collect();
    let tip = Tip::new("name-beside-other", Level::Advice, title).says(says).basis(Basis::Calculated);
    let tip = tip.about(of.iter().copied()).marks(found.iter().flat_map(|f| outline(f.2)).collect()).at(middle(&first.2.bounds));
    let moved = labels::labels(board, &of);
    match moved.is_empty() {
        true => Some(tip),
        false => Some(tip.fix(Fix::board("Put them beside their parts", move |e| labels::apply(&moved, e)))),
    }
}

/// Parts without a name, on boards where most have one.
fn missing(p: &Picture) -> Option<Tip> {
    let should = |i: &usize| !is_silent(p.parts[*i].kind) && p.parts[*i].kind != Kind::Jumper;
    let all: Vec<usize> = p.by_name.values().flatten().copied().filter(should).collect();
    let mut without: Vec<usize> = all.iter().copied().filter(|&i| !p.is_named(i)).collect();
    if without.is_empty() || (all.len() - without.len()) as f64 <= MOST * all.len() as f64 {
        return None;
    }
    without.sort_unstable();
    let names: Vec<&str> = without.iter().map(|&i| p.parts[i].name.as_str()).collect();
    let title = match names.as_slice() {
        [one] => format!("{one} has no printed name"),
        all => format!("{} parts have no printed name", all.len()),
    };
    let says = format!("The others have one, so these are hard to find: {}.", list(&names));
    Some(Tip::new("no-name", Level::Advice, title).says(says).about(without.iter().map(|&i| p.parts[i].f.node)))
}

/// Marks of a footprint that point to another pin than they should.
fn marks(board: &Board, roles: &Roles, p: &Picture) -> Vec<Tip> {
    let mut tips = Vec::new();
    for (i, part) in p.parts.iter().enumerate().filter(|(_, part)| p.by_name.contains_key(&part.name)) {
        tips.extend(first_pin(part));
        let pads: Vec<usize> = (0..part.f.pads.len()).filter(|&k| !part.f.pads[k].number.is_empty()).collect();
        let [a, b] = pads[..] else { continue };
        let at = |k: usize| part.f.pads[k].position;
        let nearer = |to: Pt| if at(a).distance(to) < at(b).distance(to) { (a, b) } else { (b, a) };
        let function = |k: usize| roles.parts[i].pads[k].function.trim().to_uppercase();
        let is_ground = |k: usize| roles.kind(part.f.pads[k].net) == NetKind::Ground;
        let is_supply = |k: usize| roles.kind(part.f.pads[k].net) == NetKind::Supply && !board.nets[part.f.pads[k].net.0 as usize].contains('-');
        for t in part.f.texts.iter().filter(|t| t.visible && SILK.contains(&t.layer)) {
            let middle = middle(&item::text(t, &t.text, MAX_ERROR).bounds());
            let (near, far) = nearer(middle);
            // In the middle it says nothing.
            if (at(near).distance(middle) - at(far).distance(middle)).abs() < 0.3 * at(a).distance(at(b)) {
                continue;
            }
            let (says, wrong) = match t.text.trim() {
                "+" => ("plus", is_ground(near) && is_supply(far)),
                "-" => ("minus", is_ground(far) && is_supply(near)),
                "K" => ("cathode", function(near) == "A" && function(far) == "K"),
                "A" => ("anode", function(near) == "K" && function(far) == "A"),
                _ => continue,
            };
            if wrong {
                tips.push(turned(part, says, &part.f.pads[near].number).at(middle));
            }
        }
        // The bar of a diode, or the closed end of what is drawn around it, is at its cathode.
        if matches!(part.kind, Kind::Diode | Kind::Led) {
            let functions = (function(a), function(b));
            let cathode = match (functions.0.as_str(), functions.1.as_str()) {
                ("K", "A") => a,
                ("A", "K") => b,
                _ => continue,
            };
            if let Some(near) = bar(part.f, at(a), at(b)).map(|is_a| if is_a { a } else { b }).filter(|&n| n != cathode) {
                tips.push(turned(part, "cathode", &part.f.pads[near].number).at(at(near)));
            }
        }
    }
    tips
}

fn turned(part: &Part, what: &str, pin: &str) -> Tip {
    let says = format!("The mark for the {what} stands at pin {pin}, which is the other end in the schematic. Soldered by the print, the part sits the wrong way round. The footprint counts its pins differently from the symbol, or the symbol is wrong. Look at the datasheet.");
    Tip::new("mark-at-wrong-pin", Level::Problem, format!("The {what} of {} is marked at the wrong end", part.name)).says(says).about([part.f.node])
}

/// Whether a line is drawn across the first end of a part with two pads and none across the second, or
/// the other way round. `None` if both ends look alike.
fn bar(f: &Footprint, a: Pt, b: Pt) -> Option<bool> {
    let long = a.distance(b);
    // A plus that is drawn with two lines is not a bar.
    let single: Vec<(Pt, Pt)> = f.shapes.iter().filter_map(|s| match s.geometry {
        ecad_geom::Geometry::Line(p, q) => Some((p, q)),
        _ => None,
    }).collect();
    let half = |l: &(Pt, Pt)| middle(&Rect::of([l.0, l.1]));
    let is_crossed = |l: &(Pt, Pt)| single.iter().any(|o| {
        let long = l.0.distance(l.1);
        half(o).distance(half(l)) < 0.2 * long && (o.0.distance(o.1) - long).abs() < 0.3 * long && (o.1 - o.0) != (l.1 - l.0) && (o.0 - o.1) != (l.1 - l.0)
    });
    let (mut at_a, mut at_b) = (0.0, 0.0);
    for s in f.shapes.iter().filter(|s| SILK.iter().any(|&l| s.layers.contains(l))) {
        let mut lines: Vec<(Pt, Pt)> = Vec::new();
        match &s.geometry {
            ecad_geom::Geometry::Line(p, q) if !is_crossed(&(*p, *q)) => lines.push((*p, *q)),
            ecad_geom::Geometry::Polygon(all) => {
                let all = all.points();
                lines.extend(all.iter().zip(all.iter().cycle().skip(1)).map(|(p, q)| (*p, *q)));
            }
            _ => {}
        }
        for (p, q) in lines {
            // From 0 at the first pad to 1 at the second one.
            let part = |p: Pt| {
                let (d, v) = (b - a, p - a);
                (f64::from(d.x) * f64::from(v.x) + f64::from(d.y) * f64::from(v.y)) / long / long
            };
            let (u, v) = (part(p), part(q));
            let across = p.distance(q);
            if (u - v).abs() * long < 0.1 * across {
                match (u + v) / 2.0 {
                    m if m < 0.35 => at_a += across,
                    m if m > 0.65 => at_b += across,
                    _ => {}
                }
            }
        }
    }
    let least = f64::from(MM) * 0.3;
    match (at_a > least, at_b > least) {
        (true, _) if at_a > 1.8 * at_b => Some(true),
        (_, true) if at_b > 1.8 * at_a => Some(false),
        _ => None,
    }
}

/// A dot or triangle that stands for pin 1, but at another pin.
fn first_pin(part: &Part) -> Option<Tip> {
    let one = part.f.pads.iter().find(|p| p.number == "1")?.position;
    let is_chip = matches!(part.kind, Kind::Chip | Kind::Regulator);
    if !is_chip || part.f.pads.len() < 6 {
        return None;
    }
    let small = part.f.shapes.iter().filter(|s| SILK.iter().any(|&l| s.layers.contains(l))).filter_map(|s| {
        let is_round = matches!(s.geometry, ecad_geom::Geometry::Circle { .. } | ecad_geom::Geometry::Polygon(_));
        let r = drawing(&s.geometry, s.width, true, MAX_ERROR).iter().fold(Rect::EMPTY, |a, s| a.union(s.bounds()));
        let size = r.size().0.max(r.size().1) as f64 / f64::from(MM);
        (is_round && (0.1..1.5).contains(&size)).then(|| middle(&r))
    });
    // Some packages begin to count at a pad in their middle.
    let all = Rect::of(part.f.pads.iter().map(|p| p.position));
    let deep = [one.x - all.min.x, all.max.x - one.x, one.y - all.min.y, all.max.y - one.y];
    if deep.into_iter().min().unwrap_or(0) > MM / 2 {
        return None;
    }
    // Several marks can mean anything.
    let marks: Vec<Pt> = small.collect();
    let [mark] = marks[..] else { return None };
    let near = part.f.pads.iter().filter(|p| !p.number.is_empty()).min_by(|a, b| a.position.distance(mark).total_cmp(&b.position.distance(mark)))?;
    let (own, other) = (one.distance(mark), near.position.distance(mark));
    if near.number == "1" || own < 2.0 * other || own - other < f64::from(MM) {
        return None;
    }
    let says = format!("The dot stands at pin {}. Who solders by the print turns the part the wrong way round. Look at the datasheet, and move the dot in the footprint.", near.number);
    let tip = Tip::new("mark-at-wrong-pin", Level::Problem, format!("The dot of {} is not at pin 1", part.name));
    Some(tip.says(says).about([part.f.node]).at(mark))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A part with two pads, what its field `Reference` shows, and more in its footprint.
    fn part(lib: &str, name: &str, at: (f64, f64), shown_at: (f64, f64), hidden: bool, more: &str) -> String {
        let hide = if hidden { "(hide yes)" } else { "" };
        format!(
            r#"(footprint "{lib}" (layer "F.Cu") (at {} {})
            (property "Reference" "{name}" (at {} {}) (layer "F.SilkS") {hide} (effects (font (size 1 1) (thickness 0.15))))
            (property "Value" "x" (at 0 0) (layer "F.Fab"))
            (pad "1" smd rect (at -1 0) (size 1 1) (layers "F.Cu") (net "S1") (pinfunction "A")) (pad "2" smd rect (at 1 0) (size 1 1) (layers "F.Cu") (net "GND") (pinfunction "K")) {more})"#,
            at.0, at.1, shown_at.0, shown_at.1,
        )
    }

    fn typed_in(kind: &str, text: &str, at: (f64, f64)) -> String {
        format!(r#"({kind} "{text}" (at {} {}) (layer "F.SilkS") (effects (font (size 1 1) (thickness 0.15))))"#, at.0, at.1)
    }

    fn look(items: &[String]) -> (Board, Vec<Tip>) {
        let board = Board::parse(format!(
            r#"(kicad_pcb (version 20260206) (generator "x") (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
            (gr_rect (start 0 0) (end 60 40) (stroke (width 0.1) (type solid)) (fill no) (layer "Edge.Cuts")) {})"#,
            items.concat()
        )).unwrap();
        let tips = names(&board, &Roles::of(&board));
        (board, tips)
    }

    fn titles(tips: &[Tip]) -> Vec<&str> {
        tips.iter().map(|t| t.title.as_str()).collect()
    }

    fn fixed(mut board: Board, tip: &Tip) -> Vec<Tip> {
        let Some(Fix { change: ecad_guide::Change::Board(change), .. }) = &tip.fix else { panic!("{} has no fix", tip.title) };
        board.edit("Fix", |e| change(e)).unwrap();
        names(&board, &Roles::of(&board))
    }

    const ABOVE: (f64, f64) = (0.0, -1.6);
    const C: &str = "Capacitor_SMD:C_1206";

    #[test]
    fn a_capacitor_with_the_name_of_another() {
        // Typed into the footprint, instead of the name that follows the part.
        let one = part(C, "C1", (10.0, 10.0), ABOVE, false, "");
        let wrong = typed_in("fp_text user", "C1", ABOVE);
        let (board, tips) = look(&[one.clone(), part(C, "C5", (30.0, 10.0), ABOVE, true, &wrong)]);
        assert_eq!(titles(&tips), ["C5 is printed as C1"]);
        assert_eq!(tips[0].fix.as_ref().unwrap().label, "Print C5");
        assert_eq!(titles(&fixed(board, &tips[0])), [""; 0]);

        // Beside the part, which has its right name too.
        let (board, tips) = look(&[one.clone(), part(C, "C5", (30.0, 10.0), ABOVE, false, ""), typed_in("gr_text", "C1", (30.0, 12.0))]);
        assert_eq!(titles(&tips), ["C5 is printed as C1"]);
        assert_eq!(titles(&fixed(board, &tips[0])), [""; 0]);

        // Beside a part that has no other name, and of a part that is not there.
        let (_, tips) = look(&[one, part(C, "C5", (30.0, 10.0), ABOVE, true, ""), typed_in("gr_text", "C7", (30.0, 12.0))]);
        assert_eq!(titles(&tips), ["C5 is printed as C7"]);
    }

    #[test]
    fn typed_texts_that_are_right_or_mean_something_else() {
        let header = part("Connector_PinHeader:PinHeader_1x02", "J1", (45.0, 10.0), ABOVE, false, &typed_in("fp_text user", "D1", (0.0, 2.0)));
        let (_, tips) = look(&[
            part(C, "C1", (10.0, 10.0), ABOVE, true, ""), typed_in("gr_text", "C1", (10.0, 8.0)),
            part(C, "C5", (14.5, 10.0), ABOVE, false, &typed_in("fp_text user", "${REFERENCE}", (0.0, 2.0))),
            part("Diode_SMD:D_1206", "D1", (30.0, 10.0), ABOVE, false, ""), header,
            typed_in("gr_text", "V2", (12.0, 20.0)), typed_in("gr_text", "Rev C2", (10.0, 12.0)),
        ]);
        assert_eq!(titles(&tips), [""; 0]);
    }

    #[test]
    fn names_that_changed_places() {
        let (board, tips) = look(&[part(C, "C1", (10.0, 10.0), (10.0, -1.6), false, ""), part(C, "C5", (20.0, 10.0), (-10.0, -1.6), false, "")]);
        assert_eq!(titles(&tips), ["2 names stand beside other parts"]);
        assert!(tips[0].says.contains("C1 beside C5, C5 beside C1"), "{}", tips[0].says);
        assert_eq!(titles(&fixed(board, &tips[0])), [""; 0]);
        // Near a chip or a resistor it can't be mistaken.
        let (_, tips) = look(&[part(C, "C1", (10.0, 10.0), (10.0, -1.6), false, ""), part("Resistor_SMD:R_1206", "R5", (20.0, 10.0), (0.0, 1.6), false, "")]);
        assert_eq!(titles(&tips), [""; 0]);
    }

    #[test]
    fn names_that_are_missing_or_twice() {
        let at = |i: usize| (8.0 * i as f64, 10.0);
        let mut all: Vec<String> = (1..6).map(|i| part(C, &format!("C{i}"), at(i), ABOVE, false, "")).collect();
        all.push(part(C, "C6", at(6), ABOVE, true, ""));
        assert_eq!(titles(&look(&all).1), ["C6 has no printed name"]);
        all.push(part(C, "C2", (20.0, 30.0), ABOVE, false, ""));
        assert_eq!(titles(&look(&all).1), ["2 parts are called C2", "C6 has no printed name"]);
        // Hidden on purpose.
        let bare: Vec<String> = (1..6).map(|i| part(C, &format!("C{i}"), at(i), ABOVE, i > 2, "")).collect();
        assert_eq!(titles(&look(&bare).1), [""; 0]);
    }

    #[test]
    fn marks_at_the_wrong_end() {
        let line = |x: f64, half: f64| format!(r#"(fp_line (start {x} -{half}) (end {x} {half}) (stroke (width 0.12) (type solid)) (layer "F.SilkS"))"#);
        let diode = |more: &str| look(&[part("Diode_SMD:D_1206", "D1", (10.0, 10.0), ABOVE, false, more)]).1;
        // The cathode is pin 2, on the right.
        assert_eq!(titles(&diode(&line(-1.8, 0.8))), ["The cathode of D1 is marked at the wrong end"]);
        assert_eq!(titles(&diode(&line(1.8, 0.8))), [""; 0]);
        assert_eq!(titles(&diode(&typed_in("fp_text user", "K", (-1.0, 1.5)))), ["The cathode of D1 is marked at the wrong end"]);
        assert_eq!(titles(&diode(&typed_in("fp_text user", "K", (1.0, 1.5)))), [""; 0]);
        // A plus at the anode.
        let plus = line(-1.8, 0.3) + r#"(fp_line (start -2.1 0) (end -1.5 0) (stroke (width 0.12) (type solid)) (layer "F.SilkS"))"#;
        assert_eq!(titles(&diode(&plus)), [""; 0]);
    }
}
