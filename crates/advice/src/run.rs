//! Tracks put together to paths on one layer.

use crate::mm;
use ecad_board::{Edit, EditError, Layer, Track};
use ecad_geom::{Nm, Pt, format_mm};
use ecad_sexpr::NodeId;
use std::collections::HashMap;

/// A path on one layer, from one end, via or branch to the next.
#[derive(Clone, PartialEq, Debug)]
pub struct Run {
    pub layer: Layer,
    pub points: Vec<Pt>,
    /// Of the longest part.
    pub width: Nm,
    pub tracks: Vec<NodeId>,
    /// In millimetres.
    pub length: f64,
}

/// How far a curve may be off, in nanometres.
const TOLERANCE: f64 = 5000.0;

pub fn points(t: &Track) -> Vec<Pt> {
    match t.arc() {
        Some(arc) => arc.points(TOLERANCE),
        None => vec![t.start, t.end],
    }
}

pub fn length(points: &[Pt]) -> f64 {
    points.windows(2).map(|p| mm(p[0], p[1])).sum()
}

/// Joins tracks of one net where exactly two of them meet.
pub fn runs(tracks: &[Track]) -> Vec<Run> {
    let mut at: HashMap<(Layer, Pt), Vec<usize>> = HashMap::new();
    for (i, t) in tracks.iter().enumerate() {
        at.entry((t.layer, t.start)).or_default().push(i);
        at.entry((t.layer, t.end)).or_default().push(i);
    }
    let mut used = vec![false; tracks.len()];
    let mut out = Vec::new();
    // Ends and branches first, then what is left, which are rings.
    let is_end = |t: &Track, p: Pt| at[&(t.layer, p)].len() != 2;
    let starts = (0..tracks.len())
        .filter(|&i| is_end(&tracks[i], tracks[i].start) || is_end(&tracks[i], tracks[i].end));
    for first in starts.chain(0..tracks.len()).collect::<Vec<_>>() {
        if used[first] {
            continue;
        }
        let layer = tracks[first].layer;
        let mut here = if is_end(&tracks[first], tracks[first].start) {
            tracks[first].start
        } else {
            tracks[first].end
        };
        let mut run = Run { layer, points: vec![here], width: 0, tracks: Vec::new(), length: 0.0 };
        let mut widths: HashMap<Nm, f64> = HashMap::new();
        let mut next = Some(first);
        while let Some(i) = next {
            used[i] = true;
            let t = &tracks[i];
            let mut way = points(t);
            if t.start != here {
                way.reverse();
            }
            let length = length(&way);
            run.points.extend(way.into_iter().skip(1));
            run.tracks.push(t.node);
            run.length += length;
            *widths.entry(t.width).or_default() += length;
            here = if t.start == here { t.end } else { t.start };
            let meet = &at[&(layer, here)];
            next = meet.iter().copied().find(|&j| meet.len() == 2 && !used[j]);
        }
        let widest = widths.into_iter().max_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
        run.width = widest.map_or(0, |w| w.0);
        if run.length > 0.0 {
            out.push(run);
        }
    }
    out
}

/// The part of a path between two places along it, in millimetres.
pub fn part(points: &[Pt], from: f64, to: f64) -> Vec<Pt> {
    let mut out = Vec::new();
    let mut done = 0.0;
    for p in points.windows(2) {
        let length = mm(p[0], p[1]);
        let (start, end) = ((from - done) / length, (to - done) / length);
        if length > 0.0 && end >= 0.0 && start <= 1.0 {
            if out.is_empty() {
                out.push(crate::sheet::between(p[0], p[1], start.max(0.0)));
            }
            out.push(crate::sheet::between(p[0], p[1], end.min(1.0)));
        }
        done += length;
    }
    out
}

/// Adds a straight track to a board.
pub fn lay(
    e: &mut Edit,
    ends: [Pt; 2],
    width: Nm,
    layer: Layer,
    net: &str,
) -> Result<NodeId, EditError> {
    let [start, end] = ends.map(|p| format!("{} {}", format_mm(p.x), format_mm(p.y)));
    let (width, layer) = (format_mm(width), e.layer_name(layer));
    let new = e.add(&format!(
        "(segment (start {start}) (end {end}) (width {width}) (layer {layer:?}))"
    ))?;
    e.set_net(new, net)?;
    Ok(new)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ecad_board::NetId;
    use ecad_geom::pt;

    fn track(a: (i32, i32), b: (i32, i32), width: Nm) -> Track {
        Track {
            node: ecad_sexpr::Doc::parse("(a)").unwrap().root(),
            start: pt(a.0 * 1_000_000, a.1 * 1_000_000),
            end: pt(b.0 * 1_000_000, b.1 * 1_000_000),
            mid: None,
            width,
            layer: Layer::F_CU,
            net: NetId(1),
            locked: false,
            mask_opening: false,
            mask_margin: None,
        }
    }

    #[test]
    fn joins_tracks_up_to_branches() {
        let tracks = [
            track((0, 0), (5, 0), 100),
            track((8, 0), (5, 0), 200),
            track((8, 0), (8, 9), 100),
            track((8, 0), (20, 0), 100),
        ];
        let mut runs = runs(&tracks);
        runs.sort_by(|a, b| a.length.total_cmp(&b.length));
        assert_eq!(runs.iter().map(|r| r.length).collect::<Vec<_>>(), [8.0, 9.0, 12.0]);
        assert_eq!((runs[0].points.len(), runs[0].width), (3, 100));
        let cut = part(&runs[0].points, 4.0, 7.0);
        assert_eq!(cut.len(), 3);
        assert!((length(&cut) - 3.0).abs() < 1e-6);
    }

    #[test]
    fn follows_rings() {
        let tracks =
            [track((0, 0), (5, 0), 100), track((5, 0), (5, 5), 100), track((5, 5), (0, 0), 100)];
        let runs = runs(&tracks);
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].points.len(), 4);
    }
}
