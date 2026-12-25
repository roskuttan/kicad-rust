use ecad_board::{Stroke, Table};
use ecad_geom::Pt;

/// The lines between the cells of a table and around it.
pub fn table_lines(t: &Table) -> Vec<(Pt, Pt, Stroke)> {
    let mut out = Vec::new();
    if t.cells.is_empty() || t.columns == 0 {
        return out;
    }
    let rows = t.cells.len() / t.columns;
    for (i, c) in t.cells.iter().enumerate() {
        let (row, column) = (i / t.columns, i % t.columns);
        let [_, b, c1, d] = c.content.corners;
        let header = t.header.filter(|_| row == 0);
        if c.span.0 > 0 && column + c.span.0 < t.columns {
            out.extend(header.or(t.column_lines).map(|stroke| (b, c1, stroke)));
        }
        if c.span.1 > 0 && row + c.span.1 < rows {
            out.extend(header.or(t.row_lines).map(|stroke| (c1, d, stroke)));
        }
    }
    if let Some(stroke) = t.outline {
        let corner = |cell: usize, i: usize| t.cells[cell].content.corners[i];
        let last = t.cells.len() - 1;
        let (a, b) = (corner(0, 0), corner(t.columns - 1, 1));
        let (c, d) = (corner(last, 2), corner(last + 1 - t.columns, 3));
        out.extend([(a, b), (b, c), (c, d), (d, a)].map(|(a, b)| (a, b, stroke)));
    }
    out
}
