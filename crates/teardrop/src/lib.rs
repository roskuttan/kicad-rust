//! Finds where tracks need teardrops: copper that widens a track towards a pad, a via or a wider
//! track. The points are the same as those of KiCad.

mod aim;
mod fit;
mod outline;
mod tracks;

use aim::{Aim, holds, track_length};
use ecad_board::{
    Board, Edit, EditError, Islands, Layer, LayerSet, NetId, Pour, Teardrop, Track, Zone, ZoneCorners,
};
use ecad_connect::Contacts;
use ecad_geom::{Chain, Nm, Pt, format_mm, round};
use ecad_poly::{Corners, PolySet, Polygon, Ring, Segment, ring_area};
use ecad_rules::{Checker, Item, TeardropStyle};
use ecad_sexpr::NodeId;
use ecad_shape::ArcLine;
use fit::{Fitter, Job, Sheet};
use rayon::prelude::*;
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write;
use tracks::{Tracks, ends_at};

/// The first priority on each layer. Zones of the user stay below.
const FIRST_PRIORITY: u32 = 30_000;
/// The thinnest copper of a teardrop.
const MIN_THICKNESS: Nm = 25_400;
/// From this date files say for each pad and via what its teardrops are like.
const STYLES: u32 = 20_230_517;
/// Before this date ids are called `tstamp`.
const QUOTED_IDS: u32 = 20_231_231;

/// A teardrop as it should be on the board, or the opening of the solder mask above one.
#[derive(Clone, PartialEq, Debug)]
pub struct Flare {
    /// It follows from the track and what that leads to, so it stays the same.
    pub id: u128,
    pub kind: Teardrop,
    pub net: NetId,
    pub layer: Layer,
    pub outline: Ring,
    pub min_thickness: Nm,
    /// 0 for a mask opening.
    pub priority: u32,
}

/// A teardrop that is not wanted if the same zone joins the pad and the track.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Doubt {
    /// The [`Flare::id`].
    pub flare: u128,
    pub pad: NodeId,
    pub track: NodeId,
}

#[derive(Clone, Default, Debug)]
pub struct Found {
    pub flares: Vec<Flare>,
    pub doubts: Vec<Doubt>,
}

/// The id of an item as a number.
pub(crate) fn number(board: &Board, item: Item) -> u128 {
    let id = item.id(board).unwrap_or_default();
    id.chars().filter_map(|c| c.to_digit(16)).fold(0, |all, d| all << 4 | u128::from(d))
}

/// Whether the teardrops of a board are made by a program. In old boards they are the user's.
pub fn are_made(board: &Board) -> bool {
    let doc = &board.doc;
    let legacy = doc.find(doc.root(), "general").and_then(|g| doc.find(g, "legacy_teardrops"));
    let legacy = legacy.is_some_and(|n| doc.arg(n, 0).is_none_or(|a| doc.raw(a) == "yes" || doc.raw(a) == "true"));
    board.version >= STYLES && !legacy
}

/// The pads and vias that want teardrops.
fn styles(board: &Board) -> HashMap<NodeId, TeardropStyle> {
    let pads = board.footprints.iter().flat_map(|f| &f.pads).map(|p| p.node);
    let all = pads.chain(board.vias.iter().map(|v| v.node));
    let all = all.filter_map(|n| Some((n, TeardropStyle::of(&board.doc, n)?)));
    all.filter(|(_, s)| s.enabled).collect()
}

/// Whether a board has teardrops, or should have some.
pub fn are_used(board: &Board, track_ends: &TeardropStyle) -> bool {
    track_ends.enabled || board.zones.iter().any(|z| z.teardrop.is_some()) || !styles(board).is_empty()
}

/// Finds all teardrops of a board that has none, as `check` allows them.
pub fn find(contacts: &Contacts, check: &Checker) -> Found {
    let board = contacts.outlines.board;
    let settings = &check.rules.settings;
    let max_error = settings.setup.max_error;
    let tracks = Tracks::new(board);
    let mut jobs = at_pads(contacts, max_error);
    jobs.extend(at_track_ends(contacts, &settings.teardrops.track_ends, max_error));

    let mut layers: Vec<Layer> = jobs.iter().map(|j| j.job.source.layer).collect();
    layers.sort_unstable();
    layers.dedup();
    let sheets = layers.into_par_iter().map(|l| (l, Sheet::new(contacts.outlines, l)));
    let mut sheets: HashMap<Layer, Sheet> = sheets.collect();
    let worst_clearance = check.rules.worst_clearance(board);
    let fitter = Fitter { outlines: contacts.outlines, check, tracks: &tracks, worst_clearance, max_error };
    let wanted = jobs.par_iter().map(|j| fitter.wanted(&j.job, sheets.get(&j.job.source.layer)?));
    let wanted: Vec<_> = wanted.collect();

    // One after the other, because each has to leave room for those before.
    let mut found = Found::default();
    for (wish, wanted) in jobs.iter().zip(wanted) {
        let source = wish.job.source;

        let (Some(wanted), Some(sheet)) = (wanted, sheets.get_mut(&source.layer)) else { continue };
        let Some(mut outline) = fitter.fitted(&wish.job, sheet, wanted) else { continue };
        outline.dedup();
        let Wish { id, kind, .. } = *wish;
        let flare = Flare {
            id,
            kind,
            net: source.net,
            layer: source.layer,
            outline,
            min_thickness: MIN_THICKNESS,
            priority: FIRST_PRIORITY,
        };
        if let Some(pad) = wish.unless_joined {
            found.doubts.push(Doubt { flare: id, pad, track: source.node });
        }
        let growth = contacts.outlines.mask_growth(Item::Track(source), source.layer);
        let mask = mask(&flare, source, growth, max_error);
        sheet.add(flare.clone());
        found.flares.push(flare);
        found.flares.extend(mask);
    }
    set_priorities(&mut found.flares);
    found
}

struct Wish<'a> {
    job: Job<'a>,
    id: u128,
    kind: Teardrop,
    /// The pad, if there is to be none where a zone joins it with the track.
    unless_joined: Option<NodeId>,
}

/// All tracks that lead to a pad or via. The order is that of the ids, which no edit changes.
fn at_pads<'a>(contacts: &Contacts<'a>, max_error: Nm) -> Vec<Wish<'a>> {
    let board = contacts.outlines.board;
    let styles = styles(board);
    let mut tracks: Vec<(u128, usize, &Track)> = contacts.items.iter().enumerate().filter_map(|(i, c)| match c.item {
        Item::Track(t) => Some((number(board, c.item), i, t)),
        _ => None,
    }).collect();
    tracks.sort_by_key(|&(id, i, _)| (id, i));
    let of_track = |&(id, i, track): &(u128, usize, &'a Track)| {
        let linked = || contacts.links[i].iter().map(|&j| contacts.items[j as usize].item);
        let pads = linked().filter(|i| matches!(i, Item::Pad(..)));
        let all = pads.chain(linked().filter(|i| matches!(i, Item::Via(_))));
        let wishes = all.filter_map(|item| {
            let style = styles.get(&item.node()?)?;
            let aim = match item {
                Item::Pad(f, p) => Aim::pad(f, p, track.layer, max_error),
                Item::Via(v) => Aim::via(v, track.layer, max_error),
                _ => return None,
            };
            Some(at_aim(track, id ^ number(board, item), aim, style))
        });
        wishes.flatten().collect::<Vec<_>>()
    };
    tracks.par_iter().flat_map_iter(of_track).collect()
}

/// The teardrops of a track at a pad or via that it touches: two if it goes through.
fn at_aim<'a>(track: &'a Track, id: u128, aim: Aim<'a>, style: &TeardropStyle) -> Vec<Wish<'a>> {
    let size = f64::from(aim.width);
    let is_too_wide = style.max_width > 0 && track.width >= style.max_width
        || f64::from(track.width) >= size * style.width_ratio
        || f64::from(track.width) >= size * style.track_ratio;
    if is_too_wide {
        return Vec::new();
    }
    let is_inside = |p: Pt| aim.pad.as_ref().map_or_else(|| aim.holds(p), |pad| pad.holds_on_layer(p));
    let ends = [track.start, track.end];
    let inside = ends.map(is_inside);
    let stubs = match inside {
        [true, true] => return Vec::new(),
        [false, false] if holds(track, aim.center) => {
            let middle = nearest(track, aim.center);
            [track.end, track.start].map(|start| Some(Track { start, end: middle, mid: None, ..track.clone() }))
        }
        [false, false] => [None, None],
        _ => {
            // The track may only graze the pad.
            let end = if inside[0] { track.start } else { track.end };
            if outline::chord(track, &aim, end).is_some_and(|c| c < track.width) {
                return Vec::new();
            }
            [None, None]
        }
    };
    let unless_joined = aim.pad.as_ref().filter(|_| !style.in_zones).map(|p| p.pad.node);
    let count = if stubs[0].is_some() { 2 } else { 1 };
    let wishes = stubs.into_iter().zip([0, 2]).take(count).map(|(stub, slot)| {
        let job = Job { source: track, stub, aim: aim.clone(), style: style.clone() };
        Wish { job, id: id.wrapping_add(slot), kind: Teardrop::Pad, unless_joined }
    });
    wishes.collect()
}

fn nearest(t: &Track, p: Pt) -> Pt {
    match t.arc() {
        Some(arc) => ArcLine::new(arc, 0).nearest(p),
        None => Segment { a: t.start, b: t.end }.nearest(p),
    }
}

/// Where tracks go on as wider ones, unless a pad or via covers the place.
fn at_track_ends<'a>(contacts: &Contacts<'a>, style: &TeardropStyle, max_error: Nm) -> Vec<Wish<'a>> {
    if !style.enabled {
        return Vec::new();
    }
    let board = contacts.outlines.board;
    let mut groups: BTreeMap<(Layer, NetId), Vec<(u128, usize, &Track)>> = BTreeMap::new();
    for (i, c) in contacts.items.iter().enumerate() {
        if let Item::Track(t) = c.item {
            groups.entry((t.layer, t.net)).or_default().push((number(board, c.item), i, t));
        }
    }
    let style = TeardropStyle { track_ratio: style.track_ratio.max(0.1), ..style.clone() };
    let in_group = |mut tracks: Vec<(u128, usize, &'a Track)>| {
        tracks.sort_by_key(|&(id, i, t)| (t.width, id, i));
        let mut wishes = Vec::new();
        for (at, &(id, i, track)) in tracks.iter().enumerate() {
            let least = round(f64::from(track.width) * (1.0 / style.track_ratio));
            let len = track_length(track) as Nm;
            for &(other, _, wide) in &tracks[at + 1..] {
                if wide.width <= least || len <= wide.width / 2 {
                    continue;
                }
                let is_end = |p: &Pt| ends_at(track, *p) != (false, false);
                let Some(end) = [wide.start, wide.end].into_iter().find(is_end) else { continue };
                let covers = |&j: &u32| match contacts.items[j as usize].item {
                    Item::Pad(f, p) => Aim::pad(f, p, track.layer, max_error).holds(end),
                    Item::Via(v) => Aim::via(v, track.layer, max_error).holds(end),
                    _ => false,
                };
                if !contacts.links[i].iter().any(covers) {
                    let aim = Aim::track(wide, end, max_error);
                    let job = Job { source: track, stub: None, aim, style: style.clone() };
                    wishes.push(Wish { job, id: id ^ other, kind: Teardrop::Track, unless_joined: None });
                }
            }
        }
        wishes
    };
    groups.into_par_iter().flat_map_iter(|(_, tracks)| in_group(tracks)).collect()
}

/// The opening of the solder mask over a teardrop, if there is one over its track.
fn mask(flare: &Flare, track: &Track, growth: Nm, max_error: Nm) -> Option<Flare> {
    let layer = match track.layer {
        Layer::F_CU => Layer::F_MASK,
        Layer::B_CU => Layer::B_MASK,
        _ => return None,
    };
    if !track.mask_opening {
        return None;
    }
    let mut opening = PolySet::from(flare.outline.clone());
    if growth != 0 {
        opening.inflate(growth, Corners::AllowAcute, max_error);
    }
    // A sharp corner can come off as a piece of its own. KiCad's files hold only the first piece.
    let size = |p: &Polygon| ring_area(&p.outline).abs();
    let outline = opening.polygons.into_iter().max_by(|a, b| size(a).total_cmp(&size(b)))?.outline;
    let id = flare.id.wrapping_add(1);
    Some(Flare { id, net: NetId::NONE, layer, outline, min_thickness: MIN_THICKNESS.max(growth), priority: 0, ..*flare })
}

/// Larger teardrops are poured first.
pub fn set_priorities(flares: &mut [Flare]) {
    let copper = flares.iter_mut().filter(|f| f.layer.is_copper());
    let mut copper: Vec<_> = copper.map(|f| (f.layer, ring_area(&f.outline).abs(), f)).collect();
    copper.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.total_cmp(&a.1)).then(a.2.id.cmp(&b.2.id)));
    let mut next = (None, FIRST_PRIORITY);
    for (layer, _, flare) in copper {
        if next.0 != Some(layer) {
            next = (Some(layer), FIRST_PRIORITY);
        }
        flare.priority = next.1;
        next.1 += 1;
    }
}

impl Flare {
    fn clearance(&self) -> Nm {
        if self.layer.is_copper() { 0 } else { 500_000 }
    }

    /// As a zone that is not filled yet.
    pub fn zone(&self, node: NodeId) -> Zone {
        Zone {
            node,
            name: String::new(),
            net: self.net,
            layers: LayerSet::of(&[self.layer]),
            priority: self.priority,
            min_thickness: self.min_thickness,
            clearance: self.clearance(),
            outline: vec![Chain::from_points(self.outline.clone())],
            fills: Vec::new(),
            keepout: None,
            fill_pen: 0,
            pour: Pour::Solid,
            corners: ZoneCorners::Sharp,
            islands: Islands::Keep,
            teardrop: Some(self.kind),
            pattern_offsets: Vec::new(),
        }
    }

    pub fn is_mask(&self) -> bool {
        !self.layer.is_copper()
    }

    /// The id of the teardrop that a mask opening belongs to.
    pub fn of_mask(&self) -> u128 {
        self.id.wrapping_sub(1)
    }

    /// Whether a zone is the same apart from its copper and its place among other teardrops.
    pub fn is(&self, z: &Zone) -> bool {
        let own = self.zone(z.node);
        z.teardrop == own.teardrop
            && (z.net, z.layers, z.priority > 0) == (own.net, own.layers, own.priority > 0)
            && (z.min_thickness, z.clearance) == (own.min_thickness, own.clearance)
            && (z.fill_pen == 0 && z.keepout.is_none() && z.name.is_empty())
            && (z.pour == own.pour && z.corners == own.corners && z.islands == own.islands)
            && z.outline == own.outline
    }

    /// Adds it to a board, without copper.
    pub fn add_to(&self, edit: &mut Edit) -> Result<NodeId, EditError> {
        let text = self.text(&edit.layer_name(self.layer), edit.board().version);
        let node = edit.add(&text)?;
        if self.net != NetId::NONE {
            let net = edit.board().nets[self.net.0 as usize].clone();
            edit.set_net(node, &net)?;
        }
        Ok(node)
    }

    /// Gives a zone that [`Flare::is`] the same the place among other teardrops, too.
    pub fn rank(edit: &mut Edit, zone: NodeId, priority: u32) -> Result<(), EditError> {
        edit.change(zone, |doc| {
            if let Some(old) = doc.find(zone, "priority").and_then(|n| doc.arg(n, 0)) {
                doc.set_atom(old, &priority.to_string());
            }
        })
    }

    /// As in the file of a board, without the net. `layer` is the name that the board has for it.
    fn text(&self, layer: &str, version: u32) -> String {
        let kind = match self.kind {
            Teardrop::Pad => "padvia",
            Teardrop::Track => "track_end",
        };
        let priority = if self.priority > 0 { format!("(priority {})", self.priority) } else { String::new() };
        let connect = if self.layer.is_copper() { " yes" } else { "" };
        let id = format!("{:032x}", self.id);
        let id = [&id[..8], &id[8..12], &id[12..16], &id[16..20], &id[20..]].join("-");
        let id = if version < QUOTED_IDS { format!("(tstamp {id})") } else { format!("(uuid \"{id}\")") };
        let mut text = format!(
            "(zone (layer \"{layer}\") {id} (hatch none 0.1) {priority} (attr (teardrop (type {kind}))) \
             (connect_pads{connect} (clearance {})) (min_thickness {}) \
             (fill yes (island_removal_mode 1)) (polygon (pts",
            format_mm(self.clearance()),
            format_mm(self.min_thickness),
        );
        for p in &self.outline {
            let _ = write!(text, " (xy {} {})", format_mm(p.x), format_mm(p.y));
        }
        text.push_str(")))");
        text
    }
}
