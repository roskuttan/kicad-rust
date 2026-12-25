//! Small drawings in lessons, written as text: one shape per line, places in points from the top
//! left.
//!
//! ```text
//! line wire 2 20,40 80,40 80,90      a line through some points, 2 wide
//! flow accent 20,40 80,40            dots that run along a line: current, or a signal
//! box board 10,10 200,60 6           a filled box: corner, size, how round
//! frame quiet 10,10 200,60 6         the same as an outline
//! dot copper 40,40 8                 a disc: middle and radius
//! text center quiet 100,90 Words     around, left or right of a point
//! resistor 40,40                     symbols, by their middle: also capacitor, led, battery,
//!                                    ground (by its top), and pad (copper with a hole)
//! ```

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Side {
    Left,
    Center,
    Right,
}

/// What something is drawn as. The window decides which colour that is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pencil {
    /// Copper on the front.
    Copper,
    /// Copper on the back.
    Back,
    Wire,
    /// The outline of a part.
    Part,
    /// What the board is made of.
    Board,
    Mask,
    Silk,
    Metal,
    /// The ground behind the drawing, to cut holes with.
    Paper,
    Text,
    Quiet,
    Accent,
    Warning,
    Error,
}

pub type At = [f32; 2];

#[derive(Clone, PartialEq, Debug)]
pub enum Mark {
    Line { points: Vec<At>, width: f32, pencil: Pencil },
    Flow { points: Vec<At>, pencil: Pencil },
    Box { at: At, size: At, round: f32, pencil: Pencil },
    Frame { at: At, size: At, round: f32, pencil: Pencil },
    Dot { at: At, radius: f32, pencil: Pencil },
    Text { at: At, side: Side, words: String, pencil: Pencil },
}

#[derive(Clone, PartialEq, Debug)]
pub struct Figure {
    pub size: At,
    pub marks: Vec<Mark>,
}

impl Figure {
    pub(crate) fn parse<'a>(
        size: &str,
        lines: impl Iterator<Item = &'a str>,
    ) -> Result<Figure, String> {
        let size = pair(size)?;
        let mut marks = Vec::new();
        for line in lines.map(str::trim).filter(|l| !l.is_empty()) {
            draw(line, &mut marks).map_err(|e| format!("“{line}”: {e}"))?;
        }
        Ok(Figure { size, marks })
    }

    /// Whether something in it moves.
    pub fn is_alive(&self) -> bool {
        self.marks.iter().any(|m| matches!(m, Mark::Flow { .. }))
    }
}

fn pair(text: &str) -> Result<At, String> {
    let read = || {
        let (x, y) = text.split_once([',', 'x'])?;
        Some([x.parse().ok()?, y.parse().ok()?])
    };
    read().ok_or_else(|| format!("{text} is not a place"))
}

fn number(text: &str) -> Result<f32, String> {
    text.parse().map_err(|_| format!("{text} is not a number"))
}

fn pencil(name: &str) -> Result<Pencil, String> {
    Ok(match name {
        "copper" => Pencil::Copper,
        "back" => Pencil::Back,
        "wire" => Pencil::Wire,
        "part" => Pencil::Part,
        "board" => Pencil::Board,
        "mask" => Pencil::Mask,
        "silk" => Pencil::Silk,
        "metal" => Pencil::Metal,
        "paper" => Pencil::Paper,
        "text" => Pencil::Text,
        "quiet" => Pencil::Quiet,
        "accent" => Pencil::Accent,
        "warning" => Pencil::Warning,
        "error" => Pencil::Error,
        _ => return Err(format!("{name} is not a colour")),
    })
}

fn draw(line: &str, marks: &mut Vec<Mark>) -> Result<(), String> {
    let mut words = line.split_whitespace();
    let mut next = || words.next().ok_or_else(|| "something is missing".to_owned());
    match next()? {
        "line" => {
            let (pencil, width) = (pencil(next()?)?, number(next()?)?);
            let points = words.map(pair).collect::<Result<_, _>>()?;
            marks.push(Mark::Line { points, width, pencil });
        }
        "flow" => {
            let pencil = pencil(next()?)?;
            let points = words.map(pair).collect::<Result<_, _>>()?;
            marks.push(Mark::Flow { points, pencil });
        }
        kind @ ("box" | "frame") => {
            let (pencil, at, size) = (pencil(next()?)?, pair(next()?)?, pair(next()?)?);
            let round = words.next().map_or(Ok(0.0), number)?;
            marks.push(match kind {
                "box" => Mark::Box { at, size, round, pencil },
                _ => Mark::Frame { at, size, round, pencil },
            });
        }
        "dot" => {
            let (pencil, at, radius) = (pencil(next()?)?, pair(next()?)?, number(next()?)?);
            marks.push(Mark::Dot { at, radius, pencil });
        }
        "text" => {
            let side = match next()? {
                "left" => Side::Left,
                "center" => Side::Center,
                "right" => Side::Right,
                other => return Err(format!("{other} is not left, center or right")),
            };
            let (pencil, at) = (pencil(next()?)?, pair(next()?)?);
            let words = words.collect::<Vec<_>>().join(" ");
            marks.push(Mark::Text { at, side, words, pencil });
        }
        symbol => {
            let at = pair(next()?)?;
            marks.extend(self::symbol(symbol, at)?);
        }
    }
    Ok(())
}

fn symbol(name: &str, [x, y]: At) -> Result<Vec<Mark>, String> {
    let line = |points: &[At]| Mark::Line {
        points: points.iter().map(|p| [x + p[0], y + p[1]]).collect(),
        width: 1.6,
        pencil: Pencil::Part,
    };
    Ok(match name {
        "resistor" => vec![
            Mark::Box {
                at: [x - 16.0, y - 6.0],
                size: [32.0, 12.0],
                round: 1.0,
                pencil: Pencil::Paper,
            },
            Mark::Frame {
                at: [x - 16.0, y - 6.0],
                size: [32.0, 12.0],
                round: 1.0,
                pencil: Pencil::Part,
            },
        ],
        "capacitor" => vec![
            Mark::Box {
                at: [x - 3.0, y - 9.0],
                size: [6.0, 18.0],
                round: 0.0,
                pencil: Pencil::Paper,
            },
            line(&[[-3.0, -9.0], [-3.0, 9.0]]),
            line(&[[3.0, -9.0], [3.0, 9.0]]),
        ],
        // The current goes from left to right.
        "led" => vec![
            Mark::Box {
                at: [x - 7.0, y - 8.0],
                size: [14.0, 16.0],
                round: 0.0,
                pencil: Pencil::Paper,
            },
            line(&[[-7.0, -8.0], [-7.0, 8.0], [7.0, 0.0], [-7.0, -8.0]]),
            line(&[[7.0, -8.0], [7.0, 8.0]]),
            line(&[[1.0, -12.0], [6.0, -18.0]]),
            line(&[[7.0, -10.0], [12.0, -16.0]]),
        ],
        // Plus on top.
        "battery" => vec![
            Mark::Box {
                at: [x - 11.0, y - 3.0],
                size: [22.0, 6.0],
                round: 0.0,
                pencil: Pencil::Paper,
            },
            line(&[[-11.0, -3.0], [11.0, -3.0]]),
            line(&[[-6.0, 3.0], [6.0, 3.0]]),
            line(&[[9.0, -12.0], [15.0, -12.0]]),
            line(&[[12.0, -15.0], [12.0, -9.0]]),
        ],
        "ground" => vec![
            line(&[[0.0, 0.0], [0.0, 7.0]]),
            line(&[[-9.0, 7.0], [9.0, 7.0]]),
            line(&[[-5.5, 11.0], [5.5, 11.0]]),
            line(&[[-2.0, 15.0], [2.0, 15.0]]),
        ],
        "pad" => vec![
            Mark::Dot { at: [x, y], radius: 9.0, pencil: Pencil::Copper },
            Mark::Dot { at: [x, y], radius: 4.0, pencil: Pencil::Paper },
        ],
        _ => return Err(format!("there is no {name}")),
    })
}
