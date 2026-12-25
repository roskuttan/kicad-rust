//! Shapes as KiCad keeps them in a board file: an item that names the tracks of the shape, and the
//! way that the track had before. KiCad can change such a shape later.

use super::{Corners, Near, Pattern, Shaped, Tuning};
use ecad_board::{Board, Edit, EditError, Layer, NetId, Track};
use ecad_edit::values::{point, quoted, yes};
use ecad_edit::{id, new_id};
use ecad_geom::{Nm, Pt, format_mm, parse_mm};
use ecad_poly::Segment;
use ecad_sexpr::{Doc, NodeId};
use std::collections::HashMap;
use std::fmt::Write;

/// What a shape is for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Purpose {
    /// The length of one track.
    Track,
    /// The length of both lines of a pair.
    Pair,
    /// To make the lines of a pair equally long.
    Skew,
}

impl Purpose {
    fn name(self) -> &'static str {
        match self {
            Purpose::Track => "single",
            Purpose::Pair => "diff_pair",
            Purpose::Skew => "diff_pair_skew",
        }
    }
}

/// How long a track is that may have any length, as KiCad writes it.
const ANY: i64 = 1_000_000_000_000;
/// The version of board files where shapes came in.
const FIRST_WITH_SHAPES: u32 = 20231007;

/// A shape on the board.
#[derive(Clone, PartialEq, Debug)]
pub struct SavedShape {
    pub node: NodeId,
    pub purpose: Purpose,
    pub layer: Layer,
    pub width: Nm,
    /// The way that each of its lines had before.
    pub bases: Vec<Vec<Pt>>,
    /// The tracks of the shape, by their places on the board.
    pub tracks: Vec<usize>,
    pub tuning: Tuning,
}

fn text(doc: &Doc, node: NodeId, name: &str) -> Option<String> {
    Some(doc.text(doc.arg(doc.find(node, name)?, 0)?).into_owned())
}

impl SavedShape {
    pub fn all(board: &Board) -> Vec<SavedShape> {
        let doc = &board.doc;
        let by_id = |(i, t): (usize, &Track)| Some((id(doc, t.node)?.to_ascii_lowercase(), i));
        let tracks: HashMap<String, usize> =
            board.tracks.iter().enumerate().filter_map(by_id).collect();
        let made = board.others.iter().filter(|o| o.0 == "generated").map(|o| o.1);
        let shapes = made.filter(|&n| text(doc, n, "type").is_some_and(|t| t == "tuning_pattern"));
        shapes.filter_map(|n| SavedShape::read(board, n, &tracks)).collect()
    }

    fn read(board: &Board, node: NodeId, by_id: &HashMap<String, usize>) -> Option<SavedShape> {
        let doc = &board.doc;
        let purpose = match text(doc, node, "tuning_mode")?.as_str() {
            "diff_pair" => Purpose::Pair,
            "diff_pair_skew" => Purpose::Skew,
            _ => Purpose::Track,
        };
        let members = doc.args(doc.find(node, "members")?);
        let members = members.filter_map(|m| by_id.get(&doc.text(m).to_ascii_lowercase()));
        let mut tracks: Vec<usize> = members.copied().collect();
        // KiCad sometimes leaves tracks out that are in the middle of the shape.
        let ends = lone_ends(tracks.iter().map(|&i| &board.tracks[i]));
        if ends.len() > 2 * usize::from(purpose == Purpose::Pair) + 2 {
            ends.iter().for_each(|&end| bridge(board, end, &ends, &mut tracks));
        }
        let first = &board.tracks[*tracks.first()?];
        let base = |name: &str| -> Option<Vec<Pt>> {
            let points = doc.find(doc.find(node, name)?, "pts")?;
            Some(doc.args(points).map(|p| point(doc, p)).collect())
        };
        let mut bases = vec![base("base_line")?];
        if purpose == Purpose::Pair {
            bases.extend(base("base_line_coupled"));
        }
        let length = |name: &str| parse_mm(&text(doc, node, name)?);
        let percent = text(doc, node, "corner_radius_percent").and_then(|t| t.parse().ok());
        let tuning = Tuning {
            span: None,
            pattern: match text(doc, node, "shape").as_deref() {
                Some("trombone") => Pattern::Trombone,
                Some("sawtooth") => Pattern::Sawtooth,
                _ => Pattern::Accordion,
            },
            space: length("min_spacing"),
            height: length("max_amplitude"),
            least: length("min_amplitude").unwrap_or(0),
            corners: if yes(doc, node, "rounded") { Corners::Round } else { Corners::Chamfered },
            roundness: percent.unwrap_or(80.0) / 100.0,
            side: None,
            near: Near::default(),
        };
        let (layer, width) = (first.layer, first.width);
        Some(SavedShape { node, purpose, layer, width, bases, tracks, tuning })
    }

    /// The net and the way that each of its lines had before. None if someone changed the tracks
    /// since, so that they no longer lead from one end of that way to the other.
    pub fn lines(&self, board: &Board) -> Option<Vec<(NetId, Vec<Pt>)>> {
        let tracks: Vec<&Track> = self.tracks.iter().map(|&i| &board.tracks[i]).collect();
        let ends = lone_ends(tracks.iter().copied());
        const NEAR: Nm = 1000;
        let line = |base: &Vec<Pt>| {
            let sides: Vec<Segment> =
                base.windows(2).map(|w| Segment { a: w[0], b: w[1] }).collect();
            // Where an end is along the base. The tracks may go on after it, or stop before.
            let place = |(net, end): (NetId, Pt)| {
                if let Some(i) = sides.iter().position(|s| s.distance_to(end) < NEAR) {
                    return Some((i, sides[i].a.distance(end)));
                }
                let joins = |p: Pt| {
                    let mut own = tracks.iter().filter(|t| t.net == net);
                    own.any(|t| {
                        let line = Segment { a: t.start, b: t.end };
                        line.distance_to(p) < NEAR && line.distance_to(end) < NEAR
                    })
                };
                match (joins(*base.first()?), joins(*base.last()?)) {
                    (true, _) => Some((0, -1.0)),
                    (_, true) => Some((sides.len(), 0.0)),
                    _ => None,
                }
            };
            let nets: Vec<NetId> = ends.iter().map(|e| e.0).collect();
            nets.into_iter().find_map(|net| {
                let own: Vec<_> = ends.iter().copied().filter(|e| e.0 == net).collect();
                let [a, b] = own[..] else { return None };
                let (mut from, mut to) = ((place(a)?, a.1), (place(b)?, b.1));
                if from.0 > to.0 {
                    std::mem::swap(&mut from, &mut to);
                }
                let mut way = vec![from.1];
                let is_within = |&i: &usize| (i, 0.0) > from.0 && (i, 0.0) < to.0;
                way.extend((0..base.len()).filter(is_within).map(|i| base[i]));
                if to.0 == (sides.len(), 0.0) {
                    way.push(base[sides.len()]);
                }
                way.push(to.1);
                way.dedup();
                (way.len() > 1).then_some((net, way))
            })
        };
        self.bases.iter().map(line).collect()
    }

    /// Takes the shape off the board, so that the track goes straight on as it did before. Gives
    /// the new tracks. Nothing happens if the shape was changed since.
    pub fn take_off(&self, e: &mut Edit) -> Result<Vec<NodeId>, EditError> {
        let board = e.board();
        let Some(lines) = self.lines(board) else { return Ok(Vec::new()) };
        let name = |n: NetId| board.nets[n.0 as usize].to_string();
        let lines: Vec<_> = lines.into_iter().map(|(net, way)| (name(net), way)).collect();
        let mut gone: Vec<NodeId> = self.tracks.iter().map(|&i| board.tracks[i].node).collect();
        gone.push(self.node);
        let mut new = Vec::new();
        for (net, way) in &lines {
            for ends in way.windows(2) {
                let at = |p: Pt| format!("{} {}", format_mm(p.x), format_mm(p.y));
                let node = e.add(&format!(
                    "(segment (start {}) (end {}) (width {}) (layer {}))",
                    at(ends[0]),
                    at(ends[1]),
                    format_mm(self.width),
                    quoted(&e.layer_name(self.layer))
                ))?;
                e.set_net(node, net)?;
                new.push(node);
            }
        }
        e.delete(&gone)?;
        Ok(new)
    }
}

/// Where only one of these tracks ends.
fn lone_ends<'a>(tracks: impl Iterator<Item = &'a Track>) -> Vec<(NetId, Pt)> {
    let mut ends: HashMap<(NetId, Pt), usize> = HashMap::new();
    for t in tracks {
        *ends.entry((t.net, t.start)).or_default() += 1;
        *ends.entry((t.net, t.end)).or_default() += 1;
    }
    ends.into_iter().filter(|e| e.1 == 1).map(|e| e.0).collect()
}

/// Adds the few tracks that lead from one end to another one.
fn bridge(board: &Board, (net, from): (NetId, Pt), ends: &[(NetId, Pt)], tracks: &mut Vec<usize>) {
    let (mut at, mut way) = (from, Vec::new());
    for _ in 0..4 {
        let own = board.tracks.iter().enumerate();
        let mut next = own.filter(|(i, t)| {
            t.net == net
                && (t.start == at || t.end == at)
                && !tracks.contains(i)
                && !way.contains(i)
        });
        let (Some((i, t)), None) = (next.next(), next.next()) else { return };
        way.push(i);
        at = if t.start == at { t.end } else { t.start };
        if ends.contains(&(net, at)) {
            tracks.extend(way);
            return;
        }
    }
}

/// What a shape was made for, as the file says it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Reason {
    pub purpose: Purpose,
    /// How long the whole connection should be: least, best and most. For [`Purpose::Skew`] how
    /// much longer than the other line.
    pub wanted: [i64; 3],
    /// They are times in attoseconds, not lengths.
    pub is_time: bool,
    pub is_enough: bool,
}

impl Shaped {
    /// Marks the tracks of a shape that is on the board as one that KiCad can change. The changes
    /// of the router have to be on the board already, from an edit before this one.
    pub fn save(
        &self,
        e: &mut Edit,
        tuning: &Tuning,
        reason: &Reason,
    ) -> Result<Option<NodeId>, EditError> {
        let board = e.board();
        // Older boards know no such items.
        if board.version < FIRST_WITH_SHAPES {
            return Ok(None);
        }
        let is_part = |t: &&Track| {
            let has = |points: &Vec<Pt>| points.contains(&t.start) && points.contains(&t.end);
            t.layer == self.layer && self.points.iter().any(has)
        };
        let tracks: Vec<&Track> = board.tracks.iter().filter(is_part).collect();
        let Some(first) = tracks.first() else { return Ok(None) };
        let mut ids = String::new();
        for id in tracks.iter().filter_map(|t| id(&board.doc, t.node)) {
            let _ = write!(ids, " {}", quoted(&id));
        }
        let at = |p: Pt| format!("(xy {} {})", format_mm(p.x), format_mm(p.y));
        let base = |name: &str, points: &Vec<Pt>| {
            let ends = [points.first(), points.last()].map(|p| p.map(|p| at(*p)));
            format!(" ({name} (pts {}))", ends.map(Option::unwrap_or_default).join(" "))
        };
        let yes = |b: bool| if b { "yes" } else { "no" };
        // Nanometres and attoseconds are written the same way.
        let long = |v: i64| format!("{}", v.min(ANY) as f64 / 1e6);
        let first_side = self.points[0].iter().find_map(|&p| {
            let (a, b) = (self.points[0][0], *self.points[0].last()?);
            let side = (b - a).vec().cross((p - a).vec());
            (side.abs() > 1e3 * a.distance(b)).then_some(side < 0.0)
        });
        let mut out = format!(
            "(generated (uuid \"{}\") (type tuning_pattern) (name \"Tuning Pattern\") (layer {})",
            // KiCad reads no board where this is not the first.
            new_id(),
            quoted(&e.layer_name(self.layer))
        );
        out += &base("base_line", &self.points[0]);
        if let Some(points) = self.points.get(1) {
            out += &base("base_line_coupled", points);
        }
        let any = [0, ANY, ANY];
        let (wanted, skew) = match reason.purpose {
            Purpose::Skew => (any, reason.wanted.map(|v| v.min(i64::from(i32::MAX)))),
            _ => (reason.wanted, [-100_000, 0, 100_000]),
        };
        let (length, delay) = if reason.is_time { (any, wanted) } else { (wanted, any) };
        let [length, delay, skew] = [length, delay, skew].map(|v| v.map(long));
        let shape = match self.pattern {
            Pattern::Trombone => " (shape \"trombone\")",
            Pattern::Sawtooth => " (shape \"sawtooth\")",
            _ => "",
        };
        let _ = write!(
            out,
            " (corner_radius_percent {}) (end {}) (initial_side {}) (is_time_domain {}) (last_diff_pair_gap {}) \
             (last_netname {}) (last_status {}) (last_track_width {}) (max_amplitude {}) \
             (min_amplitude {}) (min_spacing {}) (origin {}) (override_custom_rules no) \
             (rounded {}) (single_sided {}){shape} (target_delay {}) \
             (target_delay_max {}) (target_delay_min {}) (target_length {}) (target_length_max {}) \
             (target_length_min {}) (target_skew {}) (target_skew_max {}) (target_skew_min {}) \
             (tuning_mode {}) (members{ids}))",
            (tuning.roundness * 100.0).round(),
            self.points[0].last().map(|p| at(*p)).unwrap_or_default(),
            quoted(if first_side == Some(true) { "left" } else { "right" }),
            yes(reason.is_time),
            format_mm(self.gap.unwrap_or(0)),
            quoted(&board.nets[first.net.0 as usize]),
            quoted(if reason.is_enough { "tuned" } else { "too_short" }),
            format_mm(first.width),
            format_mm(tuning.height.unwrap_or(self.height)),
            format_mm(tuning.least),
            format_mm(self.space),
            self.points[0].first().map(|p| at(*p)).unwrap_or_default(),
            yes(tuning.corners == Corners::Round),
            yes(tuning.side.is_some()),
            delay[1],
            delay[2],
            delay[0],
            length[1],
            length[2],
            length[0],
            skew[1],
            skew[2],
            skew[0],
            quoted(reason.purpose.name()),
        );
        e.add(&out).map(Some)
    }
}
