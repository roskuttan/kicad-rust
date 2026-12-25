//! Nets, and what is still missing on them.

use super::*;
use ecad_sexpr::markup::unescape;
use crate::board::part::by_number;

impl BoardWorld<'_, '_> {
    pub(super) fn net_words(&mut self, mut c: Call) -> Result<Datum, Refusal> {
        match c.word() {
            "net" => {
                let name = c.text("name").unwrap_or_default();
                self.board();
                match self.known_net(&name) {
                    Some(name) => Ok(self.net_thing(&name)),
                    None if c.flag("new") == Some(true) => Ok(self.net_thing(&name)),
                    None => self.unknown_net(&name),
                }
            }
            "nets" => {
                let pattern = c.text("pattern");
                let nets = &self.board().nets;
                let wanted = |n: &&String| !n.is_empty() && pattern.as_ref().is_none_or(|p| fits(p, &unescape(n)));
                let mut names: Vec<String> = nets.iter().filter(wanted).cloned().collect();
                names.sort_by_cached_key(|n| by_number(n));
                Ok(list(names.iter().map(|n| self.net_thing(n))))
            }
            _ => {
                let net = self.net_argument(&mut c)?;
                Ok(self.missing(net.as_deref()))
            }
        }
    }

    /// The name as the file has it, which writes some characters as `{slash}` and the like.
    fn known_net(&mut self, name: &str) -> Option<String> {
        let all = || self.edit.board().nets.iter().chain(&self.nets);
        let found = all().find(|n| *n == name).or_else(|| all().find(|n| unescape(n) == name));
        found.filter(|n| !n.is_empty()).cloned()
    }

    fn unknown_net<T>(&mut self, name: &str) -> Result<T, Refusal> {
        let near = nearest(name, self.edit.board().nets.iter().map(String::as_str).filter(|n| !n.is_empty()));
        let fix = match near {
            Some(n) => format!("did you mean \"{n}\"?"),
            None => format!("look at nets(), or write net(\"{name}\",new=True) for a new one"),
        };
        refuse(format!("there is no net {name}"), fix)
    }

    /// The name of a net that is there, or `""` for none.
    pub(super) fn net_name(&mut self, d: Option<Datum>) -> Result<String, Refusal> {
        match d {
            Some(Datum::Thing(t)) => Ok(self.nets[t.id as usize].clone()),
            Some(Datum::Text(n)) => {
                self.board();
                match self.known_net(&n) {
                    Some(n) => Ok(n),
                    None if n.is_empty() => Ok(String::new()),
                    None => self.unknown_net(&n),
                }
            }
            _ => Ok(String::new()),
        }
    }

    pub(super) fn net_argument(&mut self, c: &mut Call) -> Result<Option<String>, Refusal> {
        match c.take("net") {
            None => Ok(None),
            d => self.net_name(d).map(Some),
        }
    }

    pub(super) fn net_text(&self, id: NetId) -> String {
        let name = &self.edit.board().nets[id.0 as usize];
        if name.is_empty() { "none".to_owned() } else { name.clone() }
    }

    pub(super) fn net_shown(&self, id: NetId) -> String {
        unescape(&self.net_text(id))
    }

    pub(super) fn net_or_none(&mut self, id: NetId) -> Datum {
        if id == NetId::NONE {
            return Datum::None;
        }
        let name = self.net_text(id);
        self.net_thing(&name)
    }

    pub(super) fn net_things(&mut self, ids: Vec<NetId>) -> Datum {
        list(ids.into_iter().map(|n| self.net_or_none(n)))
    }

    /// `[a,b,mm]` for each connection that is missing, the shortest first.
    fn missing(&mut self, net: Option<&str>) -> Datum {
        self.board();
        let id = match net {
            Some(n) => match self.net_id(n) {
                Some(id) => Some(id),
                None => return Datum::List(Vec::new()),
            },
            None => None,
        };
        let all = missing::missing(self.edit.board(), id);
        let mut out = Vec::with_capacity(all.len());
        for m in all {
            let ends = m.ends.map(|n| self.spot_of(n).map_or(Datum::None, |s| self.thing(kind_of(s), n)));
            let [a, b] = ends;
            out.push(Datum::List(vec![a, b, Datum::Num((m.distance / 1e3).round() / 1e3)]));
        }
        Datum::List(out)
    }

    pub(super) fn of_net(&mut self, t: Thing, c: &Call) -> Result<Datum, Refusal> {
        let name = self.nets[t.id as usize].clone();
        self.board();
        // A new net has nothing yet.
        let id = self.net_id(&name).unwrap_or(NetId(u32::MAX));
        let board = self.edit.board();
        let pads = || board.footprints.iter().flat_map(|f| f.pads.iter().map(move |p| (f, p))).filter(|p| p.1.net == id);
        Ok(match c.word() {
            "name" => text(unescape(&name)),
            "pads" => {
                let nodes = pads().map(|(_, p)| p.node).collect();
                self.things(PAD, nodes)
            }
            "parts" => {
                let mut nodes: Vec<NodeId> = pads().map(|(f, _)| f.node).collect();
                nodes.dedup();
                self.things(PART, nodes)
            }
            "tracks" => {
                let nodes = board.tracks.iter().filter(|t| t.net == id).map(|t| t.node).collect();
                self.things(TRACK, nodes)
            }
            "vias" => {
                let nodes = board.vias.iter().filter(|v| v.net == id).map(|v| v.node).collect();
                self.things(VIA, nodes)
            }
            "zones" => {
                let nodes = board.zones.iter().filter(|z| z.net == id && z.keepout.is_none()).map(|z| z.node).collect();
                self.things(ZONE, nodes)
            }
            "missing" => self.missing(Some(&name)),
            "length" => {
                let all = board.tracks.iter().filter(|t| t.net == id);
                Datum::Num(all.map(|t| run(&super::copper::piece(t))).sum::<f64>() / 1e6)
            }
            "class" => text(self.class(&name, |c| c.display_name())),
            "w" => Datum::Num(to_mm(self.class_size(&name, Size::TrackWidth))),
            "clearance" => Datum::Num(to_mm(self.class_size(&name, Size::Clearance))),
            _ => numbers([Size::ViaDiameter, Size::ViaDrill].map(|s| to_mm(self.class_size(&name, s)))),
        })
    }

    pub(super) fn show_net(&mut self, t: Thing, full: bool) -> String {
        let name = self.nets[t.id as usize].clone();
        if !full {
            return unescape(&name);
        }
        self.board();
        let id = self.net_id(&name).unwrap_or(NetId(u32::MAX));
        let missing = missing::missing(self.edit.board(), Some(id)).len();
        let board = self.edit.board();
        let pads: Vec<String> = board
            .footprints
            .iter()
            .flat_map(|f| f.pads.iter().filter(|p| p.net == id).map(move |p| format!("{}.{}", f.reference(), p.number)))
            .collect();
        let (count, more) = (pads.len(), if pads.len() > 30 { " and more" } else { "" });
        let shown = pads.into_iter().take(30).collect::<Vec<_>>().join(" ");
        let tracks = board.tracks.iter().filter(|t| t.net == id).count();
        let vias = board.vias.iter().filter(|v| v.net == id).count();
        let class = self.class(&name, |c| c.display_name());
        let name = unescape(&name);
        format!("{name}, class {class}, {count} pads: {shown}{more}, {tracks} tracks, {vias} vias, {missing} missing connections")
    }
}
