//! 3D models: files that came with a design, and new ones for bodies that are only described.

use crate::write::file_name;
use ecad_poly::PolySet;
use std::fmt::Write;

/// A simple solid. Lengths are in millimetres, x goes right, y up and z away from the board.
#[derive(Clone, PartialEq, Debug)]
pub struct Body {
    pub shape: Shape,
    /// From 0 to 1.
    pub color: [f64; 3],
    pub tilt: Option<Tilt>,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Shape {
    /// Areas made thick. Of the rings of an area, the first is its outline and the others are
    /// holes.
    Prism {
        areas: Vec<Vec<Vec<[f64; 2]>>>,
        bottom: f64,
        top: f64,
    },
    Cylinder {
        center: [f64; 2],
        radius: f64,
        bottom: f64,
        top: f64,
    },
    Sphere {
        center: [f64; 3],
        radius: f64,
    },
}

/// Turns a body about a point, first about x and then about y, in degrees.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Tilt {
    pub about: [f64; 3],
    pub x: f64,
    pub y: f64,
}

type Vector = [f64; 3];

/// How far apart two bodies may be and still count as the same, as parts are turned and rounded.
const NEAR: f64 = 0.005;

fn near(a: &[f64], b: &[f64]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a - b).abs() <= NEAR)
}

fn same_ring(a: &[[f64; 2]], b: &[[f64; 2]]) -> bool {
    let n = a.len();
    n == b.len() && (0..n).any(|s| (0..n).all(|i| near(&a[i], &b[(i + s) % n])))
}

impl Body {
    /// An area of the board made thick. `None` if nothing is left of it.
    pub fn prism(area: &PolySet, bottom: f64, top: f64, color: [f64; 3]) -> Option<Body> {
        let mm = |p: &ecad_geom::Pt| [f64::from(p.x) / 1e6, -f64::from(p.y) / 1e6];
        let areas: Vec<_> = area
            .polygons
            .iter()
            .map(|p| p.rings().filter(|r| r.len() > 2).map(|r| r.iter().map(mm).collect()))
            .map(Iterator::collect::<Vec<Vec<_>>>)
            .filter(|rings| !rings.is_empty())
            .collect();
        let shape = Shape::Prism { areas, bottom, top };
        (top > bottom && !area.is_empty()).then_some(Body { shape, color, tilt: None })
    }

    fn is_like(&self, other: &Body) -> bool {
        let tilt = match (self.tilt, other.tilt) {
            (None, None) => true,
            (Some(a), Some(b)) => near(&a.about, &b.about) && near(&[a.x, a.y], &[b.x, b.y]),
            _ => false,
        };
        let shape = match (&self.shape, &other.shape) {
            (
                Shape::Prism { areas: a, bottom: from, top: to },
                Shape::Prism { areas: b, bottom, top },
            ) => {
                let same = |a: &Vec<Vec<[f64; 2]>>, b: &Vec<Vec<[f64; 2]>>| {
                    a.len() == b.len() && a.iter().all(|r| b.iter().any(|s| same_ring(r, s)))
                };
                near(&[*from, *to], &[*bottom, *top])
                    && a.len() == b.len()
                    && a.iter().all(|x| b.iter().any(|y| same(x, y)))
            }
            (
                Shape::Cylinder { center: a, radius: r, bottom: from, top: to },
                Shape::Cylinder { center: b, radius, bottom, top },
            ) => near(a, b) && near(&[*r, *from, *to], &[*radius, *bottom, *top]),
            (Shape::Sphere { center: a, radius: r }, Shape::Sphere { center: b, radius }) => {
                near(a, b) && near(&[*r], &[*radius])
            }
            _ => false,
        };
        tilt && shape && near(&self.color, &other.color)
    }
}

/// The model files of a design. Each is there only once, however many parts use it.
#[derive(Clone, Debug, Default)]
pub struct Models {
    files: Vec<(String, Vec<u8>)>,
    made: Vec<(String, Vec<Body>)>,
}

impl Models {
    /// Adds a file. Gives the name it got, as others can have its name already.
    pub fn add(&mut self, name: &str, content: Vec<u8>) -> String {
        if let Some((name, _)) = self.files.iter().find(|(_, c)| *c == content) {
            return name.clone();
        }
        let name = self.free_name(name);
        self.files.push((name.clone(), content));
        name
    }

    /// Makes a file of bodies.
    pub fn make(&mut self, name: &str, bodies: Vec<Body>) -> String {
        let same = |(_, known): &&(String, Vec<Body>)| {
            known.len() == bodies.len() && known.iter().zip(&bodies).all(|(a, b)| a.is_like(b))
        };
        if let Some((name, _)) = self.made.iter().find(same) {
            return name.clone();
        }
        let name = self.free_name(&format!("{name}.step"));
        self.files.push((name.clone(), step(&name, &bodies).into_bytes()));
        self.made.push((name.clone(), bodies));
        name
    }

    pub fn into_files(self) -> Vec<(String, Vec<u8>)> {
        self.files
    }

    fn free_name(&self, wanted: &str) -> String {
        let wanted = file_name(wanted);
        let (base, end) = wanted.rsplit_once('.').unwrap_or((&wanted, "step"));
        let taken = |n: &String| self.files.iter().any(|(f, _)| f.eq_ignore_ascii_case(n));
        (1..)
            .map(|i| if i == 1 { format!("{base}.{end}") } else { format!("{base}_{i}.{end}") })
            .find(|n| !taken(n))
            .unwrap_or(wanted)
    }
}

/// The place of a body and its axes.
struct Frame {
    origin: Vector,
    axes: [Vector; 3],
    about: Vector,
}

impl Frame {
    fn new(tilt: Option<Tilt>) -> Frame {
        let Some(t) = tilt else {
            let axes = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
            return Frame { origin: [0.0; 3], axes, about: [0.0; 3] };
        };
        let ((sx, cx), (sy, cy)) = (t.x.to_radians().sin_cos(), t.y.to_radians().sin_cos());
        let axes = [[cy, 0.0, -sy], [sy * sx, cx, cy * sx], [sy * cx, -sx, cy * cx]];
        Frame { origin: t.about, axes, about: t.about }
    }

    fn direction(&self, v: Vector) -> Vector {
        std::array::from_fn(|i| (0..3).map(|a| self.axes[a][i] * v[a]).sum())
    }

    fn point(&self, p: Vector) -> Vector {
        let v = self.direction(std::array::from_fn(|i| p[i] - self.about[i]));
        std::array::from_fn(|i| v[i] + self.origin[i])
    }
}

const X: Vector = [1.0, 0.0, 0.0];
const UP: Vector = [0.0, 0.0, 1.0];
const DOWN: Vector = [0.0, 0.0, -1.0];

/// Writes a STEP file line by line.
struct Step {
    text: String,
    last: usize,
}

/// Several lines by their numbers, as a list in a line has them.
fn list(ids: &[usize]) -> String {
    ids.iter().map(|i| format!("#{i}")).collect::<Vec<_>>().join(",")
}

/// A number as STEP wants it, always with a point.
fn number(v: f64) -> String {
    let text = format!("{v:.7}");
    let text = text.trim_end_matches('0');
    if text == "-0." { "0.".to_owned() } else { text.to_owned() }
}

fn triple(v: Vector) -> String {
    v.map(number).join(",")
}

impl Step {
    fn line(&mut self, content: &str) -> usize {
        self.last += 1;
        _ = writeln!(self.text, "#{}={content};", self.last);
        self.last
    }

    fn vertex(&mut self, f: &Frame, p: Vector) -> usize {
        let at = self.point(f, p);
        self.line(&format!("VERTEX_POINT('',#{at})"))
    }

    fn point(&mut self, f: &Frame, p: Vector) -> usize {
        self.line(&format!("CARTESIAN_POINT('',({}))", triple(f.point(p))))
    }

    fn direction(&mut self, f: &Frame, v: Vector) -> usize {
        self.line(&format!("DIRECTION('',({}))", triple(f.direction(v))))
    }

    /// Axes at a point, by the directions of z and x.
    fn axes(&mut self, f: &Frame, at: Vector, z: Vector, x: Vector) -> usize {
        let (p, z, x) = (self.point(f, at), self.direction(f, z), self.direction(f, x));
        self.line(&format!("AXIS2_PLACEMENT_3D('',#{p},#{z},#{x})"))
    }

    fn straight(&mut self, f: &Frame, a: (Vector, usize), b: (Vector, usize)) -> usize {
        let v: Vector = std::array::from_fn(|i| b.0[i] - a.0[i]);
        let length = v.iter().map(|v| v * v).sum::<f64>().sqrt();
        let (p, d) = (self.point(f, a.0), self.direction(f, v.map(|v| v / length)));
        let v = self.line(&format!("VECTOR('',#{d},1.)"));
        let line = self.line(&format!("LINE('',#{p},#{v})"));
        self.line(&format!("EDGE_CURVE('',#{},#{},#{line},.T.)", a.1, b.1))
    }

    fn circle(&mut self, f: &Frame, center: Vector, radius: f64, vertex: usize) -> usize {
        let axes = self.axes(f, center, UP, X);
        let circle = self.line(&format!("CIRCLE('',#{axes},{})", number(radius)));
        self.line(&format!("EDGE_CURVE('',#{vertex},#{vertex},#{circle},.T.)"))
    }

    /// A closed way along edges, each forwards or backwards.
    fn way(&mut self, edges: &[(usize, bool)]) -> usize {
        let all: Vec<usize> = edges
            .iter()
            .map(|(e, along)| {
                let way = if *along { "T" } else { "F" };
                self.line(&format!("ORIENTED_EDGE('',*,*,#{e},.{way}.)"))
            })
            .collect();
        self.line(&format!("EDGE_LOOP('',({}))", list(&all)))
    }

    fn face(&mut self, ways: &[usize], surface: usize) -> usize {
        let bounds: Vec<usize> = ways
            .iter()
            .enumerate()
            .map(|(i, w)| {
                let kind = if i == 0 { "FACE_OUTER_BOUND" } else { "FACE_BOUND" };
                self.line(&format!("{kind}('',#{w},.T.)"))
            })
            .collect();
        self.line(&format!("ADVANCED_FACE('',({}),#{surface},.T.)", list(&bounds)))
    }

    fn plane(&mut self, f: &Frame, at: Vector, normal: Vector, x: Vector) -> usize {
        let axes = self.axes(f, at, normal, x);
        self.line(&format!("PLANE('',#{axes})"))
    }

    fn solid(&mut self, faces: &[usize]) -> usize {
        let shell = self.line(&format!("CLOSED_SHELL('',({}))", list(faces)));
        self.line(&format!("MANIFOLD_SOLID_BREP('',#{shell})"))
    }

    fn prism(&mut self, f: &Frame, rings: &[Vec<[f64; 2]>], bottom: f64, top: f64) -> usize {
        let mut faces = Vec::new();
        let (mut below, mut above) = (Vec::new(), Vec::new());
        for (i, ring) in rings.iter().enumerate() {
            // Outlines go to the left around the area and holes to the right.
            let mut ring = ring.clone();
            let turn = |i: usize| {
                let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
                a[0] * b[1] - a[1] * b[0]
            };
            if ((0..ring.len()).map(turn).sum::<f64>() > 0.0) != (i == 0) {
                ring.reverse();
            }
            let n = ring.len();
            let corners = [bottom, top].map(|z| {
                let place = |p: &[f64; 2]| [p[0], p[1], z];
                let places: Vec<Vector> = ring.iter().map(place).collect();
                places.into_iter().map(|p| (p, self.vertex(f, p))).collect::<Vec<_>>()
            });
            let around = corners.each_ref().map(|c| {
                (0..n).map(|i| self.straight(f, c[i], c[(i + 1) % n])).collect::<Vec<_>>()
            });
            let up: Vec<usize> =
                (0..n).map(|i| self.straight(f, corners[0][i], corners[1][i])).collect();
            for i in 0..n {
                let j = (i + 1) % n;
                let (a, b) = (ring[i], ring[j]);
                let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
                let length = dx.hypot(dy);
                let along = [dx / length, dy / length, 0.0];
                let plane = self.plane(f, corners[0][i].0, [along[1], -along[0], 0.0], along);
                let way =
                    [(around[0][i], true), (up[j], true), (around[1][i], false), (up[i], false)];
                let way = self.way(&way);
                faces.push(self.face(&[way], plane));
            }
            let back: Vec<_> = around[0].iter().rev().map(|e| (*e, false)).collect();
            below.push(self.way(&back));
            above.push(self.way(&around[1].iter().map(|e| (*e, true)).collect::<Vec<_>>()));
        }
        let start = rings[0][0];
        let plane = self.plane(f, [start[0], start[1], bottom], DOWN, X);
        faces.push(self.face(&below, plane));
        let plane = self.plane(f, [start[0], start[1], top], UP, X);
        faces.push(self.face(&above, plane));
        self.solid(&faces)
    }

    fn cylinder(&mut self, f: &Frame, [x, y]: [f64; 2], r: f64, bottom: f64, top: f64) -> usize {
        let ends = [bottom, top].map(|z| [x + r, y, z]);
        let ends = ends.map(|p| (p, self.vertex(f, p)));
        let [low, high] = [0, 1].map(|i| self.circle(f, [x, y, ends[i].0[2]], r, ends[i].1));
        let seam = self.straight(f, ends[0], ends[1]);
        let axes = self.axes(f, [x, y, bottom], UP, X);
        let side = self.line(&format!("CYLINDRICAL_SURFACE('',#{axes},{})", number(r)));
        let way = self.way(&[(low, true), (seam, true), (high, false), (seam, false)]);
        let mut faces = vec![self.face(&[way], side)];
        for (z, normal, edge, along) in [(bottom, DOWN, low, false), (top, UP, high, true)] {
            let plane = self.plane(f, [x, y, z], normal, X);
            let way = self.way(&[(edge, along)]);
            faces.push(self.face(&[way], plane));
        }
        self.solid(&faces)
    }

    /// Two halves that meet at the equator, as programs differ in how they want a whole sphere.
    fn sphere(&mut self, f: &Frame, center: Vector, r: f64) -> usize {
        let vertex = self.vertex(f, [center[0] + r, center[1], center[2]]);
        let equator = self.circle(f, center, r, vertex);
        let halves = [(UP, true), (DOWN, false)].map(|(z, along)| {
            let axes = self.axes(f, center, z, X);
            let surface = self.line(&format!("SPHERICAL_SURFACE('',#{axes},{})", number(r)));
            let way = self.way(&[(equator, along)]);
            self.face(&[way], surface)
        });
        self.solid(&halves)
    }

    fn body(&mut self, body: &Body, styled: &mut Vec<usize>, solids: &mut Vec<usize>) {
        let f = Frame::new(body.tilt);
        let first = solids.len();
        match &body.shape {
            Shape::Prism { areas, bottom, top } => {
                areas.iter().for_each(|a| solids.push(self.prism(&f, a, *bottom, *top)));
            }
            Shape::Cylinder { center, radius, bottom, top } => {
                solids.push(self.cylinder(&f, *center, *radius, *bottom, *top));
            }
            Shape::Sphere { center, radius } => solids.push(self.sphere(&f, *center, *radius)),
        }
        let color = self.line(&format!("COLOUR_RGB('',{})", triple(body.color)));
        let fill = self.line(&format!("FILL_AREA_STYLE_COLOUR('',#{color})"));
        let fill = self.line(&format!("FILL_AREA_STYLE('',(#{fill}))"));
        let fill = self.line(&format!("SURFACE_STYLE_FILL_AREA(#{fill})"));
        let side = self.line(&format!("SURFACE_SIDE_STYLE('',(#{fill}))"));
        let usage = self.line(&format!("SURFACE_STYLE_USAGE(.BOTH.,#{side})"));
        let style = self.line(&format!("PRESENTATION_STYLE_ASSIGNMENT((#{usage}))"));
        for s in &solids[first..] {
            styled.push(self.line(&format!("STYLED_ITEM('color',(#{style}),#{s})")));
        }
    }
}

/// Bodies as a STEP file.
fn step(name: &str, bodies: &[Body]) -> String {
    let name: String =
        name.chars().map(|c| if c.is_ascii() && !"'\\".contains(c) { c } else { '_' }).collect();
    let text = format!(
        "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('Shapes of a part'),'2;1');\n\
         FILE_NAME('{name}','2000-01-01T00:00:00',(''),(''),'','','');\n\
         FILE_SCHEMA(('AUTOMOTIVE_DESIGN {{ 1 0 10303 214 1 1 1 1 }}'));\nENDSEC;\nDATA;\n"
    );
    let mut s = Step { text, last: 0 };
    let app = s.line("APPLICATION_CONTEXT('automotive design')");
    let standard = "'international standard','automotive_design',2000";
    s.line(&format!("APPLICATION_PROTOCOL_DEFINITION({standard},#{app})"));
    let context = s.line(&format!("PRODUCT_CONTEXT('',#{app},'mechanical')"));
    let product = s.line(&format!("PRODUCT('{name}','{name}','',(#{context}))"));
    s.line(&format!("PRODUCT_RELATED_PRODUCT_CATEGORY('part',$,(#{product}))"));
    let formation = s.line(&format!("PRODUCT_DEFINITION_FORMATION('','',#{product})"));
    let context = s.line(&format!("PRODUCT_DEFINITION_CONTEXT('part definition',#{app},'design')"));
    let definition = s.line(&format!("PRODUCT_DEFINITION('design','',#{formation},#{context})"));
    let shape = s.line(&format!("PRODUCT_DEFINITION_SHAPE('','',#{definition})"));
    let mm = s.line("(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
    let radian = s.line("(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.))");
    let solid = s.line("(NAMED_UNIT(*)SI_UNIT($,.STERADIAN.)SOLID_ANGLE_UNIT())");
    let close = s.line(&format!(
        "UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-5),#{mm},'distance_accuracy_value','')"
    ));
    let space = s.line(&format!(
        "(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#{close}))\
         GLOBAL_UNIT_ASSIGNED_CONTEXT((#{mm},#{radian},#{solid}))REPRESENTATION_CONTEXT('',''))"
    ));
    let (mut styled, mut solids) = (Vec::new(), Vec::new());
    solids.push(s.axes(&Frame::new(None), [0.0; 3], UP, X));
    bodies.iter().for_each(|b| s.body(b, &mut styled, &mut solids));
    let all =
        s.line(&format!("ADVANCED_BREP_SHAPE_REPRESENTATION('',({}),#{space})", list(&solids)));
    s.line(&format!("SHAPE_DEFINITION_REPRESENTATION(#{shape},#{all})"));
    s.line(&format!(
        "MECHANICAL_DESIGN_GEOMETRIC_PRESENTATION_REPRESENTATION('',({}),#{space})",
        list(&styled)
    ));
    s.text += "ENDSEC;\nEND-ISO-10303-21;\n";
    s.text
}

#[cfg(test)]
mod tests {
    use super::*;
    use ecad_solid::{Fineness, Solid, read};

    fn made(bodies: Vec<Body>) -> Solid {
        read("a.step", step("a.step", &bodies).as_bytes(), Fineness::default()).expect("a model")
    }

    /// What the triangles enclose. It is only right if all of them face outwards.
    fn volume(s: &Solid) -> f64 {
        let mut sum = 0.0;
        for p in &s.pieces {
            for t in &p.triangles {
                let [a, b, c] = t.map(|i| p.points[i as usize].map(f64::from));
                sum += a[0] * (b[1] * c[2] - b[2] * c[1])
                    + a[1] * (b[2] * c[0] - b[0] * c[2])
                    + a[2] * (b[0] * c[1] - b[1] * c[0]);
            }
        }
        sum / 6.0
    }

    fn square(at: f64, size: f64) -> Vec<[f64; 2]> {
        vec![[at, at], [at + size, at], [at + size, at + size], [at, at + size]]
    }

    const RED: [f64; 3] = [1.0, 0.0, 0.0];

    fn body(shape: Shape) -> Body {
        Body { shape, color: RED, tilt: None }
    }

    #[test]
    fn bodies_become_solids() {
        let areas = vec![vec![square(0.0, 4.0), square(1.0, 2.0)]];
        let s = made(vec![body(Shape::Prism { areas, bottom: 0.5, top: 1.5 })]);
        assert!(s.warnings.is_empty(), "{:?}", s.warnings);
        assert_eq!(s.bounds(), Some([[0.0, 0.0, 0.5], [4.0, 4.0, 1.5]]));
        assert!((volume(&s) - 12.0).abs() < 1e-3, "{}", volume(&s));
        let c = Shape::Cylinder { center: [5.0, 0.0], radius: 2.0, bottom: 0.0, top: 3.0 };
        let v = volume(&made(vec![body(c)]));
        assert!((v / (12.0 * std::f64::consts::PI) - 1.0).abs() < 0.04, "{v}");
        let s = Shape::Sphere { center: [0.0, 0.0, 3.0], radius: 3.0 };
        let v = volume(&made(vec![body(s)]));
        assert!((v / (36.0 * std::f64::consts::PI) - 1.0).abs() < 0.06, "{v}");
    }

    #[test]
    fn tilted_bodies_turn_about_their_point() {
        let prism = Shape::Prism { areas: vec![vec![square(0.0, 1.0)]], bottom: 0.0, top: 5.0 };
        let tilt = Some(Tilt { about: [0.0; 3], x: 90.0, y: 0.0 });
        let b = made(vec![Body { tilt, ..body(prism) }]).bounds().unwrap();
        let expected = [[0.0, -5.0, 0.0], [1.0, 0.0, 1.0]];
        let same = |i: usize, j: usize| (b[i][j] - expected[i][j]).abs() < 1e-4;
        assert!((0..6).all(|i| same(i / 3, i % 3)), "{b:?}");
    }

    #[test]
    fn same_models_are_there_once() {
        let mut m = Models::default();
        let cylinder =
            |r| vec![body(Shape::Cylinder { center: [0.0; 2], radius: r, bottom: 0.0, top: 1.0 })];
        assert_eq!(m.make("A", cylinder(1.0)), "A.step");
        assert_eq!(m.make("B", cylinder(1.0004)), "A.step");
        assert_eq!(m.make("a", cylinder(2.0)), "a_2.step");
        assert_eq!(m.add("x/y.STEP", vec![1]), "x_y.STEP");
        assert_eq!(m.add("z.STEP", vec![1]), "x_y.STEP");
        assert_eq!(m.into_files().len(), 3);
    }
}
