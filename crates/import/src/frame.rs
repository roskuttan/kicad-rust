//! The frame around the pages of a schematic.

use ecad_geom::Nm;

/// What a program draws around its pages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameLook {
    pub border: bool,
    /// A box with the title and so on, at the right end of the lower edge.
    pub title: bool,
    pub margin: Nm,
}

/// The size of the box with the title: 3.5 by 0.6 inch.
const WIDTH: f64 = 88.9;
const ROW: f64 = 2.54;

/// A page frame in KiCad's format.
pub fn frame(look: FrameLook) -> String {
    let margin = look.margin as f64 / 1e6;
    let mut out = format!(
        "(kicad_wks\n\t(version 20231118)\n\t(generator \"ecad\")\n\t(setup (textsize 1.27 1.27) \
         (linewidth 0.15) (textlinewidth 0.15) (left_margin {margin}) (right_margin {margin}) \
         (top_margin {margin}) (bottom_margin {margin}))\n"
    );
    if look.border {
        out +=
            "\t(rect (name \"\") (start 0 0 ltcorner) (end 0 0) (repeat 2) (incrx 2) (incry 2))\n";
        for (corner, x, y) in
            [("ltcorner", 50, 0), ("lbcorner", 50, 0), ("ltcorner", 0, 50), ("rtcorner", 0, 50)]
        {
            let (to_x, to_y) = if x > 0 { (x, 2) } else { (2, y) };
            out += &format!(
                "\t(line (name \"\") (start {to_x} {to_y} {corner}) (end {x} {y} {corner}) (repeat 100) (incrx {x}) (incry {y}))\n"
            );
            let (at_x, at_y, first) = if x > 0 { (25, 1, "1") } else { (1, 25, "A") };
            out += &format!(
                "\t(tbtext \"{first}\" (name \"\") (pos {at_x} {at_y} {corner}) (font (size 1.3 1.3)) (justify center) (repeat 100) (incrx {x}) (incry {y}))\n"
            );
        }
    }
    if look.title {
        out += &title(if look.border { 2.0 } else { 0.0 });
    }
    out + ")\n"
}

fn title(inset: f64) -> String {
    let mut out = String::new();
    // Places are counted from the lower right corner.
    let x = |x: f64| WIDTH - x + inset;
    let y = |rows: f64| rows * ROW + inset;
    let mut line = |a: (f64, f64), b: (f64, f64)| {
        out += &format!(
            "\t(line (name \"\") (start {} {}) (end {} {}))\n",
            x(a.0),
            y(a.1),
            x(b.0),
            y(b.1)
        );
    };
    line((0.0, 0.0), (0.0, 6.0));
    for row in [1.0, 2.0, 4.0, 6.0] {
        line((0.0, row), (WIDTH, row));
    }
    line((17.78, 2.0), (17.78, 4.0));
    line((66.04, 2.0), (66.04, 4.0));
    line((48.26, 0.0), (48.26, 2.0));
    let mut text = |text: &str, at: (f64, f64), large: bool| {
        let size = if large { "2 2) bold" } else { "1.27 1.27)" };
        out += &format!(
            "\t(tbtext \"{text}\" (name \"\") (pos {} {}) (font (size {size}))\n",
            x(at.0),
            y(at.1)
        );
    };
    text("${TITLE}", (3.0, 4.9), true);
    text("Size: ${PAPER}", (1.0, 3.0), false);
    text("${COMPANY}", (19.0, 3.0), false);
    text("Rev: ${REVISION}", (67.0, 3.0), false);
    text("Date: ${ISSUE_DATE}", (1.0, 1.5), false);
    text("Sheet ${#} of ${##}", (49.5, 1.5), false);
    text("File: ${FILENAME}", (1.0, 0.5), false);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn can_be_read() {
        let look = FrameLook { border: true, title: true, margin: 5_080_000 };
        let doc = ecad_sexpr::Doc::parse(frame(look)).unwrap();
        assert_eq!(doc.find_all(doc.root(), "tbtext").count(), 11);
        assert_eq!(doc.find_all(doc.root(), "line").count(), 12);
    }
}
