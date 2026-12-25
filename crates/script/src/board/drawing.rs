//! The board's edge, drawings and texts.

use super::*;
use ecad_edit::values::{child, format_angle, quoted, set_value, yes};
use ecad_geom::{Angle, format_mm};

fn xy(p: Pt) -> String {
    format!("{} {}", format_mm(p.x), format_mm(p.y))
}

/// Usual widths of lines, as KiCad has them for new boards.
fn usual_width(l: Layer) -> Nm {
    match l {
        l if l.is_copper() => 200_000,
        Layer::EDGE | Layer::F_COURTYARD | Layer::B_COURTYARD => 50_000,
        _ => 100_000,
    }
}

impl BoardWorld<'_, '_> {
    pub(super) fn drawing_words(&mut self, mut c: Call) -> Result<Datum, Refusal> {
        match c.word() {
            "edge" => {
                let Some(Datum::Shape(s)) = c.take("shape") else { return refuse("the edge needs a shape", c.usage()) };
                let loops = self.place.loops(&s)?;
                let old = self.board().shapes.iter().filter(|s| s.layers.contains(Layer::EDGE)).map(|s| s.node);
                let old: Vec<NodeId> = old.collect();
                if !old.is_empty() {
                    self.change().delete(&old).map_err(failed)?;
                }
                for l in loops {
                    self.lines(&l, Layer::EDGE, usual_width(Layer::EDGE))?;
                }
                Ok(Datum::None)
            }
            "draw" => {
                let layer = c.text("layer").map_or(Ok(Layer::F_SILK), |l| self.layer(&l))?;
                let width = c.num("w").map_or(Ok(usual_width(layer)), |w| length(w, "a line's width"))?;
                let fill = c.flag("fill").unwrap_or(false);
                let nodes = match c.take("what") {
                    Some(Datum::Shape(s)) => {
                        let loops = self.place.loops(&s)?;
                        match loops.as_slice() {
                            [one] if fill => vec![self.filled(one, layer)?],
                            _ if fill => {
                                return refuse("a filled drawing cannot have holes", "draw it in pieces without holes");
                            }
                            all => {
                                let mut nodes = Vec::new();
                                for l in all {
                                    nodes.extend(self.lines(l, layer, width)?);
                                }
                                nodes
                            }
                        }
                    }
                    Some(Datum::Path(_)) if fill => {
                        return refuse("a path cannot be filled", "use a shape such as poly(...)");
                    }
                    Some(Datum::Path(p)) => {
                        let pieces = self.place.path(&p)?;
                        self.lines(&pieces, layer, width)?
                    }
                    _ => return refuse("there is nothing to draw", c.usage()),
                };
                Ok(self.things(DRAWING, nodes))
            }
            "text" => {
                let layer = c.text("layer").map_or(Ok(Layer::F_SILK), |l| self.layer(&l))?;
                let size = c.num("size").map_or(Ok(1_000_000), |s| length(s, "a letter"))?;
                let Some(at) = self.point(&mut c, None)? else { return refuse("a text needs a point", c.usage()) };
                let angle = format_angle(Angle(c.num("rot").unwrap_or(0.0)).normalized());
                let new = format!(
                    "(gr_text {} (at {} {angle}) (layer \"F.Cu\") \
                     (effects (font (size {} {}) (thickness {})){}))",
                    quoted(&c.text("text").unwrap_or_default()),
                    xy(at),
                    format_mm(size),
                    format_mm(size),
                    format_mm(ecad_geom::round(size as f64 * 0.15)),
                    if layer.is_back() { " (justify mirror)" } else { "" },
                );
                let node = self.add_drawing(&new, layer)?;
                Ok(self.thing(LABEL, node))
            }
            word => {
                let layer = c.text("layer").map(|l| self.layer(&l)).transpose()?;
                let board = self.board();
                if word == "drawings" {
                    let all = board.shapes.iter().filter(|s| layer.is_none_or(|l| s.layers.contains(l)));
                    let nodes = all.map(|s| s.node).collect();
                    return Ok(self.things(DRAWING, nodes));
                }
                let all = board.texts.iter().filter(|t| layer.is_none_or(|l| t.layer == l));
                let nodes = all.map(|t| t.node).collect();
                Ok(self.things(LABEL, nodes))
            }
        }
    }

    fn add_drawing(&mut self, new: &str, layer: Layer) -> Result<NodeId, Refusal> {
        let is_copper = layer.is_copper() || layer == Layer::EDGE;
        let edit = if is_copper { self.change() } else { self.change_looks() };
        let node = edit.add(new).map_err(failed)?;
        edit.set_layer(node, layer).map_err(failed)?;
        Ok(node)
    }

    fn lines(&mut self, all: &[Piece], layer: Layer, width: Nm) -> Result<Vec<NodeId>, Refusal> {
        let mut nodes = Vec::new();
        for p in all {
            let shape = match p {
                Piece::Line(a, b) => format!("(gr_line (start {}) (end {})", xy(*a), xy(*b)),
                Piece::Arc(a) => format!("(gr_arc (start {}) (mid {}) (end {})", xy(a.start), xy(a.mid), xy(a.end)),
                Piece::Circle(m, r) => format!("(gr_circle (center {}) (end {})", xy(*m), xy(*m + pt(*r, 0))),
            };
            let fill = if matches!(p, Piece::Circle(..)) { " (fill none)" } else { "" };
            let new = format!("{shape} (stroke (width {}) (type solid)){fill} (layer \"F.Cu\"))", format_mm(width));
            nodes.push(self.add_drawing(&new, layer)?);
        }
        Ok(nodes)
    }

    fn filled(&mut self, l: &[Piece], layer: Layer) -> Result<NodeId, Refusal> {
        let shape = match l {
            [Piece::Circle(m, r)] => format!("(gr_circle (center {}) (end {})", xy(*m), xy(*m + pt(*r, 0))),
            _ => format!("(gr_poly {}", super::copper::points(l)),
        };
        self.add_drawing(&format!("{shape} (stroke (width 0) (type solid)) (fill solid) (layer \"F.Cu\"))"), layer)
    }

    // ---- texts -----------------------------------------------------------------------------

    /// Makes the letters of a text this high, their lines in proportion.
    pub(super) fn set_letters(&mut self, node: NodeId, size: Nm) -> Result<(), Refusal> {
        let set = |doc: &mut ecad_sexpr::Doc| {
            let effects = child(doc, node, "effects");
            let font = child(doc, effects, "font");
            let to = format_mm(size);
            set_value(doc, font, "size", &format!("{to} {to}"))?;
            set_value(doc, font, "thickness", &format_mm(ecad_geom::round(size as f64 * 0.15)))?;
            doc.remove_where(node, |doc, n| doc.head(n) == Some("render_cache"));
            Ok::<_, EditError>(())
        };
        self.change_looks().change(node, set).map_err(failed)?.map_err(failed)
    }

    /// Makes a text read from the back, or from the front again.
    pub(super) fn mirror(&mut self, node: NodeId, on: bool) -> Result<(), Refusal> {
        let set = |doc: &mut ecad_sexpr::Doc| {
            let effects = child(doc, node, "effects");
            let justify = child(doc, effects, "justify");
            let is_word = |doc: &ecad_sexpr::Doc, n| doc.raw(n) == "mirror";
            if on && !doc.args(justify).any(|a| is_word(doc, a)) {
                let word = doc.new_atom("mirror");
                doc.append(justify, word);
            } else if !on {
                doc.remove_where(justify, |doc, n| is_word(doc, n));
            }
            if doc.args(justify).next().is_none() {
                doc.remove(effects, justify);
            }
        };
        debug_assert!(!yes(&self.edit.board().doc, node, "mirror"));
        self.change_looks().change(node, set).map_err(failed)
    }
}
