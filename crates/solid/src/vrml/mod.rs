//! VRML files, version 1 and 2. A length of 1 is a tenth of an inch, as KiCad has it.

mod body;
mod scene;

use crate::{Error, Material, Piece, Solid};
use body::{Faces, Move};
use scene::Node;
use std::rc::Rc;

const UNIT: f32 = 2.54;
const MOST_TRIANGLES: usize = 20_000_000;

pub fn read(bytes: &[u8]) -> Result<Solid, Error> {
    let text = String::from_utf8_lossy(bytes);
    let is_first = text.trim_start().starts_with("#VRML V1");
    if !text.contains("#VRML") {
        return Err(Error::Damaged("it does not begin like a VRML file".to_owned()));
    }
    let nodes = scene::parse(&text);
    let mut reader = Reader { out: Solid::default(), triangles: 0 };
    let place = Move::scaled(UNIT);
    if is_first {
        let mut state = State { place, ..State::default() };
        for n in &nodes {
            reader.old(n, &mut state, 0);
        }
    } else {
        for n in &nodes {
            reader.visit(n, &place, 0);
        }
    }
    Ok(reader.out)
}

struct Reader {
    out: Solid,
    triangles: usize,
}

const DEEPEST: u32 = 100;

fn transform(n: &Node) -> Move {
    let mut out = Move::scaled(1.0);
    let center = n.vector("center").unwrap_or_default();
    let turn = |name| n.numbers(name).first_chunk::<4>().copied().unwrap_or([0.0, 0.0, 1.0, 0.0]);
    let back = |[x, y, z, a]: [f32; 4]| [x, y, z, -a];
    out = out.after_shift(n.vector("translation").unwrap_or_default()).after_shift(center);
    out = out.after_turn(turn("rotation")).after_turn(turn("scaleOrientation"));
    let scale = match (n.vector("scale"), n.number("scale")) {
        (Some(s), _) => s,
        (None, Some(s)) => [s; 3],
        _ => [1.0; 3],
    };
    // Version 1 calls it so.
    let scale = n.vector("scaleFactor").unwrap_or(scale);
    out.after_scale(scale)
        .after_turn(back(turn("scaleOrientation")))
        .after_shift(center.map(|c| -c))
}

/// Tells the look of a material, the `i`th if there are several.
fn material(n: &Node, i: usize) -> Material {
    let colors = n.numbers("diffuseColor");
    let at = if colors.len() >= 3 * (i + 1) { 3 * i } else { 0 };
    let mut color = colors.get(at..at + 3).map_or([0.8; 3], |c| [c[0], c[1], c[2]]);
    // Some only shine or glow.
    for name in ["emissiveColor", "specularColor"] {
        if color == [0.0; 3] {
            color = n.vector(name).unwrap_or(color);
        }
    }
    let transparency = n.numbers("transparency");
    let transparency = transparency.get(i).or(transparency.first()).copied().unwrap_or(0.0);
    Material::of(color, 1.0 - transparency)
}

impl Reader {
    fn add(&mut self, piece: Piece) {
        self.triangles += piece.triangles.len();
        if self.triangles < MOST_TRIANGLES && !piece.triangles.is_empty() {
            self.out.pieces.push(piece);
        }
    }

    fn visit(&mut self, n: &Rc<Node>, place: &Move, depth: u32) {
        if depth > DEEPEST || self.triangles > MOST_TRIANGLES {
            return;
        }
        match n.kind {
            "Shape" => self.shape(n, place),
            "Switch" => {
                let i = n.number("whichChoice").unwrap_or(-1.0);
                if let Some(child) = n.nodes("choice").get(i as usize).filter(|_| i >= 0.0) {
                    self.visit(child, place, depth + 1);
                }
            }
            "LOD" => {
                if let Some(finest) = n.nodes("level").first() {
                    self.visit(finest, place, depth + 1);
                }
            }
            "Inline" => {
                let text = "it refers to another file, which is not read".to_owned();
                if !self.out.warnings.contains(&text) {
                    self.out.warnings.push(text);
                }
            }
            _ => {
                let place = if n.kind == "Transform" { place.after(&transform(n)) } else { *place };
                for child in n.nodes("children").iter().chain(&n.children) {
                    self.visit(child, &place, depth + 1);
                }
            }
        }
    }

    fn shape(&mut self, n: &Node, place: &Move) {
        let look = n.node("appearance").and_then(|a| a.node("material"));
        let material = look.map_or(Material::default(), |m| material(m, 0));
        let Some(g) = n.node("geometry") else { return };
        let number = |name, usual| g.number(name).unwrap_or(usual);
        let mut faces = match g.kind {
            "IndexedFaceSet" => {
                let points = g.node("coord").map_or(&[][..], |c| c.numbers("point"));
                let mut f = Faces::new(points, g.numbers("coordIndex"));
                f.crease = number("creaseAngle", 0.0);
                if let Some(normals) = g.node("normal") {
                    let by_corner = g.flag("normalPerVertex", true);
                    f.set_normals(normals.numbers("vector"), g.numbers("normalIndex"), by_corner);
                }
                if let Some(colors) = g.node("color") {
                    let by_corner = g.flag("colorPerVertex", true);
                    let indices = g.numbers("colorIndex");
                    return self.colored(
                        &mut f,
                        colors.numbers("color"),
                        indices,
                        by_corner,
                        material,
                        place,
                        g,
                    );
                }
                f
            }
            "Box" => Faces::block(g.vector("size").unwrap_or([2.0; 3])),
            "Cylinder" => Faces::cone(
                [number("radius", 1.0); 2],
                number("height", 2.0),
                [g.flag("bottom", true), g.flag("top", true)],
                g.flag("side", true),
            ),
            "Cone" => Faces::cone(
                [number("bottomRadius", 1.0), 0.0],
                number("height", 2.0),
                [g.flag("bottom", true), false],
                g.flag("side", true),
            ),
            "Sphere" => Faces::ball(number("radius", 1.0)),
            _ => return,
        };
        faces.turned = !g.flag("ccw", true);
        self.add(faces.piece(material, place, |_| true));
    }

    /// Faces with colours of their own.
    #[allow(clippy::too_many_arguments)]
    fn colored(
        &mut self,
        faces: &mut Faces,
        colors: &[f32],
        indices: &[f32],
        by_corner: bool,
        usual: Material,
        place: &Move,
        g: &Node,
    ) {
        faces.turned = !g.flag("ccw", true);
        // Colours that change within a face are not shown, the first corner's is.
        let of_face: Vec<usize> = (0..faces.count())
            .map(|f| {
                let at = if by_corner { faces.start(f) } else { f };
                match indices.get(at) {
                    Some(i) => i.max(0.0) as usize,
                    None if by_corner => faces.first_point(f),
                    None => f,
                }
            })
            .collect();
        let mut kinds = of_face.clone();
        kinds.sort_unstable();
        kinds.dedup();
        for kind in kinds {
            let color = colors.get(3 * kind..3 * kind + 3).map(|c| [c[0], c[1], c[2]]);
            let material = color.map_or(usual, |c| Material::of(c, usual.opacity));
            let piece = faces.piece(material, place, |f| of_face[f] == kind);
            self.add(piece);
        }
    }

    /// Version 1 has no fields for what belongs to a shape. Each node changes how those behind it
    /// look, up to the end of the `Separator`.
    fn old<'a>(&mut self, n: &Rc<Node<'a>>, state: &mut State<'a>, depth: u32) {
        if depth > DEEPEST || self.triangles > MOST_TRIANGLES {
            return;
        }
        let number = |name, usual| n.number(name).unwrap_or(usual);
        let mut faces = match n.kind {
            "Separator" | "WWWAnchor" => {
                let mut inner = state.clone();
                n.children.iter().for_each(|c| self.old(c, &mut inner, depth + 1));
                return;
            }
            "Group" | "TransformSeparator" => {
                n.children.iter().for_each(|c| self.old(c, state, depth + 1));
                return;
            }
            "Switch" => {
                let i = n.number("whichChild").unwrap_or(-1.0);
                if i == -3.0 {
                    n.children.iter().for_each(|c| self.old(c, state, depth + 1));
                } else if let Some(c) = n.children.get(i as usize).filter(|_| i >= 0.0) {
                    self.old(c, state, depth + 1);
                }
                return;
            }
            "Transform" | "Translation" | "Rotation" | "Scale" => {
                state.place = state.place.after(&transform(n));
                return;
            }
            "MatrixTransform" => {
                if let Some(m) = n.numbers("matrix").first_chunk::<16>() {
                    state.place = state.place.after(&Move::from_rows(m));
                }
                return;
            }
            "Material" => {
                state.material = Some(n.clone());
                return;
            }
            "MaterialBinding" => {
                state.binding = n.word("value").unwrap_or("OVERALL");
                return;
            }
            "Coordinate3" => {
                state.points = Some(n.clone());
                return;
            }
            "ShapeHints" => {
                state.crease = number("creaseAngle", 0.5);
                state.turned = n.word("vertexOrdering") == Some("CLOCKWISE");
                return;
            }
            "IndexedFaceSet" => {
                let points = state.points.as_ref().map_or(&[][..], |p| p.numbers("point"));
                let mut f = Faces::new(points, n.numbers("coordIndex"));
                f.crease = state.crease;
                f.turned = state.turned;
                let by_face = state.binding.starts_with("PER_FACE");
                if let Some(m) = state.material.as_ref().filter(|_| by_face) {
                    let indices = n.numbers("materialIndex");
                    let of_face = |i: usize| match indices.get(i) {
                        Some(m) if state.binding.ends_with("INDEXED") => m.max(0.0) as usize,
                        _ => i,
                    };
                    let mut kinds: Vec<usize> = (0..f.count()).map(of_face).collect();
                    kinds.sort_unstable();
                    kinds.dedup();
                    for kind in kinds {
                        let piece =
                            f.piece(material(m, kind), &state.place, |i| of_face(i) == kind);
                        self.add(piece);
                    }
                    return;
                }
                f
            }
            "Cube" => Faces::block(["width", "height", "depth"].map(|s| number(s, 2.0))),
            "Cylinder" => {
                Faces::cone([number("radius", 1.0); 2], number("height", 2.0), [true; 2], true)
            }
            "Cone" => Faces::cone(
                [number("bottomRadius", 1.0), 0.0],
                number("height", 2.0),
                [true, false],
                true,
            ),
            "Sphere" => Faces::ball(number("radius", 1.0)),
            _ => return,
        };
        faces.turned = state.turned && n.kind == "IndexedFaceSet";
        let look = state.material.as_ref().map_or(Material::default(), |m| material(m, 0));
        self.add(faces.piece(look, &state.place, |_| true));
    }
}

#[derive(Clone)]
struct State<'a> {
    place: Move,
    material: Option<Rc<Node<'a>>>,
    binding: &'a str,
    points: Option<Rc<Node<'a>>>,
    crease: f32,
    turned: bool,
}

impl Default for State<'_> {
    fn default() -> Self {
        State {
            place: Move::scaled(1.0),
            material: None,
            binding: "OVERALL",
            points: None,
            crease: 0.5,
            turned: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(s: &Solid) -> f32 {
        let of = |p: &Piece, t: &[u32; 3]| {
            let [a, b, c] = t.map(|i| p.points[i as usize]);
            let u: [f32; 3] = std::array::from_fn(|i| b[i] - a[i]);
            let v: [f32; 3] = std::array::from_fn(|i| c[i] - a[i]);
            let n =
                [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
            n.iter().map(|c| c * c).sum::<f32>().sqrt() / 2.0
        };
        s.pieces.iter().flat_map(|p| p.triangles.iter().map(move |t| of(p, t))).sum()
    }

    #[test]
    fn reads_version_2() {
        let text = "#VRML V2.0 utf8\nTransform { translation 1 0 0 rotation 0 0 1 1.5707963 \
            scale 2 1 1 children Shape { appearance Appearance { material Material { \
            diffuseColor 0.1 0.2 0.3 transparency 0.5 } } geometry IndexedFaceSet { coord \
            Coordinate { point [ 0 0 0, 1 0 0, 1 1 0, 0 1 0 ] } coordIndex [ 0,1,2,3,-1 ] } } }";
        let s = read(text.as_bytes()).unwrap();
        assert_eq!(s.pieces.len(), 1);
        assert_eq!(s.pieces[0].material, Material::of([0.1, 0.2, 0.3], 0.5));
        // Twice as long along x, and then turned to y.
        let [min, max] = s.bounds().unwrap();
        let near = |a: [f32; 3], b: [f32; 3]| (0..3).all(|i| (a[i] - b[i] * UNIT).abs() < 1e-4);
        assert!(near(min, [0.0, 0.0, 0.0]) && near(max, [1.0, 2.0, 0.0]), "{min:?} {max:?}");
        assert!((area(&s) - 2.0 * UNIT * UNIT).abs() < 1e-3);
        assert!(s.pieces[0].normals.iter().all(|n| n[2] > 0.99));
    }

    #[test]
    fn reads_version_1() {
        let text = "#VRML V1.0 ascii\nSeparator { Separator { Material { diffuseColor [ 1 0 0, \
            0 0 1 ] } MaterialBinding { value PER_FACE_INDEXED } Coordinate3 { point [ 0 0 0, \
            1 0 0, 1 1 0, 0 1 0 ] } IndexedFaceSet { coordIndex [ 0,1,2,-1, 0,2,3,-1 ] \
            materialIndex [ 1, 0 ] } } Cube { width 1 height 1 depth 1 } }";
        let s = read(text.as_bytes()).unwrap();
        let colors: Vec<_> = s.pieces.iter().map(|p| p.material.color).collect();
        assert_eq!(colors, [[1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.6, 0.6, 0.6]]);
        assert!((area(&s) - 7.0 * UNIT * UNIT).abs() < 1e-3);
    }

    #[test]
    fn colors_of_faces_and_round_bodies() {
        let text = "#VRML V2.0 utf8\nShape { geometry IndexedFaceSet { coord Coordinate { point \
            [ 0 0 0 1 0 0 1 1 0 0 1 0 ] } colorPerVertex FALSE color Color { color [ 1 0 0 0 1 0 ] \
            } coordIndex [ 0 1 2 -1 0 2 3 -1 ] } } Shape { geometry Sphere { radius 1 } }";
        let s = read(text.as_bytes()).unwrap();
        assert_eq!(s.pieces.len(), 3);
        let ball = 4.0 * std::f32::consts::PI * UNIT * UNIT;
        assert!((area(&s) / (ball + UNIT * UNIT) - 1.0).abs() < 0.03);
    }
}
