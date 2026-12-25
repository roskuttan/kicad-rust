//! Which part of the board is which symbol, and what follows from it.

use crate::convert::PartLink;
use crate::listing::{Channels, Variant};
use ecad_import::board::Footprint;
use ecad_import::schematic::{Part, PartVariant, Schematic, Use};
use ecad_import::{Level, Place, Report};
use std::collections::{BTreeMap, HashMap, HashSet};

/// The ways to the parts of a schematic.
pub struct Links {
    pub uses: Vec<Use>,
    /// Names of the pages and boxes on the way to each use.
    names: Vec<Vec<String>>,
    /// By the ids of the boxes on the way and of the part.
    by_id: HashMap<String, Place>,
    /// By the id of the part alone.
    alone: HashMap<String, Vec<Place>>,
}

impl Links {
    /// `groups` are pages that only exist here, for the boxes of repeated circuits.
    pub fn of(s: &Schematic, groups: &HashSet<usize>) -> Links {
        let uses = s.uses();
        let mut out =
            Links { names: Vec::new(), by_id: HashMap::new(), alone: HashMap::new(), uses };
        let mut ids: Vec<String> = Vec::new();
        for (i, u) in out.uses.iter().enumerate() {
            let page = &s.pages[u.page];
            let (id, names) = match u.parent {
                Some((above, at)) => {
                    let sheet = &s.pages[out.uses[above].page].sheets[at];
                    let mut names = out.names[above].clone();
                    if groups.contains(&u.page) {
                        (ids[above].clone(), names)
                    } else {
                        names.push(sheet.name.value.clone());
                        (format!("{}{}\\", ids[above], sheet.key), names)
                    }
                }
                None => (String::new(), vec![page.name.clone()]),
            };
            for (at, part) in page.parts.iter().enumerate() {
                if !part.field("Reference").starts_with('#') {
                    out.by_id.entry(format!("{id}{}", part.key)).or_insert((i, at));
                    out.alone.entry(part.key.clone()).or_default().push((i, at));
                }
            }
            ids.push(id);
            out.names.push(names);
        }
        out
    }

    fn find(&self, link: &PartLink) -> Option<Place> {
        if let Some(place) = self.by_id.get(&link.id) {
            return Some(*place);
        }
        let own = self.alone.get(link.id.rsplit('\\').next()?)?;
        if let [one] = own[..] {
            return Some(one);
        }
        // Sheets that are repeated by one box are told apart by their names.
        let names: Vec<&str> = link.path.split('\\').collect();
        let same = |p: &&Place| {
            let own = &self.names[p.0];
            own.len() == names.len()
                && own.iter().zip(&names).all(|(a, b)| a.eq_ignore_ascii_case(b))
        };
        own.iter().find(same).copied()
    }

    /// The symbol of each part of the board.
    pub fn places(
        &self,
        s: &Schematic,
        links: &[PartLink],
        parts: &[Footprint],
    ) -> Vec<Option<Place>> {
        let mut out: Vec<Option<Place>> =
            links.iter().map(|l| if l.id.is_empty() { None } else { self.find(l) }).collect();
        out.resize(parts.len(), None);
        // The rest by their designators, if those are clear.
        let mut by_name: HashMap<String, Vec<Place>> = HashMap::new();
        for (u, one) in self.uses.iter().enumerate() {
            for (at, part) in s.pages[one.page].parts.iter().enumerate() {
                let name = part.field("Reference").to_uppercase();
                by_name.entry(name).or_default().push((u, at));
            }
        }
        let taken: HashSet<Place> = out.iter().flatten().copied().collect();
        for (place, f) in out.iter_mut().zip(parts).filter(|(p, _)| p.is_none()) {
            let own = by_name.get(&f.reference().to_uppercase()).map_or(&[][..], |p| p);
            // Several places on one sheet are units of one part.
            let one = own.iter().all(|p| p.0 == own[0].0);
            *place = own.first().filter(|p| one && !taken.contains(p)).copied();
        }
        out
    }

    /// The part at a place.
    fn part<'a>(&self, s: &'a Schematic, p: Place) -> &'a Part {
        &s.pages[self.uses[p.0].page].parts[p.1]
    }

    /// Gives parts their designators where the sheet does not say them: on sheets that are used
    /// several times, and `renamed` everywhere, in projects that number parts only on the board.
    pub fn name_parts(
        &self,
        s: &mut Schematic,
        places: &[Option<Place>],
        parts: &[Footprint],
        renamed: bool,
        channels: &Channels,
    ) {
        // The other units of a part are called the same.
        let mut known: HashMap<(usize, String), &str> = HashMap::new();
        for (place, f) in places.iter().zip(parts) {
            if let Some(p) = place {
                let own = self.part(s, *p).field("Reference").to_owned();
                known.entry((p.0, own)).or_insert(f.reference());
            }
        }
        let mut times = vec![0; s.pages.len()];
        self.uses.iter().for_each(|u| times[u.page] += 1);
        let mut power = 0;
        for (i, u) in self.uses.iter().enumerate() {
            let names: Vec<&str> = self.names[i].iter().skip(1).map(String::as_str).collect();
            for part in &mut s.pages[u.page].parts {
                let own = part.field("Reference").to_owned();
                if own.starts_with("#PWR") {
                    power += 1;
                    part.references.push((u.path.clone(), format!("#PWR{power:03}")));
                    continue;
                }
                let on_board = known.get(&(i, own.clone())).map(|r| (*r).to_owned());
                let name = match on_board {
                    Some(name) if renamed || times[u.page] > 1 => name,
                    _ if times[u.page] > 1 && !own.starts_with('#') => {
                        channels.designator(&own, &names)
                    }
                    _ => continue,
                };
                if times[u.page] == 1 {
                    part.set("Reference", name);
                } else {
                    part.references.push((u.path.clone(), name));
                }
            }
        }
    }

    /// Lets symbols name the footprints of the board. Those that neither have one nor are on the
    /// board are only drawn.
    pub fn name_footprints(
        &self,
        s: &mut Schematic,
        places: &[Option<Place>],
        parts: &[Footprint],
    ) {
        let link = |f: &Footprint| format!("{}:{}", f.library, f.name);
        let mut by_name: HashMap<String, String> = HashMap::new();
        for f in parts {
            by_name.entry(f.name.to_lowercase()).or_insert_with(|| link(f));
        }
        // By the page and the designator there. The most common one counts.
        let mut wanted: HashMap<(usize, String), BTreeMap<String, usize>> = HashMap::new();
        for (place, f) in places.iter().zip(parts) {
            if let Some(p) = place {
                let page = self.uses[p.0].page;
                let own = self.part(s, *p).field("Reference").to_owned();
                *wanted.entry((page, own)).or_default().entry(link(f)).or_default() += 1;
            }
        }
        for (i, page) in s.pages.iter_mut().enumerate() {
            for part in &mut page.parts {
                let own = part.field("Reference").to_owned();
                let on_board = wanted.get(&(i, own)).and_then(|all| all.iter().max_by_key(|c| c.1));
                // Even drawings, if someone placed them there.
                part.not_on_board &= on_board.is_none();
                let name = part.field("Footprint");
                let name = on_board.map(|(n, _)| n).or_else(|| by_name.get(&name.to_lowercase()));
                if let Some(name) = name {
                    part.set("Footprint", name.as_str());
                } else if part.field("Footprint").is_empty() && !parts.is_empty() {
                    part.not_on_board = true;
                }
                for (field, value) in part.variants.iter_mut().flat_map(|v| &mut v.fields) {
                    if field == "Footprint"
                        && let Some(name) = by_name.get(&value.to_lowercase())
                    {
                        value.clone_from(name);
                    }
                }
            }
        }
    }

    /// Versions of the product.
    pub fn add_variants(&self, s: &mut Schematic, variants: &[Variant], report: &mut Report) {
        for v in variants {
            if v.changes.is_empty() {
                continue;
            }
            s.variants.push(v.name.clone());
            for change in &v.changes {
                let named = |p: &Place| {
                    let part = self.part(s, *p);
                    s.reference(part, &self.uses[p.0].path) == change.designator
                };
                let id = change.id.rsplit('\\').next().unwrap_or_default();
                let of_id = self.alone.get(id).map_or(&[][..], |a| a);
                let place = match of_id {
                    _ if self.by_id.contains_key(&change.id) => self.by_id.get(&change.id).copied(),
                    [one] => Some(*one),
                    several => several.iter().find(|p| named(p)).copied(),
                };
                let place = place.or_else(|| {
                    let all = self.alone.values().flatten();
                    all.filter(|p| named(p)).min().copied()
                });
                let Some((at, part)) = place else {
                    let text = "Parts that variants name, but that are not in the schematic";
                    let what = format!("{} in {}", change.designator, v.name);
                    report.item(Level::Lost, text, what);
                    continue;
                };
                let u = &self.uses[at];
                // Units of one part change together.
                let own = s.pages[u.page].parts[part].field("Reference").to_owned();
                for part in &mut s.pages[u.page].parts {
                    if part.field("Reference") == own {
                        part.variants.push(PartVariant {
                            name: v.name.clone(),
                            path: Some(u.path.clone()),
                            not_fitted: change.not_fitted,
                            fields: fields(part, change),
                        });
                    }
                }
            }
        }
    }
}

/// What another part in its place says, by our names of its fields.
fn fields(part: &Part, change: &crate::listing::Change) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut add = |name: &str, value: &str| {
        let ours = match name.to_uppercase().as_str() {
            "COMMENT" | "LIBREFERENCE" => "Value".to_owned(),
            "DESCRIPTION" => "Description".to_owned(),
            "FOOTPRINT" => "Footprint".to_owned(),
            _ => {
                let own = part.fields.iter().find(|f| f.name.eq_ignore_ascii_case(name));
                match own {
                    Some(f) => f.name.clone(),
                    None => return,
                }
            }
        };
        if !value.is_empty() && !out.iter().any(|(n, _)| *n == ours) {
            out.push((ours, value.to_owned()));
        }
    };
    change.fields.iter().for_each(|(n, v)| {
        if !n.eq_ignore_ascii_case("LibReference") {
            add(n, v);
        }
    });
    add("LibReference", &change.library);
    out
}
