use super::Converter;
use crate::records::{RegionKind, Vertex, VertexArc};
use crate::shapes::{
    Edge, area, chain, edges, is_sliver, remove_jogs, tidy, touches_itself, with_arcs,
    without_spikes,
};
use ecad_geom::{Chain, Nm, Pt, pt};
use ecad_import::Level;
use ecad_import::board::{Drawing, Layer};

/// The width of the board's edge, which has no meaning.
const WIDTH: Nm = 50_000;

/// Reads outlines that are kept as `KINDn`, `VXn`, `VYn` and so on.
pub fn vertices(p: &crate::props::Props) -> Vec<Vertex> {
    let one = |i: usize| {
        let length = |k: &str| p.length(&format!("{k}{i}"));
        let position = pt(length("VX")?, -length("VY")?);
        let round = p.int(&format!("KIND{i}")).unwrap_or(0) != 0;
        let arc = round.then(|| VertexArc {
            center: pt(length("CX").unwrap_or(0), -length("CY").unwrap_or(0)),
            radius: length("R").unwrap_or(0),
            start: p.number(&format!("SA{i}")).unwrap_or(0.0),
            end: p.number(&format!("EA{i}")).unwrap_or(0.0),
        });
        Some(Vertex { position, arc })
    };
    (0..).map_while(one).collect()
}

impl Converter<'_> {
    /// The edge of the board with its cutouts.
    pub fn read_edge(&mut self) -> Option<Chain> {
        let outline = vertices(&self.doc.board);
        let mut outline_edges = edges(&outline);
        let jogs = remove_jogs(&mut outline_edges);
        if jogs > 0 {
            let text =
                "Tiny steps back along the board's edge were removed, as they made it cross itself";
            self.report.add(Level::Info, text);
        }
        let regions = if self.doc.shape_regions.is_empty() {
            &self.doc.regions
        } else {
            &self.doc.shape_regions
        };
        let cutouts: Vec<&Vec<Vertex>> = regions
            .iter()
            .filter(|r| r.kind == RegionKind::BoardCutout)
            .map(|r| &r.outline)
            .collect();
        let mut all: Vec<Edge> = Vec::new();
        let board = chain(&outline_edges);
        if board.points().len() < 3 {
            self.report.add(Level::Lost, "The board's outline, which the file does not have");
            cutouts.iter().for_each(|c| all.extend(edges(c)));
        } else {
            let mut material = area(&board, &[]);
            let whole = material.area();
            let mut holes = 0.0;
            for c in &cutouts {
                let hole = area(&chain(&edges(c)), &[]);
                holes += hole.area();
                material.subtract(&hole);
            }
            let inside = !touches_itself(&board)
                && material.polygons.len() == 1
                && material.polygons[0].holes.len() == cutouts.len()
                && (whole - holes - material.area()).abs() < 1e-6 * whole;
            if inside {
                all.extend(&outline_edges);
                cutouts.iter().for_each(|c| all.extend(edges(c)));
            } else {
                // Cutouts reach over the edge or over each other, or the edge over itself, so
                // together they make another one.
                let circle = |v: &Vertex| v.arc.map(|a| (a.center, a.radius));
                let circles: Vec<(Pt, Nm)> = outline
                    .iter()
                    .chain(cutouts.iter().flat_map(|c| c.iter()))
                    .filter_map(circle)
                    .collect();
                for ring in material.rings() {
                    let ring = without_spikes(ring);
                    if is_sliver(&ring) {
                        continue;
                    }
                    let mut e = with_arcs(&ring, &circles);
                    tidy(&mut e);
                    all.extend(e);
                }
            }
        }
        let found = (board.points().len() >= 3).then_some(board);
        for e in all {
            // Some files have the edge as a drawing too.
            let line = Drawing::line(e.geometry(), WIDTH, Layer::EDGE);
            self.board.drawings.push(line);
        }
        found
    }
}
