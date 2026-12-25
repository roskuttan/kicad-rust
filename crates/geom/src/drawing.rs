//! Drawings and how they look, shared by boards and schematics.

use crate::{Angle, Arc, Chain, Nm, Pt};

#[derive(Clone, PartialEq, Debug)]
pub enum Geometry {
    Line(Pt, Pt),
    /// Opposite corners, and a corner radius. `angle` turns it around the first corner.
    Rect {
        a: Pt,
        b: Pt,
        radius: Nm,
        angle: Angle,
    },
    Circle {
        center: Pt,
        radius: Nm,
    },
    Arc(Arc),
    Polygon(Chain),
    Bezier([Pt; 4]),
    /// `arc` gives start and end angles when it is not a whole ellipse.
    Ellipse {
        center: Pt,
        major: Nm,
        minor: Nm,
        rotation: Angle,
        arc: Option<(Angle, Angle)>,
    },
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Stroke {
    pub width: Nm,
    pub style: LineStyle,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum LineStyle {
    #[default]
    Solid,
    Dash,
    Dot,
    DashDot,
    DashDotDot,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Fill {
    #[default]
    None,
    Solid,
    Hatch,
    ReverseHatch,
    CrossHatch,
}

/// An arrowhead or another figure at the end of a line.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct LineEnd {
    pub shape: EndShape,
    /// Size along the line and across it. 0 follows the other one, or the line's width.
    pub length: Nm,
    pub width: Nm,
    /// Width of its own outline.
    pub pen: Nm,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EndShape {
    Arrow,
    OpenArrow,
    Circle,
    Square,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum HAlign {
    Left,
    #[default]
    Center,
    Right,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum VAlign {
    Top,
    #[default]
    Center,
    Bottom,
}

/// As files have it: red, green, blue and opacity.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Color(pub [u8; 4]);
