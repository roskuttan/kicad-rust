//! Shapes that a person can choose, with their sizes.

use crate::path::Path;
use ecad_geom::{MM, Nm, Pt, format_mm, parse_mm, pt};
use std::fmt::{self, Display, Formatter};
use std::str::FromStr;

/// Nothing on a board is made smaller or larger than this.
const LEAST: Nm = MM;
const MOST: Nm = 2000 * MM;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Rectangle,
    Rounded,
    Circle,
    Ring,
    Ell,
}

/// The corner of an L where the board is missing, as one sees it from the front.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Corner {
    TopRight,
    BottomRight,
    BottomLeft,
    TopLeft,
}

/// A shape with its sizes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Form {
    /// With a radius of 0 its corners are sharp.
    Rectangle { width: Nm, height: Nm, radius: Nm },
    Circle { diameter: Nm },
    Ring { diameter: Nm, hole: Nm },
    /// A rectangle without one of its corners.
    Ell { width: Nm, height: Nm, cut: [Nm; 2], radius: Nm, corner: Corner },
}

impl Kind {
    pub const ALL: [Kind; 5] =
        [Kind::Rectangle, Kind::Rounded, Kind::Circle, Kind::Ring, Kind::Ell];

    pub fn name(self) -> &'static str {
        match self {
            Kind::Rectangle => "Rectangle",
            Kind::Rounded => "Rounded",
            Kind::Circle => "Circle",
            Kind::Ring => "Ring",
            Kind::Ell => "L",
        }
    }
}

impl Corner {
    pub const ALL: [Corner; 4] =
        [Corner::TopRight, Corner::BottomRight, Corner::BottomLeft, Corner::TopLeft];

    pub fn name(self) -> &'static str {
        match self {
            Corner::TopRight => "top right",
            Corner::BottomRight => "bottom right",
            Corner::BottomLeft => "bottom left",
            Corner::TopLeft => "top left",
        }
    }

    /// The next one, clockwise.
    pub fn next(self) -> Corner {
        let i = Corner::ALL.iter().position(|c| *c == self).unwrap_or(0);
        Corner::ALL[(i + 1) % 4]
    }
}

/// Whole millimetres, as people choose them.
fn whole(mm: f64) -> Nm {
    (mm.ceil().clamp(5.0, f64::from(MOST / MM)) as Nm) * MM
}

impl Form {
    /// A usual one of this kind that holds so many square millimetres.
    pub fn with_room(kind: Kind, area: f64) -> Form {
        let area = area.max(100.0);
        let upright = |area: f64| {
            let height = (area / 1.4).sqrt();
            (whole(height * 1.4), whole(height))
        };
        match kind {
            Kind::Rectangle | Kind::Rounded => {
                let (width, height) = upright(area);
                let radius = if kind == Kind::Rounded { 3 * MM } else { 0 };
                Form::Rectangle { width, height, radius }
            }
            Kind::Circle => Form::Circle { diameter: whole((area * 4.0 / std::f64::consts::PI).sqrt()) },
            Kind::Ring => {
                // The hole takes two fifths of the width.
                let diameter = (area * 4.0 / std::f64::consts::PI / (1.0 - 0.16)).sqrt();
                let hole = whole(diameter * 0.4);
                Form::Ring { diameter: whole(diameter), hole }
            }
            Kind::Ell => {
                let (width, height) = upright(area / 0.75);
                let cut = [width, height].map(|v| whole(f64::from(v) / f64::from(MM) / 2.0));
                Form::Ell { width, height, cut, radius: 0, corner: Corner::TopRight }
            }
        }
        .tidy()
    }

    pub fn kind(&self) -> Kind {
        match self {
            Form::Rectangle { radius: 0, .. } => Kind::Rectangle,
            Form::Rectangle { .. } => Kind::Rounded,
            Form::Circle { .. } => Kind::Circle,
            Form::Ring { .. } => Kind::Ring,
            Form::Ell { .. } => Kind::Ell,
        }
    }

    /// Its sizes and what they are called.
    pub fn sizes(&self) -> Vec<(&'static str, Nm)> {
        match *self {
            Form::Rectangle { width, height, radius } => {
                vec![("Width", width), ("Height", height), ("Corner radius", radius)]
            }
            Form::Circle { diameter } => vec![("Diameter", diameter)],
            Form::Ring { diameter, hole } => vec![("Diameter", diameter), ("Hole", hole)],
            Form::Ell { width, height, cut, radius, .. } => vec![
                ("Width", width),
                ("Height", height),
                ("Cut width", cut[0]),
                ("Cut height", cut[1]),
                ("Corner radius", radius),
            ],
        }
    }

    /// The same with another size, or why that cannot be.
    pub fn with(&self, size: usize, to: Nm) -> Result<Form, String> {
        let mut new = *self;
        let slot = match (&mut new, size) {
            (Form::Rectangle { width, .. } | Form::Ell { width, .. }, 0) => width,
            (Form::Rectangle { height, .. } | Form::Ell { height, .. }, 1) => height,
            (Form::Rectangle { radius, .. }, 2) | (Form::Ell { radius, .. }, 4) => radius,
            (Form::Circle { diameter } | Form::Ring { diameter, .. }, 0) => diameter,
            (Form::Ring { hole, .. }, 1) => hole,
            (Form::Ell { cut, .. }, 2 | 3) => &mut cut[size - 2],
            _ => return Err("There is no such size".to_owned()),
        };
        *slot = to;
        // The corners get as round as there is room, unless their radius is what was asked for.
        let is_radius = self.sizes().get(size).is_some_and(|s| s.0 == "Corner radius");
        if !is_radius {
            new = new.tidy();
        }
        new.checked()
    }

    /// With corners that are no rounder than there is room.
    fn tidy(mut self) -> Form {
        let most = self.roundest();
        if let Form::Rectangle { radius, .. } | Form::Ell { radius, .. } = &mut self {
            *radius = (*radius).min(most);
        }
        self
    }

    fn roundest(&self) -> Nm {
        match *self {
            Form::Rectangle { width, height, .. } => width.min(height) / 2,
            Form::Ell { width, height, cut, .. } => {
                cut[0].min(cut[1]).min(width - cut[0]).min(height - cut[1]) / 2
            }
            _ => 0,
        }
    }

    /// Itself if it can be made, or else what is wrong with it.
    pub fn checked(self) -> Result<Form, String> {
        for (i, (name, v)) in self.sizes().into_iter().enumerate() {
            let is_radius = name == "Corner radius";
            if v < if is_radius { 0 } else { LEAST } {
                return Err(match is_radius {
                    true => "A radius can't be less than 0".to_owned(),
                    false => format!("{name} has to be 1 mm or more"),
                });
            }
            if i < 2 && v > MOST {
                return Err(format!("{name} can be 2000 mm at most"));
            }
        }
        match self {
            Form::Ring { diameter, hole } if hole > diameter - 2 * LEAST => {
                return Err("The hole has to be smaller than the board".to_owned());
            }
            Form::Ell { width, height, cut, .. }
                if cut[0] > width - LEAST || cut[1] > height - LEAST =>
            {
                return Err("The cut has to be smaller than the board".to_owned());
            }
            _ => {}
        }
        match self {
            Form::Rectangle { radius, .. } | Form::Ell { radius, .. }
                if radius > self.roundest() =>
            {
                let most = format_mm(self.roundest());
                Err(format!("The corners can have a radius of {most} mm at most"))
            }
            _ => Ok(self),
        }
    }

    /// How large it is from side to side.
    pub fn extent(&self) -> (Nm, Nm) {
        match *self {
            Form::Rectangle { width, height, .. } | Form::Ell { width, height, .. } => {
                (width, height)
            }
            Form::Circle { diameter } | Form::Ring { diameter, .. } => (diameter, diameter),
        }
    }

    /// As large as from one corner to the other, with its other sizes in proportion.
    pub fn pulled(&self, width: Nm, height: Nm) -> Form {
        let (w, h) = (width.max(LEAST), height.max(LEAST));
        let was = self.extent();
        let scaled = |v: Nm, now: Nm, was: Nm| {
            let new = f64::from(v) * f64::from(now) / f64::from(was.max(1));
            ((new / f64::from(MM / 10)).round() as Nm * (MM / 10)).max(LEAST)
        };
        let across = w.max(h);
        match *self {
            Form::Rectangle { radius, .. } => Form::Rectangle { width: w, height: h, radius },
            Form::Circle { .. } => Form::Circle { diameter: across },
            Form::Ring { hole, .. } => {
                Form::Ring { diameter: across, hole: scaled(hole, across, was.0) }
            }
            Form::Ell { cut, radius, corner, .. } => {
                let cut = [scaled(cut[0], w, was.0), scaled(cut[1], h, was.1)];
                Form::Ell { width: w, height: h, cut, radius, corner }
            }
        }
        .tidy()
    }

    /// The same in larger, so that it holds so many square millimetres.
    pub fn grown_to(&self, area: f64) -> Form {
        let mut new = *self;
        let half = f64::from(MM / 2);
        // The hole is there for something that goes through it.
        if let Form::Ring { diameter, hole } = *self {
            let all = area * f64::from(MM).powi(2) * 4.0 / std::f64::consts::PI + f64::from(hole).powi(2);
            let least = (all.sqrt() / half).ceil() * half;
            return Form::Ring { diameter: diameter.max(least as Nm), hole };
        }
        for _ in 0..20 {
            let by = (area / new.area().max(1.0)).sqrt();
            if by <= 1.0 {
                break;
            }
            let up = |v: Nm| ((f64::from(v) * by / half).ceil() * half) as Nm;
            new = match new {
                Form::Rectangle { width, height, radius } => {
                    Form::Rectangle { width: up(width), height: up(height), radius }
                }
                Form::Circle { diameter } => Form::Circle { diameter: up(diameter) },
                Form::Ring { .. } => return new,
                Form::Ell { width, height, cut, radius, corner } => {
                    let cut = cut.map(up);
                    Form::Ell { width: up(width), height: up(height), cut, radius, corner }
                }
            };
        }
        new.checked().unwrap_or(*self)
    }

    /// Its edge, and the edge of the hole in a ring.
    pub fn paths(&self, center: Pt) -> Vec<Path> {
        match *self {
            Form::Rectangle { width, height, radius } => {
                let min = center - pt(width / 2, height / 2);
                let max = min + pt(width, height);
                let corners = [min, pt(max.x, min.y), max, pt(min.x, max.y)];
                vec![Path::rounded(&corners, radius)]
            }
            Form::Circle { diameter } => vec![Path::circle(center, diameter / 2)],
            Form::Ring { diameter, hole } => {
                vec![Path::circle(center, diameter / 2), Path::circle(center, hole / 2)]
            }
            Form::Ell { width, height, cut, radius, corner } => {
                let is_right = matches!(corner, Corner::TopRight | Corner::BottomRight);
                let is_top = matches!(corner, Corner::TopRight | Corner::TopLeft);
                let place = |x: Nm, y: Nm| {
                    let x = if is_right { x } else { width - x };
                    let y = if is_top { y } else { height - y };
                    center - pt(width / 2, height / 2) + pt(x, y)
                };
                let (in_x, in_y) = (width - cut[0], cut[1]);
                let corners = [
                    place(0, 0),
                    place(in_x, 0),
                    place(in_x, in_y),
                    place(width, in_y),
                    place(width, height),
                    place(0, height),
                ];
                vec![Path::rounded(&corners, radius)]
            }
        }
    }

    /// In square millimetres.
    pub fn area(&self) -> f64 {
        let mm = |v: Nm| f64::from(v) / f64::from(MM);
        // What a full set of rounded corners takes away.
        let round = |r: Nm| (4.0 - std::f64::consts::PI) * mm(r) * mm(r);
        let disc = |d: Nm| std::f64::consts::PI / 4.0 * mm(d) * mm(d);
        match *self {
            Form::Rectangle { width, height, radius } => mm(width) * mm(height) - round(radius),
            Form::Circle { diameter } => disc(diameter),
            Form::Ring { diameter, hole } => disc(diameter) - disc(hole),
            Form::Ell { width, height, cut, radius, .. } => {
                mm(width) * mm(height) - mm(cut[0]) * mm(cut[1]) - round(radius)
            }
        }
    }
}

/// As one types it for a command: `40x30`, `40x30 r3`, `circle 50`, `ring 60/20`,
/// `L 60x40/30x20 r2 bottom left`.
impl Display for Form {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let mm = |v: Nm| format_mm(v);
        let round = |r: Nm| if r > 0 { format!(" r{}", mm(r)) } else { String::new() };
        match *self {
            Form::Rectangle { width, height, radius } => {
                write!(f, "{}x{}{}", mm(width), mm(height), round(radius))
            }
            Form::Circle { diameter } => write!(f, "circle {}", mm(diameter)),
            Form::Ring { diameter, hole } => write!(f, "ring {}/{}", mm(diameter), mm(hole)),
            Form::Ell { width, height, cut, radius, corner } => {
                let [a, b] = cut.map(mm);
                write!(f, "L {}x{}/{a}x{b}{}", mm(width), mm(height), round(radius))?;
                if corner == Corner::TopRight { Ok(()) } else { write!(f, " {}", corner.name()) }
            }
        }
    }
}

impl FromStr for Form {
    type Err = String;

    fn from_str(text: &str) -> Result<Form, String> {
        let help = || {
            "A shape is written as 40x30, 40x30 r3, circle 50, ring 60/20 or L 60x40/30x20, in mm"
                .to_owned()
        };
        let low = text.trim().to_lowercase();
        let mut corner = Corner::TopRight;
        let mut rest = low.as_str();
        for c in Corner::ALL {
            if let Some(left) = rest.strip_suffix(c.name()) {
                (corner, rest) = (c, left);
                break;
            }
        }
        let words: Vec<&str> = rest.split_whitespace().collect();
        let size = |s: &str| {
            let s = s.trim().trim_end_matches("mm");
            parse_mm(s).ok_or_else(help)
        };
        let pair = |s: &str| -> Result<[Nm; 2], String> {
            let (a, b) = s.split_once(['x', '×', '*']).ok_or_else(help)?;
            Ok([size(a)?, size(b)?])
        };
        let radius = |s: Option<&&str>| match s {
            None => Ok(0),
            Some(s) => size(s.strip_prefix('r').ok_or_else(help)?),
        };
        let form = match words[..] {
            ["circle" | "round", d] => Form::Circle { diameter: size(d)? },
            ["ring", s] => {
                let (a, b) = s.split_once('/').ok_or_else(help)?;
                Form::Ring { diameter: size(a)?, hole: size(b)? }
            }
            ["l", s, ref more @ ..] if more.len() < 2 => {
                let (all, cut) = s.split_once('/').ok_or_else(help)?;
                let ([width, height], cut) = (pair(all)?, pair(cut)?);
                Form::Ell { width, height, cut, radius: radius(more.first())?, corner }
            }
            [s, ref more @ ..] if more.len() < 2 => {
                let [width, height] = pair(s)?;
                Form::Rectangle { width, height, radius: radius(more.first())? }
            }
            _ => return Err(help()),
        };
        form.checked()
    }
}
