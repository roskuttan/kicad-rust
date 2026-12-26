//! Parts that get rid of heat: those with a metal tab on the board (TO-252, SOT-223, SOT-89), and
//! those that stand upright on their leads (TO-220, TO-247, and the small TO-92).

use crate::mesh::{Mesh, Outline, P2, P3, edge};
use crate::{COPPER, LASER, MOULD, TIN, lead_side, moulded, print};

/// Leads at the left and a wide tab at the right.
#[derive(Clone, PartialEq, Debug)]
pub struct Tab {
    /// Away from the leads, and along them.
    pub body: [f32; 2],
    /// From the tips of the leads to the end of the tab.
    pub span: f32,
    /// How far the tab stands out of the body.
    pub out: f32,
    pub height: f32,
    pub standoff: f32,
    /// Width, what lies on the board, thickness.
    pub lead: [f32; 3],
    pub pitch: f32,
    pub rows: u32,
    /// Leads that are cut short, counted from 1.
    pub cut: Vec<u32>,
    /// What of the tab lies on the board: away from the leads, and along them.
    pub tab: [f32; 2],
}

/// What an upright part looks like.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Back {
    /// A metal tab with a hole stands out at the top: TO-220.
    Tab,
    /// Plastic all around, also the part with the hole: TO-220FP.
    Plastic,
    /// Plastic up to the top, with metal at the back: TO-247, TO-3P.
    Plate,
    /// Half round and small: TO-92.
    Round,
}

/// A row of leads under an upright body. The first lead is the origin.
#[derive(Clone, PartialEq, Debug)]
pub struct Upright {
    pub back: Back,
    /// Along the leads, and from the front to the back.
    pub body: [f32; 2],
    /// From the board to the top.
    pub height: f32,
    /// Width and thickness.
    pub lead: [f32; 2],
    pub pitch: f32,
    pub rows: u32,
    /// From the middle of the leads to the back.
    pub behind: f32,
}

impl Tab {
    /// The end of the tab, from the middle of the body.
    fn end(&self) -> f32 {
        self.body[0] / 2.0 + self.out
    }

    /// The tab is bent down to the board like a lead.
    fn is_bent(&self) -> bool {
        self.tab[0] < 0.9 * self.out
    }

    fn along(&self, i: u32) -> f32 {
        ((self.rows as f32 - 1.0) / 2.0 - i as f32) * self.pitch
    }

    pub(crate) fn check(&self) -> Result<(), &'static str> {
        let front = self.span - self.end() - self.body[0] / 2.0;
        match () {
            _ if self.body.iter().any(|b| *b < 0.5) => Err("the body is too small"),
            _ if front <= 0.0 => Err("leads end inside the body"),
            _ if self.lead[1] <= 0.0 || self.lead[0] <= 0.0 => Err("leads are too thin"),
            _ if self.height < self.standoff + 1.5 * self.lead[2] => Err("the height is too small"),
            _ if !(1..=40).contains(&self.rows) => Err("the number of pins is wrong"),
            _ if (self.rows - 1) as f32 * self.pitch > self.body[1] => {
                Err("the pins do not fit along the body")
            }
            _ => Ok(()),
        }
    }

    /// Middles and halves of what lies on the board, and how high solder climbs there.
    pub(crate) fn contacts(&self) -> Vec<([P2; 2], f32)> {
        let [wide, long, thick] = self.lead;
        let tip = self.end() - self.span;
        let leads = (0..self.rows)
            .filter(|i| !self.cut.contains(&(i + 1)))
            .map(|i| ([[tip + long / 2.0, self.along(i)], [long / 2.0, wide / 2.0]], 0.7 * thick));
        // Solder climbs at the part of the tab that one sees.
        let (end, half) = (self.end(), self.body[0] / 2.0);
        let start = if self.neck().is_some() { half } else { end - self.tab[0] };
        let tab = [[(start + end) / 2.0, 0.0], [(end - start) / 2.0, self.tab[1] / 2.0]];
        leads.chain([(tab, 0.7 * thick)]).collect()
    }

    /// Below the body a wide tab is narrower, or one would see it beside the sloping sides.
    fn neck(&self) -> Option<f32> {
        let inner = 0.39 * self.body[1];
        (!self.is_bent() && self.tab[1] / 2.0 > inner).then_some(inner)
    }

    pub(crate) fn build(&self, m: &mut Mesh, marking: &[&str]) {
        let [wide, long, thick] = self.lead;
        let is_bent = self.is_bent();
        // In low parts the leads leave the body at its bottom, as in SOT-89.
        let is_low = !is_bent && self.height < 1.8;
        let low = if is_bent { self.standoff } else { self.standoff.max(0.02) };
        let seam = match () {
            _ if is_bent => low + 0.5 * (self.height - low),
            _ if is_low => thick + 0.02,
            _ => (0.42 * self.height).max(1.6 * thick),
        };
        let top = moulded(m, self.body, low, self.height, seam, false, 0.0);
        let half = self.body[0] / 2.0;
        let tip = half - self.end() + self.span - half;
        let from = half - 0.05;
        let shape = match is_low {
            true => vec![[from, 0.0], [tip, 0.0], [tip, thick], [from, thick]],
            false => lead_side(from, seam, tip, long, thick),
        };
        let side = Outline::polygon(&shape);
        for i in 0..self.rows {
            let y = self.along(i);
            // A half turn puts them at the left.
            let put = |[a, b, c]: P3| [-a, y - b, c];
            if self.cut.contains(&(i + 1)) {
                let z = if is_low { thick / 2.0 } else { seam };
                let end = half + 0.6 * thick;
                let stub = [[from, z - thick / 2.0], [end, z - thick / 2.0]];
                let stub = [stub[0], stub[1], [end, z + thick / 2.0], [from, z + thick / 2.0]];
                m.strip(&Outline::polygon(&stub), wide, 0.1 * thick, TIN, put);
                cut_end(m, [wide, thick], |[a, b, c]| put([end + 0.002 + c, a, z + b]));
                continue;
            }
            m.strip(&side, wide, 0.12 * thick, TIN, put);
            cut_end(m, [wide, thick], |[a, b, c]| put([tip + 0.002 + c, a, thick / 2.0 + b]));
        }
        let end = self.end();
        if is_bent {
            let side = Outline::polygon(&lead_side(from, seam, end, self.tab[0], thick));
            m.strip(&side, self.tab[1], 0.12 * thick, TIN, |p| p);
            let size = [self.tab[1], thick];
            cut_end(m, size, |[a, b, c]| [end + 0.002 + c, a, thick / 2.0 + b]);
        } else {
            let (x, y) = (end - self.tab[0], self.tab[1] / 2.0);
            // Its outer corners are cut off.
            let k = (0.3 * self.out).min(0.2 * y);
            let corners =
                [[x, -y], [end - k, -y], [end, k - y], [end, y - k], [end - k, y], [x, y]];
            let round = 0.06 * thick;
            let steps =
                [edge(round, 0.0), edge(0.0, round), edge(0.0, thick - round), edge(round, thick)];
            if let Some(inner) = self.neck() {
                let neck = [[x, -inner], [half, -inner], [half, inner], [x, inner]];
                m.block(&Outline::polygon(&neck), &steps, TIN);
            }
            let from = if self.neck().is_some() { half - 0.15 } else { x };
            let corners = corners.map(|[a, b]| [a.max(from), b]);
            m.block(&Outline::polygon(&corners), &steps, TIN);
        }
        // One reads it with the leads below.
        let room = [0.40 * top[1], 0.36 * top[0]];
        let mut text = Mesh::default();
        print(&mut text, marking, [-room[0], -room[1]], room, self.height, LASER);
        m.add(text, |[a, b, c]| [b, -a, c]);
    }
}

/// Where a lead was cut off, one sees the copper.
fn cut_end(m: &mut Mesh, [wide, thick]: [f32; 2], place: impl Fn(P3) -> P3) {
    let mut end = Mesh::default();
    let half = [wide / 2.0 - 0.1 * thick, 0.38 * thick];
    end.face(&Outline::rounded([0.0; 2], half, 0.0), 0.0, &[], 0.0, true, COPPER);
    m.add(end, place);
}

/// How far leads reach below the board.
const BELOW: f32 = 3.2;

impl Upright {
    pub(crate) fn check(&self) -> Result<(), &'static str> {
        match () {
            _ if self.body.iter().any(|b| *b < 1.0) => Err("the body is too small"),
            _ if self.height < 0.8 * self.body[0] => Err("it is not as high as such parts are"),
            _ if self.lead.iter().any(|l| *l < 0.1) => Err("leads are too thin"),
            _ if !(1..=40).contains(&self.rows) => Err("the number of pins is wrong"),
            _ if (self.rows - 1) as f32 * self.pitch > self.body[0] => {
                Err("the pins do not fit along the body")
            }
            _ if self.behind >= self.body[1] => Err("the leads are in front of the body"),
            _ => Ok(()),
        }
    }

    /// Built lying on its back: across, up from the board, and from the back to the front.
    pub(crate) fn build(&self, m: &mut Mesh, marking: &[&str]) {
        let [wide, deep] = self.body;
        let mut own = Mesh::default();
        // How long the body is without its leads.
        let long = match self.back {
            Back::Tab => 1.54 * wide,
            Back::Plastic => 1.56 * wide,
            Back::Plate => 1.31 * wide,
            Back::Round => 0.98 * wide,
        };
        let low = (self.height - long).max(0.12 * self.height);
        self.leads(&mut own, low);
        match self.back {
            Back::Tab => self.with_tab(&mut own, low, marking),
            Back::Plastic => self.in_plastic(&mut own, low, marking),
            Back::Plate => self.with_plate(&mut own, low, marking),
            Back::Round => {}
        }
        let middle = (self.rows as f32 - 1.0) / 2.0 * self.pitch;
        let stand = |[a, b, c]: P3| [middle + a, self.behind - c, b];
        m.add(own, stand);
        if self.back == Back::Round {
            self.half_round(m, middle, low);
            let mut text = Mesh::default();
            let (l, h) = ([-0.38 * wide, low + 0.14 * long], [0.38 * wide, low + 0.80 * long]);
            print(&mut text, marking, l, h, deep, LASER);
            m.add(text, stand);
        }
    }

    fn leads(&self, m: &mut Mesh, low: f32) {
        let [wide, thick] = self.lead;
        // They are wider near the body, which keeps them at this height.
        let shoulder = match self.back {
            Back::Round => wide,
            _ => (1.55 * wide).min(0.62 * self.pitch).max(wide),
        };
        let knee = if self.back == Back::Round { 0.0 } else { (0.55 * low).max(0.4) };
        for i in 0..self.rows {
            let x = (i as f32 - (self.rows as f32 - 1.0) / 2.0) * self.pitch;
            let (n, w) = (wide / 2.0, shoulder / 2.0);
            let point = 0.3 * wide;
            let mut line: Vec<P2> = vec![[x - n + point, -BELOW], [x + n - point, -BELOW]];
            line.push([x + n, point - BELOW]);
            if w > n {
                line.extend([[x + n, knee - (w - n)], [x + w, knee]]);
            }
            line.extend([[x + w, low + 0.3], [x - w, low + 0.3]]);
            if w > n {
                line.extend([[x - w, knee], [x - n, knee - (w - n)]]);
            }
            line.push([x - n, point - BELOW]);
            let (back, front) = (self.behind - thick / 2.0, self.behind + thick / 2.0);
            let round = 0.1 * thick;
            let steps = [
                edge(round, back),
                edge(0.0, back + round),
                edge(0.0, front - round),
                edge(round, front),
            ];
            m.block(&Outline::polygon(&line), &steps, TIN);
        }
    }

    /// A plate with a hole, from one depth to another.
    fn plate(
        m: &mut Mesh,
        shape: &Outline,
        hole: (P2, f32),
        from: f32,
        to: f32,
        what: crate::Material,
    ) {
        let round = (0.06 * (to - from)).min(0.15);
        let steps =
            [edge(round, from), edge(0.0, from + round), edge(0.0, to - round), edge(round, to)];
        let ring = Outline::circle(hole.0, hole.1, 40);
        m.wall(shape, &steps, what);
        m.face(shape, round, &[&ring], from, false, what);
        m.face(shape, round, &[&ring], to, true, what);
        let mut inner = Mesh::default();
        inner.wall(&ring, &[edge(0.0, from), edge(0.0, to)], what);
        m.inside_out(inner);
    }

    fn moulded_block(m: &mut Mesh, at: P2, half: P2, from: f32, to: f32) {
        let lean = 0.06 * (to - from);
        let round = 0.15;
        let steps = [edge(0.0, from), edge(lean, to - round), edge(lean + round, to)];
        m.block(&Outline::rounded(at, half, 0.2), &steps, MOULD);
    }

    fn with_tab(&self, m: &mut Mesh, low: f32, marking: &[&str]) {
        let [wide, deep] = self.body;
        let (half, plastic) = (wide / 2.0, low + 0.9 * wide);
        let thick = (0.29 * deep).min(1.4);
        let hole = ([0.0, self.height - 0.275 * wide], 0.182 * wide);
        // The corners at the top are cut off a little.
        let (k, l) = (0.05 * wide, low + 0.06 * wide);
        let shape = [
            [-half, l],
            [half, l],
            [half, self.height - k],
            [half - k, self.height],
            [k - half, self.height],
            [-half, self.height - k],
        ];
        Upright::plate(m, &Outline::polygon(&shape), hole, 0.0, thick, TIN);
        let at = [0.0, (low + plastic) / 2.0];
        Upright::moulded_block(m, at, [half - 0.02, (plastic - low) / 2.0], 0.35 * thick, deep);
        let room = ([-0.40 * wide, low + 0.12 * wide], [0.40 * wide, plastic - 0.12 * wide]);
        print(m, marking, room.0, room.1, deep, LASER);
    }

    fn in_plastic(&self, m: &mut Mesh, low: f32, marking: &[&str]) {
        let [wide, deep] = self.body;
        let (half, plastic) = (wide / 2.0, low + 0.98 * wide);
        let hole = ([0.0, self.height - 0.32 * wide], 0.158 * wide);
        let middle = [0.0, (low + self.height) / 2.0];
        let shape = Outline::rounded(middle, [half, (self.height - low) / 2.0], 0.3);
        Upright::plate(m, &shape, hole, 0.0, 0.58 * deep, MOULD);
        let at = [0.0, (low + plastic) / 2.0];
        Upright::moulded_block(
            m,
            at,
            [half - 0.02, (plastic - low) / 2.0 - 0.01],
            0.3 * deep,
            deep,
        );
        let room = ([-0.40 * wide, low + 0.14 * wide], [0.40 * wide, plastic - 0.14 * wide]);
        print(m, marking, room.0, room.1, deep, LASER);
    }

    fn with_plate(&self, m: &mut Mesh, low: f32, marking: &[&str]) {
        let [wide, deep] = self.body;
        let (half, high) = (wide / 2.0, self.height);
        let hole = ([0.0, high - 0.38 * wide], 0.112 * wide);
        // Round notches at both sides, where a clamp can hold it.
        let (r, y) = (0.15 * wide, hole.0[1]);
        let arc = |sign: f32| {
            (0..=12).map(move |i| {
                let (sin, cos) = (i as f32 / 12.0 * std::f32::consts::PI).sin_cos();
                [sign * (half - 0.55 * r * sin), y - sign * r * cos]
            })
        };
        let mut line: Vec<P2> = vec![[-half, low], [half, low]];
        line.extend(arc(1.0));
        line.extend([[half, high], [-half, high]]);
        line.extend(arc(-1.0));
        Upright::plate(m, &Outline::polygon(&line), hole, 0.15, deep, MOULD);
        // The metal at the back, which has the hole too.
        let (a, b) = (low + 0.12 * wide, high - 0.08 * wide);
        let back = Outline::rounded([0.0, (a + b) / 2.0], [0.42 * wide, (b - a) / 2.0], 0.4);
        Upright::plate(m, &back, (hole.0, hole.1 + 0.05), 0.0, 0.3, TIN);
        let room = ([-0.40 * wide, low + 0.12 * wide], [0.40 * wide, y - 0.24 * wide]);
        print(m, marking, room.0, room.1, deep, LASER);
    }

    fn half_round(&self, m: &mut Mesh, middle: f32, low: f32) {
        let [wide, deep] = self.body;
        let (radius, front) = (wide / 2.0, self.behind - deep);
        // The round side ends at the back, the flat one is the front.
        let y = self.behind - radius;
        let start = ((front - y) / radius).clamp(-0.98, 0.98).asin();
        let turn = std::f32::consts::PI - 2.0 * start;
        let line: Vec<P2> = (0..=36)
            .map(|i| start + turn * i as f32 / 36.0)
            .map(|a| [middle + radius * a.cos(), y + radius * a.sin()])
            .collect();
        let round = 0.12;
        let steps = [
            edge(round, low),
            edge(0.0, low + round),
            edge(0.0, self.height - round),
            edge(round, self.height),
        ];
        m.block(&Outline::polygon(&line), &steps, MOULD);
    }
}
