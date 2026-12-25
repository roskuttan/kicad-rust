//! Finds the segments near a box. The order they come in follows KiCad's index, because the
//! first match sometimes decides the result.

use crate::Segment;

const FANOUT: usize = 16;

#[derive(Clone, Copy)]
struct Bounds {
    min: (i32, i32),
    max: (i32, i32),
}

impl Bounds {
    fn of(s: &Segment) -> Bounds {
        Bounds {
            min: (s.a.x.min(s.b.x), s.a.y.min(s.b.y)),
            max: (s.a.x.max(s.b.x), s.a.y.max(s.b.y)),
        }
    }

    fn join(self, o: Bounds) -> Bounds {
        Bounds {
            min: (self.min.0.min(o.min.0), self.min.1.min(o.min.1)),
            max: (self.max.0.max(o.max.0), self.max.1.max(o.max.1)),
        }
    }

    fn touches(&self, o: &Bounds) -> bool {
        self.min.0 <= o.max.0
            && self.max.0 >= o.min.0
            && self.min.1 <= o.max.1
            && self.max.1 >= o.min.1
    }
}

/// A packed R-tree over the segments, sorted along a Hilbert curve.
pub(crate) struct Index {
    items: Vec<u32>,
    /// Bounds of the items first, then of each group of 16, up to a single level of 16 or less.
    levels: Vec<Vec<Bounds>>,
}

impl Index {
    pub fn new(segments: &[Segment]) -> Index {
        let bounds: Vec<Bounds> = segments.iter().map(Bounds::of).collect();
        let centers =
            || bounds.iter().map(|b| (b.min.0 / 2 + b.max.0 / 2, b.min.1 / 2 + b.max.1 / 2));
        let scale = |pick: fn((i32, i32)) -> i32| {
            let min = centers().map(pick).min().unwrap_or(0) as f64;
            let range = centers().map(pick).max().unwrap_or(0) as f64 - min;
            move |v: (i32, i32)| {
                if range > 0.0 {
                    ((pick(v) as f64 - min) / range * u32::MAX as f64) as u32
                } else {
                    0
                }
            }
        };
        let (x, y) = (scale(|c| c.0), scale(|c| c.1));
        let mut order: Vec<(u64, u32)> = centers().map(|c| hilbert(x(c), y(c))).zip(0..).collect();
        order.sort_unstable();
        let items: Vec<u32> = order.into_iter().map(|(_, i)| i).collect();
        let mut levels = vec![items.iter().map(|&i| bounds[i as usize]).collect::<Vec<_>>()];
        while let Some(below) = levels.last()
            && below.len() > FANOUT
        {
            let groups =
                below.chunks(FANOUT).filter_map(|g| g.iter().copied().reduce(Bounds::join));
            levels.push(groups.collect());
        }
        Index { items, levels }
    }

    /// Calls `f` with the segments whose bounds touch those of `s`, until it finds something.
    pub fn find<T>(&self, s: &Segment, mut f: impl FnMut(usize) -> Option<T>) -> Option<T> {
        self.search(self.levels.len() - 1, 0, &Bounds::of(s), &mut f)
    }

    fn search<T>(
        &self,
        level: usize,
        group: usize,
        near: &Bounds,
        f: &mut impl FnMut(usize) -> Option<T>,
    ) -> Option<T> {
        let first = group * FANOUT;
        let boxes = self.levels[level].iter().skip(first).take(FANOUT);
        for (i, _) in boxes.enumerate().filter(|(_, b)| b.touches(near)) {
            let found = match level {
                0 => f(self.items[first + i] as usize),
                _ => self.search(level - 1, first + i, near, f),
            };
            if found.is_some() {
                return found;
            }
        }
        None
    }
}

/// How far along a Hilbert curve through the whole 32 bit plane a point lies.
fn hilbert(x: u32, y: u32) -> u64 {
    let (mut a, mut b) = (x ^ y, !(x ^ y));
    let (mut c, mut d) = (!(x | y), x & !y);
    let mut next = (
        a | (b >> 1),
        (a >> 1) ^ a,
        ((c >> 1) ^ (b & (d >> 1))) ^ c,
        ((a & (c >> 1)) ^ (d >> 1)) ^ d,
    );
    for shift in [2, 4, 8, 16] {
        (a, b, c, d) = next;
        next.0 = (a & (a >> shift)) ^ (b & (b >> shift));
        next.1 = (a & (b >> shift)) ^ (b & ((a ^ b) >> shift));
        next.2 ^= (a & (c >> shift)) ^ (b & (d >> shift));
        next.3 ^= (b & (c >> shift)) ^ ((a ^ b) & (d >> shift));
    }
    let a = next.2 ^ (next.2 >> 1);
    let b = next.3 ^ (next.3 >> 1);
    let low = x ^ y;
    let high = b | !(low | a);
    (spread(high) << 1) | spread(low)
}

/// Puts a zero bit in front of each bit.
fn spread(v: u32) -> u64 {
    let mut v = v as u64;
    v = (v | (v << 16)) & 0x0000_ffff_0000_ffff;
    v = (v | (v << 8)) & 0x00ff_00ff_00ff_00ff;
    v = (v | (v << 4)) & 0x0f0f_0f0f_0f0f_0f0f;
    v = (v | (v << 2)) & 0x3333_3333_3333_3333;
    (v | (v << 1)) & 0x5555_5555_5555_5555
}
