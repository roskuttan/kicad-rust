use ecad_board::Board;
use ecad_geom::{MM, Pt, format_mm, pt};
use ecad_outline::{Form, Path as Line, Plan, UNITS, find, put, room};
use std::path::Path;
use std::process::ExitCode;

/// A shape by its sizes, or what a drawing says.
pub enum Shape {
    Form(Form),
    Plan(Box<Plan>),
}

/// What to take from a drawing.
#[derive(Default)]
pub struct Taken {
    /// Counted from 1, as they are listed.
    pub line: Option<usize>,
    /// In millimetres.
    pub gap: Option<f64>,
    /// Name of the unit of the drawing.
    pub unit: Option<String>,
}

impl Taken {
    /// Takes an option, if it is about a drawing.
    pub fn option(&mut self, name: &str, value: &str) -> Result<bool, Box<dyn std::error::Error>> {
        match name {
            "--line" => self.line = Some(value.parse()?),
            "--gap" => self.gap = Some(value.parse()?),
            "--unit" => self.unit = Some(value.to_owned()),
            _ => return Ok(false),
        }
        Ok(true)
    }
}

fn is_drawing(name: &str) -> bool {
    Path::new(name).extension().is_some_and(|e| e.eq_ignore_ascii_case("dxf"))
}

impl Shape {
    pub fn of(words: &str, taken: &Taken) -> Result<Shape, Box<dyn std::error::Error>> {
        if !is_drawing(words) {
            return Ok(Shape::Form(words.parse()?));
        }
        let mut plan = Plan::read(&std::fs::read(words)?)?;
        if let Some(name) = &taken.unit {
            let unit = UNITS.iter().find(|u| u.0 == name).ok_or("the unit is mm, cm, m, in, mil or ft")?;
            plan = plan.in_unit(unit.1)?;
        }
        if let Some(line) = taken.line {
            let count = plan.drawing.loops.len();
            let line = line.checked_sub(1).filter(|l| *l < count);
            plan.choose(line.ok_or(format!("the drawing has {count} closed lines"))?);
        }
        // Whoever chooses the line says how far away from it, too.
        let usual = if taken.line.is_some() { 0 } else { plan.gap };
        plan.gap = taken.gap.map_or(usual, |g| (g * f64::from(MM)).round() as i32);
        Ok(Shape::Plan(Box::new(plan)))
    }

    fn paths(&self, center: Pt) -> Result<Vec<Line>, String> {
        match self {
            Shape::Form(form) => Ok(form.paths(center)),
            Shape::Plan(plan) => plan.paths_at(center),
        }
    }
}

/// Lists the closed lines of a drawing, and says what would become of them.
fn list(plan: &Plan) {
    let d = &plan.drawing;
    let unit = UNITS.iter().find(|u| u.1 == d.unit).map_or("", |u| u.0);
    println!("drawn in {unit}{}", if d.is_guess { ", as it seems" } else { "" });
    for (i, l) in d.loops.iter().enumerate() {
        let (w, h) = l.path.bounds().size();
        let mm = |v: i64| format_mm(((v + 5_000) / 10_000 * 10_000) as i32);
        let role = if i == plan.board { "  the board" } else if plan.holes.contains(&i) { "  a hole" } else { "" };
        println!("{:4}  {} x {} mm  {}{role}", i + 1, mm(w), mm(h), l.layer);
    }
    if plan.gap > 0 {
        println!("the board stays {} mm away from its line", format_mm(plan.gap));
    }
    if d.mended > 0 {
        println!("{} gaps closed", d.mended);
    }
    if d.open > 0 {
        println!("{} lines close nothing and are left out", d.open);
    }
}

/// `ecad shape BOARD [SHAPE] [-o FILE]`: which shape a board has, or another one for it.
/// `ecad shape DRAWING`: what a drawing has.
pub fn run(path: &str, options: &[&str]) -> crate::Outcome {
    let (mut words, mut out, mut taken) = (Vec::new(), path, Taken::default());
    let mut options = options.iter();
    while let Some(o) = options.next() {
        match *o {
            "-o" => out = options.next().ok_or("expected a file after -o")?,
            name if name.starts_with("--") => {
                let value = options.next().ok_or(format!("expected something after {name}"))?;
                if !taken.option(name, value)? {
                    return Err(format!("unknown option {name}").into());
                }
            }
            word => words.push(word),
        }
    }
    if is_drawing(path) {
        if let Shape::Plan(plan) = Shape::of(path, &taken)? {
            list(&plan);
        }
        return Ok(ExitCode::SUCCESS);
    }
    let mut board = Board::open(Path::new(path))?;
    if words.is_empty() {
        tell(&board);
        return Ok(ExitCode::SUCCESS);
    }
    let lost = draw(&mut board, &Shape::of(&words.join(" "), &taken)?)?;
    if lost > 0 {
        println!("{lost} cut-outs are not in the new shape and are gone");
    }
    std::fs::write(out, board.doc.write(Default::default()))?;
    tell(&board);
    println!("wrote {out}");
    Ok(ExitCode::SUCCESS)
}

/// Gives a board another shape, where the old one was. Gives how many cut-outs did not fit.
pub fn draw(board: &mut Board, shape: &Shape) -> Result<usize, Box<dyn std::error::Error>> {
    let old = find(board);
    let center = old.as_ref().map_or_else(|| middle_of(board), |o| o.center());
    let paths = shape.paths(center)?;
    let is_all = matches!(shape, Shape::Plan(_));
    Ok(board.edit("Change the shape of the board", |e| put(e, old.as_ref(), &paths, is_all))?.1)
}

/// Where the parts are, or else the middle of the page.
fn middle_of(board: &Board) -> Pt {
    let r = ecad_geom::Rect::of(board.footprints.iter().map(|f| f.transform.translate));
    if r.is_empty() {
        return pt(148 * MM, 105 * MM);
    }
    let round = |a: i32, b: i32| (a / 2 + b / 2) / MM * MM;
    pt(round(r.min.x, r.max.x), round(r.min.y, r.max.y))
}

fn tell(board: &Board) {
    let Some(found) = find(board) else { return println!("The board has no edge yet") };
    let (w, h) = found.bounds.size();
    let mm = |v: i64| format_mm(((v + 5_000) / 10_000 * 10_000) as i32);
    let area = match found.form {
        Some(form) => {
            println!("{form}");
            let sizes = form.sizes().into_iter().filter(|s| s.1 > 0);
            sizes.for_each(|(name, v)| println!("  {name}: {} mm", format_mm(v)));
            form.area()
        }
        None => {
            println!("a shape of its own, {} x {} mm", mm(w), mm(h));
            ecad_shape::closed::board_area(board, 5_000).area.area().abs() / 1e12
        }
    };
    let need = room(board);
    if need > 0.0 {
        println!("  {:.1} cm², and its parts need about {:.1}", area / 100.0, need / 100.0);
    }
}
