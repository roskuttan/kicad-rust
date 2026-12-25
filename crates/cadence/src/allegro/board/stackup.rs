//! What the board is made of, from front to back.

use super::Converter;
use crate::allegro::blocks::{Block, Definitions};
use crate::allegro::reader::Version::V180;
use ecad_geom::Nm;
use ecad_import::board::{Layer, StackKind, StackLayer};
use ecad_import::letters::decoded;

/// The number of the older tables, with one for each layer.
const OLD: (u8, u16) = (0x21, 0x518);

/// The code of the newer table, and the words of its items.
const NEW: (u16, usize) = (0x10, 27);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Surface,
    Copper(usize),
    Insulator,
}

struct Row {
    order: u32,
    kind: Kind,
    material: String,
    thickness: Nm,
    epsilon: f64,
    loss: f64,
}

/// A length such as `1.2 MIL`. Without a unit it is in metres.
fn length(text: &str) -> Option<f64> {
    let text = text.trim();
    let end = text.find(|c: char| c.is_ascii_alphabetic() && !matches!(c, 'e' | 'E'));
    let (number, unit) = text.split_at(end.unwrap_or(text.len()));
    let unit = match unit.trim().to_uppercase().as_str() {
        "" => 1e9,
        "MIL" | "MILS" => 25_400.0,
        "MM" => 1e6,
        "UM" | "MICRON" | "MICRONS" => 1e3,
        "INCH" | "IN" => 25_400_000.0,
        "CM" => 1e7,
        _ => return None,
    };
    Some(number.trim().parse::<f64>().ok()? * unit)
}

fn words(data: &[u8]) -> Vec<u32> {
    data.as_chunks::<4>().0.iter().map(|c| u32::from_le_bytes(*c)).collect()
}

impl Converter<'_> {
    fn rows(&self) -> Vec<Row> {
        let mut all = Vec::new();
        for b in &self.file.blocks {
            match b {
                Block::Raw(kind, number, data) if (*kind, *number) == OLD => {
                    all.extend(old_row(data));
                }
                Block::Definitions(_, Definitions::Raw(code, items)) if *code == NEW.0 => {
                    let size = NEW.1 + usize::from(self.file.head.version >= V180);
                    all.extend(items.iter().filter_map(|i| self.new_row(&words(i), size)));
                }
                _ => {}
            }
        }
        all.sort_by_key(|r| r.order);
        all
    }

    fn new_row(&self, w: &[u32], size: usize) -> Option<Row> {
        let w = w.get(..size)?;
        let real = |back: usize| {
            let at = size - back;
            f64::from_bits(u64::from(w[at]) << 32 | u64::from(w[at + 1]))
        };
        let [index, kind, order, _] = w[1].to_le_bytes();
        Some(Row {
            order: order.into(),
            kind: match kind {
                0 => Kind::Surface,
                1 | 3 if index != 0xff => Kind::Copper(index.into()),
                _ => Kind::Insulator,
            },
            material: self.file.string(w[10]).trim().to_owned(),
            thickness: (real(12) * 1e9).round() as Nm,
            epsilon: real(6),
            loss: real(4),
        })
    }

    /// The layers with their thickness. Empty if the file says nothing that makes sense.
    pub fn stackup(&self) -> Vec<StackLayer> {
        let rows: Vec<Row> = self.rows().into_iter().filter(|r| r.kind != Kind::Surface).collect();
        let copper = rows.iter().filter(|r| matches!(r.kind, Kind::Copper(_))).count();
        if copper != self.layers.copper_len() || copper < 2 || copper % 2 != 0 {
            return Vec::new();
        }
        let first = rows.iter().position(|r| matches!(r.kind, Kind::Copper(_))).unwrap_or(0);
        let last = rows.iter().rposition(|r| matches!(r.kind, Kind::Copper(_))).unwrap_or(0);
        let mut out = Vec::new();
        let coat = |r: Option<&Row>, layer: Layer| {
            let r = r.filter(|r| r.thickness > 0);
            StackLayer {
                kind: StackKind::Outer(layer),
                thickness: r.map_or(10_000, |r| r.thickness),
                epsilon: r.map(|r| r.epsilon).filter(|e| *e > 1.0),
                loss: r.map(|r| r.loss).filter(|l| *l > 0.0),
                ..StackLayer::empty()
            }
        };
        out.push(coat(rows[..first].last(), Layer::F_MASK));
        let mut gaps = 0;
        let is_core = |gap: usize| if copper == 2 { true } else { gap % 2 == 1 };
        let mut was_copper = false;
        for r in &rows[first..=last] {
            let kind = match r.kind {
                Kind::Copper(i) => {
                    was_copper = true;
                    self.layers.copper(i).map(StackKind::Copper)
                }
                _ => {
                    if was_copper {
                        gaps += 1;
                    }
                    was_copper = false;
                    let name = r.material.to_uppercase();
                    let core =
                        name.contains("CORE") || (!name.contains("PREG") && is_core(gaps - 1));
                    Some(if core { StackKind::Core } else { StackKind::Prepreg })
                }
            };
            let Some(kind) = kind else { return Vec::new() };
            let is_copper = matches!(kind, StackKind::Copper(_));
            out.push(StackLayer {
                kind,
                thickness: r.thickness,
                material: if is_copper { String::new() } else { r.material.clone() },
                epsilon: Some(r.epsilon).filter(|e| !is_copper && *e > 1.0),
                loss: Some(r.loss).filter(|l| !is_copper && *l > 0.0),
                color: String::new(),
            });
        }
        out.push(coat(rows[last + 1..].first(), Layer::B_MASK));
        // Two sheets of copper need something between them.
        let bare = out.windows(2).any(|w| w.iter().all(|l| matches!(l.kind, StackKind::Copper(_))));
        if bare || out.iter().any(|l| l.thickness < 0) { Vec::new() } else { out }
    }
}

fn old_row(data: &[u8]) -> Option<Row> {
    let text = |at: usize| {
        let raw = data.get(at..at + 20)?;
        let end = raw.iter().position(|b| *b == 0).unwrap_or(raw.len());
        Some(decoded(&raw[..end]).trim().to_owned())
    };
    let kind = text(108)?;
    let order = u32::from_le_bytes(*data.get(4..)?.first_chunk()?);
    let number = |at: usize| text(at).and_then(|t| t.parse().ok()).unwrap_or(0.0);
    Some(Row {
        order,
        kind: match kind.to_uppercase().as_str() {
            "SURFACE" => Kind::Surface,
            "DIELECTRIC" => Kind::Insulator,
            _ if data[0] == 0xfd => Kind::Insulator,
            _ => Kind::Copper(data[0].into()),
        },
        material: text(8)?,
        thickness: length(&text(28)?)?.round() as Nm,
        epsilon: number(88),
        loss: number(128),
    })
}
