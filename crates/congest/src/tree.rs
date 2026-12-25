//! The shortest tree of straight connections between the pins of a net.

use crate::Pin;

/// The length of a track that only runs straight and diagonally, in micrometres.
#[inline]
pub fn length(dx: i32, dy: i32) -> i32 {
    let (dx, dy) = (dx.abs(), dy.abs());
    let (long, short) = (dx.max(dy), dx.min(dy));
    // 0.4142 is the root of 2, less 1. The small part keeps the product in range.
    long + short / 1024 * 424 + short % 1024 * 424 / 1024
}

/// Room for the work, so that it is not asked for again each time.
#[derive(Clone, Debug, Default)]
pub struct Builder {
    x: Vec<i32>,
    y: Vec<i32>,
    /// How far each pin is from the tree. -1 when it is part of it.
    far: Vec<i32>,
    near: Vec<u32>,
}

impl Builder {
    /// Finds for each pin the one it is connected to on the way to the first pin.
    pub fn build<'a>(&mut self, pins: impl Iterator<Item = &'a Pin>, parents: &mut [u32]) {
        self.x.clear();
        self.y.clear();
        for p in pins {
            self.x.push(p.at.x / 1000);
            self.y.push(p.at.y / 1000);
        }
        let n = self.x.len();
        parents[0] = 0;
        if n == 2 {
            parents[1] = 0;
            return;
        }
        self.far.clear();
        self.far.resize(n, i32::MAX);
        self.near.clear();
        self.near.resize(n, 0);
        let mut last = 0;
        self.far[0] = -1;
        for _ in 1..n {
            let (x, y) = (self.x[last], self.y[last]);
            let places = self.x.iter().zip(&self.y);
            for ((far, near), (&px, &py)) in self.far.iter_mut().zip(&mut self.near).zip(places) {
                let d = length(px - x, py - y);
                let closer = d < *far;
                *far = if closer { d } else { *far };
                *near = if closer { last as u32 } else { *near };
            }
            let (mut best, mut next) = (i32::MAX, 0);
            for (i, &far) in self.far.iter().enumerate() {
                if far >= 0 && far < best {
                    (best, next) = (far, i);
                }
            }
            parents[next] = self.near[next];
            self.far[next] = -1;
            last = next;
        }
    }
}
