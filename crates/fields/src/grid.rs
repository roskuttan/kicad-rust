//! Where the lines of the grid lie. Fine where the copper is, and wider step by step into the air.

/// The lines along one direction, in millimetres.
#[derive(Clone, PartialEq, Debug)]
pub struct Axis(pub Vec<f64>);

/// Fine steps are wanted between two places.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Fine {
    pub from: f64,
    pub to: f64,
    pub step: f64,
}

/// Each step is at most this much wider than the one before it.
const GROWTH: f64 = 1.3;
/// Wanted lines nearer to each other than this part of a step become one.
const TOO_NEAR: f64 = 0.35;

impl Axis {
    /// Lines from `from` to `to`, through each of the `lines` that it goes. Steps are no wider than
    /// `widest`, and as `fine` wants them where it says so.
    pub fn new(from: f64, to: f64, widest: f64, fine: &[Fine], lines: &[f64]) -> Axis {
        let slope = GROWTH.ln();
        let step = |x: f64| {
            let near = |f: &Fine| f.step + slope * (f.from - x).max(x - f.to).max(0.0);
            fine.iter().map(near).fold(widest, f64::min)
        };
        let mut fixed: Vec<f64> = lines.iter().copied().filter(|&l| l > from && l < to).collect();
        fixed.sort_by(f64::total_cmp);
        let mut stops = vec![from];
        for l in fixed {
            let last = stops[stops.len() - 1];
            if l - last >= TOO_NEAR * step(l) {
                stops.push(l);
            }
        }
        while stops.len() > 1 && to - stops[stops.len() - 1] < TOO_NEAR * step(to) {
            stops.pop();
        }
        stops.push(to);
        let mut out = vec![from];
        for s in stops.windows(2) {
            // As many steps as fit, each as wide as is wanted there.
            const SAMPLES: usize = 400;
            let width = (s[1] - s[0]) / SAMPLES as f64;
            let each = (0..SAMPLES).map(|i| width / step(s[0] + (i as f64 + 0.5) * width));
            let sums: Vec<f64> = each.scan(0.0, |sum, v| { *sum += v; Some(*sum) }).collect();
            let all = sums[SAMPLES - 1];
            let count = (all - 0.05).ceil().max(1.0) as usize;
            for i in 1..count {
                let wanted = all * i as f64 / count as f64;
                let at = sums.partition_point(|&v| v < wanted);
                let before = if at == 0 { 0.0 } else { sums[at - 1] };
                let part = (wanted - before) / (sums[at] - before);
                out.push(s[0] + (at as f64 + part) * width);
            }
            out.push(s[1]);
        }
        Axis(out)
    }

    /// Between which lines a place lies: the number of the one before it.
    pub fn find(&self, at: f64) -> usize {
        self.0.partition_point(|&l| l <= at).clamp(1, self.0.len() - 1) - 1
    }

    /// The line next to a place.
    pub fn nearest(&self, at: f64) -> usize {
        let i = self.find(at);
        if at - self.0[i] > self.0[i + 1] - at { i + 1 } else { i }
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// From each line to the next one, in metres. The last has none, and gets that of the one before.
    pub(crate) fn steps(&self) -> Vec<f64> {
        let mut out: Vec<f64> = self.0.windows(2).map(|w| (w[1] - w[0]) * 1e-3).collect();
        out.push(out[out.len() - 1]);
        out
    }

    /// Between the middles of the steps on both sides of each line, in metres. Half a step at the ends.
    pub(crate) fn spans(&self) -> Vec<f64> {
        let steps = self.steps();
        let last = self.len() - 1;
        let half = |i: usize| if i == last { 0.0 } else { steps[i] / 2.0 };
        (0..self.len()).map(|i| half(i) + if i > 0 { steps[i - 1] / 2.0 } else { 0.0 }).collect()
    }
}
