//! Rules about the angles between tracks and the length of each piece.

use crate::Kind;
use crate::numbers::angles;
use crate::report::Broken;
use crate::site::{Site, halfway};
use crate::sizes::{broken, is_ignored, source};
use ecad_board::Track;
use ecad_finding::Finding;
use ecad_geom::{Nm, Pt};
use ecad_poly::Segment;
use ecad_rules::{self as rules, Item};
use ecad_shape::{ArcLine, Shape, crossing};

/// Angles between tracks that meet outside of pads.
pub(crate) fn track_angles(site: &Site) -> Vec<Finding<Kind>> {
    if !site.rules.has(rules::Kind::TrackAngle) {
        return Vec::new();
    }
    let contacts = &site.network.contacts;
    let straight = |i: usize| match contacts.items[i].item {
        Item::Track(t) if t.arc().is_none() => Some(t),
        _ => None,
    };
    let tracks: Vec<usize> = (0..contacts.items.len()).filter(|&i| straight(i).is_some()).collect();
    site.each(&tracks, |report, &i| {
        let later = contacts.links[i].iter().map(|&j| j as usize).filter(|&j| j > i);
        for (a, b) in later.filter_map(|j| Some((straight(i)?, straight(j)?))) {
            let line = |t: &Track| Segment { a: t.start, b: t.end };
            let Some(at) = crossing(&line(a), &line(b)).filter(|at| !is_in_pad(site, a, *at)) else { continue };
            let items = [Item::Track(a), Item::Track(b)];
            let limit = site.check.eval(rules::Kind::TrackAngle, items[0], Some(items[1]), Some(a.layer));
            let Some(limit) = limit.filter(|l| !is_ignored(l)) else { continue };
            let actual = angle(a, b, at);
            let is_low = limit.range.min.is_some_and(|m| actual < m as f64);
            let is_high = limit.range.max.is_some_and(|m| actual > m as f64);
            let (name, wanted) = match limit.range {
                rules::Range { max: Some(max), .. } if is_high && !is_low => ("max angle", max),
                rules::Range { min: Some(min), .. } if is_low => ("min angle", min),
                _ => continue,
            };
            let [to_have, is] = angles(wanted as f64, actual);
            let detail = format!("({} {name} {to_have}; actual {is})", limit.title());
            report.add(Kind::TrackAngle, Some(&limit), &detail, at, Some(a.layer), &items);
        }
    })
}

/// In degrees, as seen from the point where they meet.
fn angle(a: &Track, b: &Track, at: Pt) -> f64 {
    let ends = |t: &Track| t.start == at || t.end == at;
    let away = |t: &Track| {
        let along = (t.end - t.start).vec();
        if t.end == at { along.scaled(-1.0) } else { along }
    };
    let (p, q) = (away(a), away(b));
    let all = p.length() * q.length();
    if all == 0.0 {
        return 0.0;
    }
    let angle = ((p.x * q.x + p.y * q.y) / all).clamp(-1.0, 1.0).acos().to_degrees();
    // Where one passes the other, the sharper of both sides counts.
    if ends(a) && ends(b) { angle } else { angle.min(180.0 - angle) }
}

fn is_in_pad(site: &Site, t: &Track, at: Pt) -> bool {
    let point = Shape::Circle { center: at, radius: 0 };
    let sheet = site.sheets.iter().find(|s| s.layer == t.layer);
    let mut near = sheet.into_iter().flat_map(|s| s.at(at, 1));
    near.any(|t| t.pad().is_some() && t.has_copper && t.shape.touches(&point, 1))
}

/// Tracks that are too short or too long from one end to the other.
pub(crate) fn track_pieces(site: &Site) -> Vec<Finding<Kind>> {
    if !site.rules.has(rules::Kind::TrackSegmentLength) {
        return Vec::new();
    }
    site.each(&site.tracks, |report, &item| {
        let Item::Track(t) = item else { return };
        let limit = site.check.eval(rules::Kind::TrackSegmentLength, item, None, Some(t.layer));
        let Some(limit) = limit.filter(|l| !is_ignored(l)) else { return };
        let (length, at) = match t.arc() {
            Some(arc) => (ArcLine::new(arc, t.width).length(), t.start),
            None => ((t.end - t.start).vec().length(), halfway(t)),
        };
        let Some((is_min, wanted, actual)) = broken(&limit.range, length as Nm, length as Nm) else { return };
        let source = source(&limit, is_min, limit.is_implicit);
        let name = if is_min { "min length" } else { "max length" };
        let size = Broken { source: &source, name, wanted, actual, more: "" };
        report.add_size(Kind::TrackSegmentLength, &limit, size, at, Some(t.layer), &[item]);
    })
}
