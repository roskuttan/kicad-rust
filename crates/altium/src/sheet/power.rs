//! Power ports: small symbols that name a net on all sheets.

use super::look::{Frame, way};
use crate::names;
use crate::props::Props;
use ecad_geom::{Nm, Pt, pt};
use ecad_import::schematic::{
    Field, Figure, HAlign, Paint, Part, Pen, Pin, PinKind, PinShape, Power, Shape, Symbol,
    SymbolItem, SymbolThing, TextStyle, Turn, VAlign, Way,
};

const MIL: Nm = 25_400;

/// A drawing that starts at the wire and goes down, in mil, and how far away the name stands.
fn drawing(style: i64) -> (Vec<Figure>, Nm) {
    let line = |all: &[(Nm, Nm)]| Figure {
        shape: Shape::Lines(all.iter().map(|(x, y)| pt(x * MIL, y * MIL)).collect()),
        pen: Pen::default(),
        paint: Paint::None,
    };
    let stem = |y| line(&[(0, 0), (0, y)]);
    let bar = |x: Nm, y: Nm| line(&[(-x, y), (x, y)]);
    let circle = |y, r| Figure {
        shape: Shape::Circle { center: pt(0, y * MIL), radius: r * MIL },
        pen: Pen::default(),
        paint: Paint::None,
    };
    match style {
        0 => (vec![stem(50), circle(75, 25)], 120),
        1 => (vec![stem(50), line(&[(-25, 50), (25, 50), (0, 100), (-25, 50)])], 120),
        3 => {
            let wave =
                [(30, 50), (30, 87), (-30, 63), (-30, 100)].map(|(x, y)| pt(x * MIL, y * MIL));
            let wave =
                Figure { shape: Shape::Bezier(wave), pen: Pen::default(), paint: Paint::None };
            (vec![stem(72), wave], 120)
        }
        4 => (vec![stem(100), bar(100, 100), bar(70, 130), bar(40, 160), bar(10, 190)], 230),
        5 => (vec![stem(100), line(&[(-100, 100), (100, 100), (0, 200), (-100, 100)])], 230),
        6 => {
            let ground = line(&[(-150, 200), (-100, 100), (100, 100), (50, 200)]);
            (vec![stem(100), ground, line(&[(0, 100), (-50, 200)])], 230)
        }
        7 => (vec![stem(100), line(&[(-25, 50), (0, 100), (25, 50)])], 120),
        8 => (vec![stem(160), bar(100, 160), bar(60, 200), bar(20, 240)], 280),
        9 => (vec![stem(160), bar(100, 160), bar(60, 200), bar(20, 240), circle(160, 120)], 300),
        10 => (vec![stem(200), bar(100, 200)], 220),
        _ => (vec![stem(100), bar(50, 100)], 120),
    }
}

/// The symbol for a power port, and its place in `at`. The caller gives it a number.
pub fn port(p: &Props, frame: &Frame, text: TextStyle, scope: Power) -> (Symbol, Part) {
    let at = frame.location(p);
    let name = names::overbars(p.text("TEXT")).trim().to_owned();
    let style = p.int("STYLE").unwrap_or(0);
    let (figures, far) = drawing(style);
    // Grounds hang below their net, supplies stand above theirs.
    let is_ground = matches!(style, 4 | 5 | 6 | 8 | 9);
    let way = way(p);
    let from = if is_ground { Way::Down } else { Way::Up };
    let turn = Turn::new(way.degrees() - from.degrees(), None);
    let shape = |mut f: Figure| {
        if !is_ground {
            f.shape.map(|q| pt(-q.x, -q.y));
        }
        SymbolItem { unit: 0, style: 1, thing: SymbolThing::Figure(f) }
    };
    let mut items: Vec<SymbolItem> = figures.into_iter().map(shape).collect();
    let usual = TextStyle::default().size.x;
    let pin = Pin {
        name: name.clone(),
        number: "1".to_owned(),
        kind: PinKind::PowerIn,
        shape: PinShape::Line,
        at: Pt::default(),
        way: from,
        length: 0,
        hidden: false,
        name_size: usual,
        number_size: usual,
    };
    items.push(SymbolItem { unit: 1, style: 1, thing: SymbolThing::Pin(pin) });

    let (h_align, v_align) = match way {
        Way::Right => (HAlign::Left, VAlign::Center),
        Way::Up => (HAlign::Center, VAlign::Bottom),
        Way::Left => (HAlign::Right, VAlign::Center),
        Way::Down => (HAlign::Center, VAlign::Top),
    };
    let hidden = |name: &str, value: String| Field {
        name: name.to_owned(),
        value,
        at,
        hidden: true,
        ..Field::default()
    };
    let shown = Field {
        at: at + way.point(far * MIL),
        style: TextStyle { h_align, v_align, ..text },
        hidden: p.get("SHOWNETNAME").is_some() && !p.yes("SHOWNETNAME"),
        ..hidden("Value", name.clone())
    };
    let about = format!("Power symbol for the net {name}");
    let fields = vec![
        hidden("Reference", "#PWR".to_owned()),
        shown,
        hidden("Footprint", String::new()),
        hidden("Datasheet", String::new()),
        hidden("Description", about.clone()),
    ];
    let mut own = fields.clone();
    for f in &mut own {
        (f.vertical, f.style) = f.style.before(turn, f.vertical);
        f.at = turn.back().apply(f.at - at);
    }
    let symbol = Symbol {
        name: if name.is_empty() { "Unnamed power".to_owned() } else { name },
        description: about,
        keywords: "power-flag".to_owned(),
        power: scope,
        fields: own,
        names_hidden: true,
        numbers_hidden: true,
        name_offset: Some(0),
        units: 1,
        items,
        ..Symbol::default()
    };
    let part = Part {
        key: String::new(),
        symbol: 0,
        unit: 1,
        style: 1,
        at,
        turn,
        fields,
        not_in_bom: false,
        not_on_board: false,
        not_in_positions: false,
        not_fitted: false,
        references: Vec::new(),
        variants: Vec::new(),
    };
    (symbol, part)
}
