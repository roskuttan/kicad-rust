//! What board makers build their boards of.

use ecad_board::Layer;
use ecad_signal::field::{Coat, Sheet};
use ecad_signal::{Copper, Insulation, Known, Stack};

const LIST: &str = include_str!("builds.txt");
/// The solder mask of the makers: 15 µm on copper and 30 µm beside it.
pub(crate) const MASK: Coat = Coat { permittivity: 3.8, loss: 0.025, height: 0.02 };

/// One sheet of insulation.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Ply {
    /// The number of its glass cloth, such as `7628`, or `core`.
    pub kind: &'static str,
    /// In millimetres, once the board is pressed.
    pub height: f64,
    pub permittivity: f64,
    pub loss: f64,
}

/// A way to build a board that a maker offers. Lengths are in millimetres.
#[derive(Clone, PartialEq, Debug)]
pub struct Build {
    pub maker: &'static str,
    /// What the maker calls it.
    pub name: &'static str,
    /// It is what the maker builds if nobody asks for anything else.
    pub is_usual: bool,
    /// Of the whole board, as it is ordered.
    pub thickness: f64,
    /// The copper of the outer and of the inner layers.
    pub copper: [f64; 2],
    /// What lies behind each copper layer but the last.
    pub between: Vec<Vec<Ply>>,
}

impl Build {
    /// All that are known.
    pub fn all() -> Vec<Build> {
        let lines = || LIST.lines().filter(|l| !l.starts_with('#')).map(fields);
        let is_material = |f: &[&str]| f.first() == Some(&"material");
        let materials: Vec<Vec<&str>> = lines().filter(|f| is_material(f)).collect();
        lines().filter(|f| !is_material(f)).filter_map(|f| read(&f, &materials)).collect()
    }

    /// Those with so many copper layers that come nearest to a thickness.
    pub fn with(layers: usize, thickness: f64) -> Vec<Build> {
        let mut found = Build::all();
        found.retain(|b| b.layers() == layers);
        let off = |b: &Build| (b.thickness - thickness).abs();
        let least = found.iter().map(off).fold(f64::INFINITY, f64::min);
        found.retain(|b| off(b) < least + 1e-6);
        found
    }

    pub fn layers(&self) -> usize {
        self.between.len() + 1
    }

    /// The copper of a layer, counted from the front.
    pub fn copper_of(&self, layer: usize) -> f64 {
        self.copper[usize::from(layer > 0 && layer < self.between.len())]
    }

    /// Between the surfaces of two layers that face each other.
    pub fn distance(&self, a: usize, b: usize) -> f64 {
        let (a, b) = (a.min(b), a.max(b));
        let insulation: f64 = self.between[a..b].iter().flatten().map(|p| p.height).sum();
        insulation + (a + 1..b).map(|i| self.copper_of(i)).sum::<f64>()
    }

    /// For working out lines on it. `layers` are the copper layers of the board.
    pub fn stack(&self, layers: &[Layer]) -> Stack {
        let sheet = |p: &Ply| Sheet { permittivity: p.permittivity, loss: p.loss, height: p.height };
        let copper = layers.iter().enumerate();
        Stack {
            copper: copper.map(|(i, &layer)| Copper { layer, thickness: self.copper_of(i) }).collect(),
            between: self
                .between
                .iter()
                .map(|plies| Insulation {
                    sheets: plies.iter().map(sheet).collect(),
                    flows: is_soft(plies),
                })
                .collect(),
            masks: [Some(MASK); 2],
            known: Known::Described,
        }
    }
}

/// Whether what touches the copper was soft when the board was pressed.
pub(crate) fn is_soft(plies: &[Ply]) -> bool {
    plies.first().is_some_and(|p| p.kind.starts_with(|c: char| c.is_ascii_digit()))
}

fn fields(line: &'static str) -> Vec<&'static str> {
    line.split('|').map(str::trim).collect()
}

fn read(fields: &[&'static str], materials: &[Vec<&'static str>]) -> Option<Build> {
    let &[maker, usual, name, thickness, copper, between] = fields else { return None };
    let ply = |text: &'static str| {
        let (kind, height) = text.trim().split_once(' ')?;
        let of_it = |m: &&Vec<&str>| m.get(1) == Some(&maker) && m.get(2) == Some(&kind);
        let material = materials.iter().find(of_it)?;
        Some(Ply {
            kind,
            height: height.parse().ok()?,
            permittivity: material.get(3)?.parse().ok()?,
            loss: material.get(4)?.parse().ok()?,
        })
    };
    let (outside, inside) = copper.split_once(' ')?;
    Some(Build {
        maker,
        name,
        is_usual: usual == "*",
        thickness: thickness.parse().ok()?,
        copper: [outside.parse().ok()?, inside.parse().ok()?],
        between: between.split('/').map(|gap| gap.split('+').map(ply).collect()).collect::<Option<_>>()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_line_of_the_list_is_read() {
        let lines = LIST.lines().filter(|l| !l.starts_with('#') && !l.starts_with("material"));
        let all = Build::all();
        assert_eq!(all.len(), lines.count());
        for b in &all {
            // The mask comes on top of it.
            let copper: f64 = (0..b.layers()).map(|i| b.copper_of(i)).sum();
            let height = b.between.iter().flatten().map(|p| p.height).sum::<f64>() + copper;
            assert!((height - b.thickness).abs() <= (0.11 * b.thickness).max(0.06), "{} {height}", b.name);
            let mirrored = b.between.iter().zip(b.between.iter().rev());
            let height = |g: &[Ply]| g.iter().map(|p| p.height).sum::<f64>();
            assert!(mirrored.clone().all(|(a, z)| (height(a) - height(z)).abs() < 0.003), "{}", b.name);
        }
        for layers in (2..=18).step_by(2) {
            assert!(all.iter().any(|b| b.layers() == layers && b.is_usual), "{layers}");
        }
    }
}
