//! Versions of a product: which parts each of them leaves out, and which have other values there.
//! Capture keeps them with what it knows from the parts database.

use super::bytes::{Age, Bytes, Props};
use super::design::Scope;
use super::shelf::hidden;
use ecad_geom::Pt;
use ecad_import::Compound;
use ecad_import::letters::{latin, plain};
use ecad_import::schematic::{Field, PartVariant, Schematic};
use std::collections::{BTreeMap, HashMap};

/// What is listed is often parted by one of these.
const ITEM: u8 = 0xf9;
const NOTHING: u8 = 0xfb;
const NAMES: u8 = 0xb0;
const VALUES: u8 = 0xc0;

const STORE: &str = "CIS/VariantStore";

/// The parts are known by the numbers of their uses.
#[derive(Clone, Debug, Default)]
pub struct Variant {
    pub name: String,
    pub fitted: HashMap<u32, bool>,
    pub values: HashMap<u32, Props>,
}

/// What a stream says after its length.
fn content(data: &[u8]) -> Option<&[u8]> {
    let (len, rest) = data.split_first_chunk()?;
    (u32::from_le_bytes(*len) as usize == rest.len()).then_some(rest)
}

fn number(text: &[u8]) -> Option<u32> {
    std::str::from_utf8(text).ok()?.parse().ok()
}

/// A list that begins with the number of its items.
fn items(data: &[u8]) -> Option<Vec<String>> {
    let text = content(data)?;
    if text == [NOTHING] {
        return Some(Vec::new());
    }
    let mut parts = text.split(|c| *c == ITEM);
    let count = number(parts.next()?)? as usize;
    let items: Vec<String> = parts.map(latin).collect();
    (items.len() == count).then_some(items)
}

/// Which parts of a group are fitted: `<flag>°<part>~1°<part>~0`.
fn members(data: &[u8]) -> Option<Vec<(u32, bool)>> {
    let all = content(data)?.split(|c| *c == NAMES).skip(1).filter(|m| !m.is_empty());
    let member = |m: &[u8]| {
        let (last, rest) = m.split_last()?;
        let is_fitted = matches!(last, b'0' | b'1').then_some(*last == b'1')?;
        Some((number(rest.strip_suffix(b"~")?)?, is_fitted))
    };
    all.map(member).collect()
}

/// Other values of parts: `<part>°<name>^<name>À<value>^<value>~`. A value can have a `~` in it.
fn values(data: &[u8]) -> Option<Vec<(u32, Props)>> {
    let mut rest = content(data)?;
    let begins = |text: &[u8]| {
        let digits = text.iter().take_while(|c| c.is_ascii_digit()).count();
        text.is_empty() || (digits > 0 && text.get(digits) == Some(&NAMES))
    };
    let mut out = Vec::new();
    while !rest.is_empty() {
        let names = rest.iter().position(|c| *c == NAMES)?;
        let start = names + 1 + rest[names + 1..].iter().position(|c| *c == VALUES)?;
        let is_end = |i: &usize| rest[*i] == b'~' && begins(&rest[i + 1..]);
        let end = (start..rest.len()).find(is_end).unwrap_or(rest.len());
        let list = |text: &[u8]| text.split(|c| *c == b'^').map(latin).collect::<Vec<_>>();
        let (of, to) = (list(&rest[names + 1..start]), list(&rest[start + 1..end]));
        // The last one can be cut off.
        if of.len() == to.len() {
            out.push((number(&rest[..names])?, of.into_iter().zip(to).collect()));
        }
        rest = rest.get(end + 1..).unwrap_or_default();
    }
    Some(out)
}

/// The values of parts in each group, by the numbers the parts have on their pages.
fn of_page(data: &[u8]) -> Option<Vec<(String, u32, Props)>> {
    let mut b = Bytes::new(data, &[], Age::New);
    let texts = |b: &mut Bytes| {
        let count = b.u32()? as usize;
        (count <= b.left() / 3).then_some(())?;
        (0..count).map(|_| b.text()).collect::<Option<Vec<String>>>()
    };
    let mut out = Vec::new();
    for _ in 0..b.u32()? {
        let part = b.u32()?;
        let groups = texts(&mut b)?;
        texts(&mut b)?;
        if b.u32()? as usize != groups.len() {
            return None;
        }
        for group in groups {
            let (names, values) = (texts(&mut b)?, texts(&mut b)?);
            out.push((group, part, names.into_iter().zip(values).collect()));
        }
        b.skip(4)?;
    }
    Some(out)
}

/// Sets properties. Upper and lower case do not matter in their names.
fn overlay(to: &mut Props, new: &Props) {
    for (name, value) in new.iter().filter(|p| !p.0.is_empty()) {
        to.retain(|p| !p.0.eq_ignore_ascii_case(name));
        to.push((name.clone(), value.clone()));
    }
}

impl Scope {
    /// All uses of the parts, by the numbers the parts have on their pages.
    fn uses(&self, out: &mut HashMap<u32, Vec<u32>>) {
        self.parts.iter().for_each(|(part, u)| out.entry(*part).or_default().push(u.id));
        self.blocks.iter().for_each(|b| b.2.uses(out));
    }
}

/// The versions in a file, and the streams that could not be read.
pub fn read(file: &Compound, scope: &Scope) -> (Vec<Variant>, Vec<String>) {
    let mut lost = Vec::new();
    let list = format!("{STORE}/BOM/BOMDataStream");
    let Some(data) = file.stream(&list) else { return Default::default() };
    let Some(names) = items(data) else { return (Vec::new(), vec![list]) };
    if names.is_empty() {
        return Default::default();
    }

    // Groups in groups are written `group_inner` in one place and `group-inner` in another.
    let mut groups: HashMap<String, (String, String)> = HashMap::new();
    for group in file.list(&format!("{STORE}/Groups")) {
        let path = format!("{STORE}/Groups/{group}");
        groups.insert(group.to_owned(), (format!("{path}/"), group.to_owned()));
        for inner in file.list(&path).into_iter().filter(|i| *i != group) {
            let own = (format!("{path}/{inner}/"), format!("{group}-{inner}"));
            groups.insert(format!("{group}_{inner}"), own);
        }
    }
    let mut by_group: HashMap<String, Vec<(u32, Props)>> = HashMap::new();
    for s in file.streams() {
        let is_info = s.path.starts_with("Views/")
            && s.path.contains("/CISSchematic/SchematicInfoStorage/")
            && !s.path.ends_with("/SchematicInfoStream");
        if !is_info {
            continue;
        }
        match of_page(&s.data) {
            Some(all) => {
                for (group, part, props) in all {
                    by_group.entry(group).or_default().push((part, props));
                }
            }
            None => lost.push(s.path.clone()),
        }
    }
    let mut uses = HashMap::new();
    scope.uses(&mut uses);

    let mut out = Vec::new();
    for name in names {
        let mut variant = Variant { name: name.clone(), ..Variant::default() };
        let path = format!("{STORE}/BOM/{name}/{name}");
        let Some(own) = file.stream(&path).and_then(items) else {
            lost.push(path);
            continue;
        };
        // Later groups count more, and pages more than what their group says.
        for group in own {
            let Some((folder, name)) = groups.get(&group) else {
                if group != "Common" && group != "CommonNI" {
                    lost.push(format!("{STORE}/Groups/{group}"));
                }
                continue;
            };
            let last = folder.trim_end_matches('/').rsplit('/').next().unwrap_or_default();
            if let Some(data) = file.stream(&format!("{folder}{last}")) {
                match members(data) {
                    Some(all) => variant.fitted.extend(all),
                    None => lost.push(format!("{folder}{last}")),
                }
            }
            for stream in ["UpdateStorageGroupDataStream", "UpdateStorageSubGroupDataStream"] {
                let path = format!("{folder}{stream}");
                let Some(data) = file.stream(&path) else { continue };
                match values(data) {
                    Some(all) => all
                        .iter()
                        .for_each(|(u, new)| overlay(variant.values.entry(*u).or_default(), new)),
                    None => lost.push(path),
                }
            }
            for (part, new) in by_group.get(name).into_iter().flatten() {
                for u in uses.get(part).into_iter().flatten() {
                    overlay(variant.values.entry(*u).or_default(), new);
                }
            }
        }
        out.push(variant);
    }
    lost.sort();
    lost.dedup();
    (out, lost)
}

/// The values that differ from those of the part, by the names of its fields.
fn changes(fields: &mut Vec<Field>, at: Pt, props: &Props) -> Vec<(String, String)> {
    let mut out: BTreeMap<usize, String> = BTreeMap::new();
    for (name, value) in props {
        let value = value.trim();
        if value == "UNDEFINED" || super::sheet::is_bookkeeping(name) {
            continue;
        }
        // Empty places of a template.
        let value = if value.trim_matches(['<', '>']) == *name { "" } else { value };
        let ours = if name.eq_ignore_ascii_case("PCB Footprint") { "Footprint" } else { name };
        let known = fields.iter().position(|f| f.name.eq_ignore_ascii_case(ours));
        if known.is_none() && value.is_empty() {
            continue;
        }
        let field = known.unwrap_or_else(|| {
            fields.push(hidden(ours, "", at));
            fields.len() - 1
        });
        let value = if ours == "Footprint" { value.to_owned() } else { plain(value) };
        if fields[field].value != value {
            out.insert(field, value);
        }
    }
    out.into_iter().map(|(i, value)| (fields[i].name.clone(), value)).collect()
}

/// Gives the parts what differs in each version. `scopes` are those of the uses of the pages.
pub fn add(schematic: &mut Schematic, scopes: &[Option<&Scope>], variants: &[Variant]) {
    schematic.variants = variants.iter().map(|v| v.name.clone()).collect();
    let uses = schematic.uses();
    for (u, scope) in uses.iter().zip(scopes) {
        let Some(scope) = scope else { continue };
        for p in &mut schematic.pages[u.page].parts {
            let own = p.key.parse().ok().and_then(|id: u32| scope.parts.get(&id));
            let Some(own) = own else { continue };
            for v in variants {
                let props = v.values.get(&own.id);
                let fields = props.map(|props| changes(&mut p.fields, p.at, props));
                let fields = fields.unwrap_or_default();
                let not_fitted = v.fitted.get(&own.id).map_or(p.not_fitted, |fitted| !fitted);
                if not_fitted != p.not_fitted || !fields.is_empty() {
                    let path = Some(u.path.clone());
                    p.variants.push(PartVariant { name: v.name.clone(), path, not_fitted, fields });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn made(text: &[u8]) -> Vec<u8> {
        [&(text.len() as u32).to_le_bytes(), text].concat()
    }

    #[test]
    fn lists() {
        assert_eq!(items(&made(b"\xfb")), Some(vec![]));
        assert_eq!(items(&made(b"2\xf912V\xf95V")), Some(vec!["12V".into(), "5V".into()]));
        assert_eq!(items(&made(b"3\xf912V")), None);
        assert_eq!(items(b"\x05\0\0\0\xfb"), None);
        assert_eq!(members(&made(b"1\xb05~1\xb0123~0")), Some(vec![(5, true), (123, false)]));
        assert_eq!(members(&made(b"1\xb05~2")), None);
    }

    #[test]
    fn values_of_parts() {
        let found = values(&made(b"7\xb0Value^MPN\xc010k~5%^X~12\xb0Value\xc0a^b~")).unwrap();
        let wanted = [("Value", "10k~5%"), ("MPN", "X")];
        // The second one has more values than names.
        assert_eq!(found, [(7, wanted.map(|(n, v)| (n.to_owned(), v.to_owned())).into())]);
        assert_eq!(values(&made(b"7\xb0Value")), None);
    }

    #[test]
    fn differences() {
        let field = |name: &str, value: &str| hidden(name, value, Pt::default());
        let mut fields = vec![field("Value", "10k"), field("Footprint", "R0603")];
        let props = [
            ("value", "10k"),
            ("PCB Footprint", "R0402"),
            ("Tolerance", "1%"),
            ("Rating", "UNDEFINED"),
            ("Source Package", "RES"),
        ];
        let props = props.map(|(n, v)| (n.to_owned(), v.to_owned())).into();
        let found = changes(&mut fields, Pt::default(), &props);
        let wanted = [("Footprint", "R0402"), ("Tolerance", "1%")];
        assert_eq!(found, wanted.map(|(n, v)| (n.to_owned(), v.to_owned())));
        assert_eq!(fields.len(), 3);
    }
}
