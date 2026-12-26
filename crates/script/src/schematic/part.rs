//! Parts, their pins, and symbols from libraries.

use super::*;
use crate::board::by_number;
use ecad_schematic::{DrawingKind, Mirror, Part, Renumber, Turn};

/// What stands for a power symbol if no library has it. The first has its pin at the top.
const GROUND: &str = "(symbol \"GND\" (power) (pin_numbers hide) (pin_names (offset 0) hide) (in_bom yes) (on_board yes)
  (property \"Reference\" \"#PWR\" (at 0 -6.35 0) (effects (font (size 1.27 1.27)) hide))
  (property \"Value\" \"GND\" (at 0 -3.81 0) (effects (font (size 1.27 1.27))))
  (property \"Footprint\" \"\" (at 0 0 0) (effects (font (size 1.27 1.27)) hide))
  (property \"Datasheet\" \"\" (at 0 0 0) (effects (font (size 1.27 1.27)) hide))
  (symbol \"GND_0_1\" (polyline (pts (xy 0 0) (xy 0 -1.27) (xy 1.27 -1.27) (xy 0 -2.54) (xy -1.27 -1.27) (xy 0 -1.27)) (stroke (width 0) (type default)) (fill (type none))))
  (symbol \"GND_1_1\" (pin power_in line (at 0 0 270) (length 0) (name \"~\" (effects (font (size 1.27 1.27)))) (number \"1\" (effects (font (size 1.27 1.27)))))))";
const SUPPLY: &str = "(symbol \"VCC\" (power) (pin_numbers hide) (pin_names (offset 0) hide) (in_bom yes) (on_board yes)
  (property \"Reference\" \"#PWR\" (at 0 -3.81 0) (effects (font (size 1.27 1.27)) hide))
  (property \"Value\" \"VCC\" (at 0 3.556 0) (effects (font (size 1.27 1.27))))
  (property \"Footprint\" \"\" (at 0 0 0) (effects (font (size 1.27 1.27)) hide))
  (property \"Datasheet\" \"\" (at 0 0 0) (effects (font (size 1.27 1.27)) hide))
  (symbol \"VCC_0_1\" (polyline (pts (xy -0.762 1.27) (xy 0 2.54) (xy 0.762 1.27)) (stroke (width 0) (type default)) (fill (type none)))
    (polyline (pts (xy 0 0) (xy 0 2.54)) (stroke (width 0) (type default)) (fill (type none))))
  (symbol \"VCC_1_1\" (pin power_in line (at 0 0 90) (length 0) (name \"~\" (effects (font (size 1.27 1.27)))) (number \"1\" (effects (font (size 1.27 1.27)))))))";

/// Where a new symbol goes, and how it stands.
struct Stand {
    sheet: usize,
    at: Pt,
    quarters: u32,
    mirror: bool,
}

impl SheetWorld<'_, '_> {
    pub(super) fn part_words(&mut self, mut c: Call) -> Result<Datum, Refusal> {
        match c.word() {
            "part" => {
                let name = c.text("ref").unwrap_or_default();
                let i = self.part_named(&name)?;
                Ok(self.part_thing(i))
            }
            "parts" => {
                let (pattern, among) = match c.take("pattern") {
                    Some(d @ Datum::List(_)) => (None, Some(self.parts_among(d)?)),
                    Some(Datum::Text(t)) => (Some(t), None),
                    _ => (None, None),
                };
                let (value, lib) = (c.text("value"), c.text("lib"));
                let sheet = c.take("sheet").map(|d| self.sheet_named(d)).transpose()?;
                let on_net: Option<Vec<usize>> = match c.take("net") {
                    Some(d) => Some(self.pins_on(d)?.iter().filter_map(part_of).collect()),
                    None => None,
                };
                let design = self.design();
                let is_power = pattern.as_ref().is_some_and(|p| p.starts_with('#'));
                let is_wanted = |&i: &usize| {
                    let p = &design.parts[i];
                    p.reference.starts_with('#') == is_power
                        && pattern.as_ref().is_none_or(|w| fits(w, &p.reference))
                        && among.as_ref().is_none_or(|all| all.contains(&i))
                        && value.as_ref().is_none_or(|w| fits(w, &p.value))
                        && lib.as_ref().is_none_or(|w| fits(w, &design.symbol(p).lib_id))
                        && sheet.is_none_or(|s| p.sheet == s)
                        && on_net.as_ref().is_none_or(|n| n.contains(&i))
                };
                let mut found: Vec<usize> = (0..design.parts.len()).filter(is_wanted).collect();
                found.sort_by_cached_key(|&i| (by_number(&design.parts[i].reference), design.parts[i].unit));
                Ok(self.part_things(found))
            }
            "symbols" => {
                let pattern = c.text("pattern").unwrap_or_default();
                Ok(self.symbols(&pattern))
            }
            "add" => self.new_part(c),
            "power" => self.new_power(c),
            _ => {
                let pairs = overlaps(self.design());
                Ok(list(pairs.into_iter().map(|p| list(p.map(|i| self.part_thing(i))))))
            }
        }
    }

    /// The parts in a list of things. A pin stands for its part.
    fn parts_among(&mut self, d: Datum) -> Result<Vec<usize>, Refusal> {
        let mut things = Vec::new();
        flatten(d, &mut things);
        let mut parts = Vec::new();
        for d in things {
            let Datum::Thing(t) = d else { continue };
            if !matches!(t.kind, PART | PIN) {
                continue;
            }
            if let Key::Item(path, node) | Key::Pin(path, node, _) = self.keys[t.id as usize] {
                let sheet = self.sheet_at(path)?;
                // Others are pins of a sheet's box.
                parts.extend(self.part_of(sheet, node).ok());
            }
        }
        Ok(parts)
    }

    pub(super) fn part_thing(&mut self, i: usize) -> Datum {
        let design = self.edit.design();
        let (sheet, node) = (design.parts[i].sheet, design.symbol(&design.parts[i]).node);
        self.item(PART, sheet, node)
    }

    pub(super) fn part_things(&mut self, all: Vec<usize>) -> Datum {
        list(all.into_iter().map(|i| self.part_thing(i)))
    }

    /// The first unit with this reference, or the unit that is named, as in `U1B`.
    fn part_named(&mut self, name: &str) -> Result<usize, Refusal> {
        let design = self.design();
        let all = || 0..design.parts.len();
        let first = all().filter(|&i| design.parts[i].reference == name);
        let first = first.min_by_key(|&i| design.parts[i].unit);
        let found = first.or_else(|| all().find(|&i| design.reference_with_unit(&design.parts[i]) == name));
        found.map_or_else(
            || {
                let near = nearest(name, design.parts.iter().map(|p| p.reference.as_str()));
                let fix = near.map_or("look at parts()".to_owned(), |n| format!("did you mean \"{n}\"?"));
                refuse(format!("there is no part {name}"), fix)
            },
            Ok,
        )
    }

    pub(super) fn of_part(&mut self, t: Thing, mut c: Call) -> Result<Datum, Refusal> {
        let bare = c.is_bare();
        let i = self.part_at(t)?;
        let design = self.edit.design();
        let p = design.parts[i].clone();
        let s = design.symbol(&p);
        let (node, at, turn) = (s.node, s.at, s.turn);
        let (page, grid) = (design.sheets[p.sheet].page, self.grid(p.sheet));
        Ok(match c.word() {
            "at" if bare => grid.datum(at),
            "rot" if bare => Datum::Num(f64::from(standing(turn).0) * 90.0),
            "mirror" if bare => Datum::Bool(standing(turn).1),
            "ref" if bare => text(&p.reference),
            "value" if bare => text(unescape(&p.value)),
            "footprint" if bare => text(s.field("Footprint").unwrap_or("")),
            "dnp" if bare => Datum::Bool(s.dnp),
            "bom" if bare => Datum::Bool(s.in_bom),
            "lib" => text(&s.lib_id),
            "unit" => Datum::Num(f64::from(p.unit)),
            "sheet" => self.sheet_thing(p.sheet),
            "box" => numbers(grid.box_of(&extent(design, i, true))),
            "size" => {
                let [x0, y0, x1, y1] = grid.box_of(&extent(design, i, true));
                numbers([x1 - x0, y1 - y0])
            }
            "units" => {
                let all = self.units(i);
                self.part_things(all)
            }
            "field" => {
                let name = c.text("name").unwrap_or_default();
                let Some(v) = s.field(&name) else {
                    let all: Vec<&str> = s.fields.iter().map(|f| f.name.as_str()).collect();
                    let what = format!("{} has no field {name}", p.reference);
                    return refuse(what, format!("it has {}", all.join(" ")));
                };
                text(v)
            }
            "pins" => {
                let pattern = c.text("pattern");
                let mut all = self.pins_of(i);
                all.retain(|p| {
                    pattern.as_ref().is_none_or(|w| fits(w, &plain(&p.name)) || fits(w, &p.number))
                });
                self.pin_things(all)
            }
            "pin" => {
                let name = c.text("name").unwrap_or_default();
                let p = self.pin_named(i, &name)?;
                self.pin_thing(&p)
            }
            "nets" => {
                let pins = self.pins_of(i);
                let joined = self.joined()?;
                let mut all: Vec<usize> =
                    pins.iter().filter_map(|p| joined.of.get(&(p.sheet, p.item)).copied()).collect();
                all.sort_unstable();
                all.dedup();
                self.net_things(all)
            }
            "dnp" | "bom" => {
                let on = c.flag("on").unwrap_or(true);
                let word = if c.word() == "dnp" { "dnp" } else { "in_bom" };
                let to = if on { "yes" } else { "no" };
                let done =
                    self.change(page).change(node, |doc| ecad_edit::values::set_value(doc, node, word, to));
                done.map_err(failed)?.map_err(failed)?;
                Datum::Thing(t)
            }
            "ref" => {
                let to = c.text("to").unwrap_or_default();
                self.rename(i, &to)?;
                Datum::Thing(t)
            }
            "value" | "footprint" | "set" => {
                let to = c.text("to").unwrap_or_default();
                let field = match c.word() {
                    "value" => "Value".to_owned(),
                    "footprint" => "Footprint".to_owned(),
                    _ => c.text("name").unwrap_or_default(),
                };
                if field == "Reference" {
                    self.rename(i, &to)?;
                    return Ok(Datum::Thing(t));
                }
                // All units of a part have the same fields.
                for unit in self.units(i) {
                    let design = self.edit.design();
                    let p = &design.parts[unit];
                    let (page, node) = (design.sheets[p.sheet].page, design.symbol(p).node);
                    self.change(page).set_field(node, &field, &to).map_err(failed)?;
                }
                Datum::Thing(t)
            }
            "mirror" => {
                if c.flag("on").unwrap_or(true) != standing(turn).1 {
                    // Mirrored where it stands, 90 degrees become 270. Its rotation stays.
                    let quarters = standing(turn).0 * 2 % 4;
                    self.go(i, Go { by: pt(0, 0), quarters, mirror: true })?;
                }
                Datum::Thing(t)
            }
            "turn" => {
                let quarters = quarters(c.num("deg").unwrap_or(0.0))?;
                self.go(i, Go { by: pt(0, 0), quarters, mirror: false })?;
                Datum::Thing(t)
            }
            _ => {
                let to = if c.word() == "rot" { None } else { self.point(&mut c, p.sheet, Some(at))? };
                let to = to.unwrap_or(at);
                let quarters = match c.num("rot").or_else(|| c.num("deg")) {
                    Some(deg) => (quarters(deg)? + 4 - standing(turn).0) % 4,
                    None => 0,
                };
                self.go(i, Go { by: to - at, quarters, mirror: false })?;
                Datum::Thing(t)
            }
        })
    }

    /// All units of the part that this is one of.
    fn units(&self, i: usize) -> Vec<usize> {
        let design = self.edit.design();
        let name = &design.parts[i].reference;
        if name.is_empty() || name.ends_with('?') {
            return vec![i];
        }
        let same = |&k: &usize| design.parts[k].reference == *name;
        let mut all: Vec<usize> = (0..design.parts.len()).filter(same).collect();
        all.sort_by_key(|&k| design.parts[k].unit);
        all
    }

    /// Names a part, with all of its units.
    fn rename(&mut self, i: usize, to: &str) -> Result<(), Refusal> {
        let units = self.units(i);
        let letters = checked(self.edit.design(), to, &units)?;
        let name = match to.ends_with('?') {
            // With its old number, so that its units are found again.
            true => {
                let old = &self.edit.design().parts[i].reference;
                let number = old.trim_start_matches(|c: char| !c.is_ascii_digit());
                format!("{letters}{}", if number.is_empty() { "?" } else { number })
            }
            false => to.to_owned(),
        };
        for &unit in &units {
            self.name(unit, &name)?;
        }
        if to.ends_with('?') {
            let rules = self.design().project.numbers.clone();
            self.edit.number(&units, Renumber::All, &rules).map_err(failed)?;
        }
        Ok(())
    }

    fn name(&mut self, part: usize, name: &str) -> Result<(), Refusal> {
        (self.changed, self.joined) = (true, None);
        self.edit.name(part, name).map_err(failed)
    }

    /// Gives a symbol a number wherever it has none, by the rules of the project.
    fn number(&mut self, page: usize, node: NodeId) -> Result<(), Refusal> {
        (self.changed, self.joined) = (true, None);
        self.edit.number_symbols(page, &[node], Renumber::New).map_err(failed)?;
        Ok(())
    }

    pub(super) fn show_part(&mut self, t: Thing, full: bool) -> Result<String, Refusal> {
        let i = self.part_at(t)?;
        let design = self.edit.design();
        let p = &design.parts[i];
        let name = design.reference_with_unit(p);
        let name = if name.is_empty() { "a part without a reference".to_owned() } else { name };
        if !full {
            return Ok(name);
        }
        let s = design.symbol(p);
        let grid = self.grid(p.sheet);
        let (rot, mirror) = standing(s.turn);
        let [x0, y0, x1, y1] = grid.box_of(&extent(design, i, true)).map(short);
        let mut out = format!(
            "{name} {} at {}, rot {}{}, box [{x0},{y0}]..[{x1},{y1}]",
            unescape(&p.value),
            grid.shown(s.at),
            rot * 90,
            if mirror { ", mirrored" } else { "" },
        );
        for more in [s.lib_id.as_str(), s.field("Footprint").unwrap_or("")] {
            if !more.is_empty() {
                out += &format!(", {more}");
            }
        }
        if design.sheets.len() > 1 {
            out += &format!(", on {}", shown_sheet(design, p.sheet));
        }
        let pins = self.pins_of(i);
        if pins.len() > 100 {
            return Ok(format!("{out}, {}", many(pins.len(), "pin")));
        }
        let nets: Vec<String> = pins
            .iter()
            .map(|p| Ok(format!("{} {}", pin_title(p), self.net_of(p)?)))
            .collect::<Result<_, Refusal>>()?;
        Ok(format!("{out}; pins: {}", nets.join(", ")))
    }

    // ---- pins ------------------------------------------------------------------------------

    pub(super) fn pins_of(&self, i: usize) -> Vec<PinAt> {
        let design = self.edit.design();
        let p = &design.parts[i];
        let turn = design.symbol(p).turn;
        let pins = design.pins(p).map(|q| PinAt {
            sheet: p.sheet,
            item: Item::Pin { part: i as u32, pin: q.index as u32 },
            at: q.at,
            // The angle is that from its end to the body, with y up as in the library.
            out: turn.apply(match q.pin.angle {
                90 => pt(0, STEP),
                180 => pt(STEP, 0),
                270 => pt(0, -STEP),
                _ => pt(-STEP, 0),
            }),
            owner: p.reference.clone(),
            number: q.pin.number.clone(),
            name: q.name.to_owned(),
            kind: q.kind.name(),
        });
        pins.collect()
    }

    /// The pins of a sheet's box, which are on the sheet above it.
    pub(super) fn sheet_pins(&self, s: usize) -> Vec<PinAt> {
        let design = self.edit.design();
        let Some((above, i)) = design.sheets[s].parent else { return Vec::new() };
        let sheet = &design.page(above).sheets[i];
        let pins = sheet.pins.iter().enumerate().map(|(k, p)| {
            let (from, to) = (p.at - sheet.at, sheet.at + sheet.size - p.at);
            let sides =
                [(from.x, pt(-STEP, 0)), (to.x, pt(STEP, 0)), (from.y, pt(0, -STEP)), (to.y, pt(0, STEP))];
            let near = sides.into_iter().min_by_key(|(d, _)| d.abs());
            PinAt {
                sheet: above,
                item: Item::SheetPin { sheet: i as u32, pin: k as u32 },
                at: p.at,
                out: near.map_or(pt(STEP, 0), |n| n.1),
                owner: shown_sheet(design, s),
                number: String::new(),
                name: unescape(&p.name),
                kind: "sheet",
            }
        });
        pins.collect()
    }

    pub(super) fn pin(&mut self, t: Thing) -> Result<PinAt, Refusal> {
        match self.keys[t.id as usize].clone() {
            Key::Pin(path, node, pin) => {
                let sheet = self.sheet_at(path)?;
                let i = self.part_of(sheet, node)?;
                let is_it = |p: &PinAt| p.item == Item::Pin { part: i as u32, pin };
                self.pins_of(i).into_iter().find(is_it).map_or_else(gone, Ok)
            }
            Key::Item(path, node) => {
                let sheet = self.sheet_at(path)?;
                let design = self.edit.design();
                let below = (0..design.sheets.len())
                    .filter(|&s| design.sheets[s].parent.is_some_and(|(p, _)| p == sheet));
                let mut all = below.flat_map(|s| self.sheet_pins(s));
                let is_it = |p: &PinAt| match p.item {
                    Item::SheetPin { sheet: s, pin } => {
                        design.page(sheet).sheets[s as usize].pins[pin as usize].node == node
                    }
                    _ => false,
                };
                all.find(is_it).map_or_else(gone, Ok)
            }
            _ => gone(),
        }
    }

    /// A pin by its number, or by its name if only one has that. It can be on another unit.
    fn pin_named(&self, i: usize, name: &str) -> Result<PinAt, Refusal> {
        let mut units = self.units(i);
        units.retain(|&u| u != i);
        units.insert(0, i);
        let pins: Vec<PinAt> = units.iter().flat_map(|&u| self.pins_of(u)).collect();
        if let Some(p) = pins.iter().find(|p| p.number.eq_ignore_ascii_case(name)) {
            return Ok(p.clone());
        }
        let wanted = plain(name).to_lowercase();
        let mut named: Vec<&PinAt> =
            pins.iter().filter(|p| plain(&p.name).to_lowercase() == wanted).collect();
        named.dedup_by_key(|p| &p.number);
        let part = &self.edit.design().parts[i].reference;
        match named.as_slice() {
            [p] => Ok((*p).clone()),
            [] => {
                let mut all: Vec<String> = pins.iter().map(pin_title).collect();
                let more = if all.len() > 60 { ", and more" } else { "" };
                all.truncate(60);
                refuse(format!("{part} has no pin {name}"), format!("it has {}{more}", all.join(", ")))
            }
            _ => {
                let numbers: Vec<&str> = named.iter().map(|p| p.number.as_str()).collect();
                refuse(
                    format!("{part} has {} pins {name}, {}", named.len(), numbers.join(" ")),
                    format!("give a number, or take all with .pins(\"{name}\")"),
                )
            }
        }
    }

    pub(super) fn of_pin(&mut self, t: Thing, mut c: Call) -> Result<Datum, Refusal> {
        let p = self.pin(t)?;
        let grid = self.grid(p.sheet);
        Ok(match c.word() {
            "at" => grid.datum(p.at),
            "out" => numbers([p.out.x, -p.out.y].map(|v| f64::from(v / STEP))),
            "number" => text(&p.number),
            "kind" => text(p.kind),
            "part" => match part_of(&p) {
                Some(i) => self.part_thing(i),
                None => return refuse("this pin is on the box of a sheet", "take a pin of a part"),
            },
            "nc" => {
                let page = self.edit.design().page(p.sheet);
                let old: Vec<NodeId> =
                    page.no_connects.iter().filter(|m| m.at == p.at).map(|m| m.node).collect();
                if c.is_bare() {
                    return Ok(Datum::Bool(!old.is_empty()));
                }
                let on = c.flag("on").unwrap_or(true);
                if on && old.is_empty() {
                    self.cross(&p)?;
                } else if !on && !old.is_empty() {
                    let page = self.edit.design().sheets[p.sheet].page;
                    self.change(page).delete(&old).map_err(failed)?;
                }
                Datum::Thing(t)
            }
            _ => {
                let joined = self.joined()?;
                match joined.of.get(&(p.sheet, p.item)).copied() {
                    Some(n) => self.net_things(vec![n]),
                    None => return refuse(format!("{} is on no net", pin_name(&p)), "connect it first"),
                }
            }
        })
    }

    /// Marks a pin as one that stays open.
    pub(super) fn cross(&mut self, p: &PinAt) -> Result<(), Refusal> {
        let page = self.edit.design().sheets[p.sheet].page;
        let at = draw::xy(p.at);
        self.change(page).add(&format!("(no_connect (at {at}))")).map_err(failed)?;
        Ok(())
    }

    pub(super) fn show_pin(&mut self, t: Thing, full: bool) -> Result<String, Refusal> {
        let p = self.pin(t)?;
        let name = pin_name(&p);
        if !full {
            return Ok(name);
        }
        let way = match (p.out.x.signum(), p.out.y.signum()) {
            (1, _) => "right",
            (-1, _) => "left",
            (_, -1) => "up",
            _ => "down",
        };
        let title = plain(&p.name);
        let title = if title.is_empty() || title == p.number { String::new() } else { format!(" {title}") };
        let at = self.grid(p.sheet).shown(p.at);
        let title = if p.number.is_empty() { String::new() } else { title };
        Ok(format!("{name}{title} {} at {at}, points {way}, net {}", p.kind, self.net_of(&p)?))
    }

    // ---- new parts -------------------------------------------------------------------------

    fn library(&mut self, name: &str) -> Result<&ecad_library::SymbolLibrary, Refusal> {
        if !self.known.contains_key(name) {
            let libraries = self.libraries();
            let same = |l: &&ecad_library::Library| l.name.eq_ignore_ascii_case(name) && !l.disabled;
            let Some(library) = libraries.symbols.iter().find(same) else {
                let near = nearest(name, libraries.symbols.iter().map(|l| l.name.as_str()));
                let fix = near
                    .map_or("search with symbols(\"*R*\")".to_owned(), |n| format!("did you mean \"{n}\"?"));
                return refuse(format!("there is no library {name}"), fix);
            };
            let read = library.read_symbols();
            let read = read.map_err(|e| (e.to_string(), "use another library".to_owned()))?;
            self.known.insert(name.to_owned(), read);
        }
        Ok(&self.known[name])
    }

    fn libraries(&mut self) -> &Libraries {
        let design = self.edit.design();
        self.libraries.get_or_insert_with(|| Libraries::for_project(folder(design)))
    }

    fn symbols(&mut self, pattern: &str) -> Datum {
        let libraries = self.libraries().symbols.iter().filter(|l| !l.disabled);
        let names: Vec<String> = libraries.map(|l| l.name.clone()).collect();
        let mut out = Vec::new();
        for name in names {
            // One library that cannot be read does not hide the others.
            let Ok(library) = self.library(&name) else { continue };
            out.extend(
                library.names().map(|n| format!("{name}:{}", unescape(n))).filter(|id| fits(pattern, id)),
            );
        }
        list(out.into_iter().map(text))
    }

    fn new_part(&mut self, mut c: Call) -> Result<Datum, Refusal> {
        let id = c.text("symbol").unwrap_or_default();
        let Some((library, name)) = id.split_once(':') else {
            return refuse(
                format!("{id} has no library"),
                format!("write \"Library:Name\", search with symbols(\"*{id}*\")"),
            );
        };
        let known = self.library(library)?;
        let source = known.symbol(name);
        let info = known.info(name);
        let (Ok(source), Ok(info)) = (source, info) else {
            let names: Vec<String> = known.names().map(unescape).collect();
            let near = nearest(name, names.iter().map(String::as_str));
            let fix = near.map_or(format!("search with symbols(\"*{name}*\")"), |n| {
                format!("did you mean \"{library}:{n}\"?")
            });
            return refuse(format!("the library {library} has no {name}"), fix);
        };
        let unit = c.num("unit").unwrap_or(1.0);
        if unit.fract() != 0.0 || unit < 1.0 || unit > f64::from(info.units) {
            return refuse(format!("{name} has no unit {}", short(unit)), format!("it has {}", info.units));
        }
        let unit = unit as u32;
        let sheet = self.here()?;
        let wanted = c.text("ref").unwrap_or_else(|| {
            format!("{}?", info.reference.trim_end_matches(|c: char| c.is_ascii_digit() || c == '?'))
        });
        // Another unit of a part that is there already keeps its name.
        let design = self.edit.design();
        let same = design.parts.iter().filter(|p| p.reference == wanted);
        let mut same = same.map(|p| (p.unit, design.symbol(p).lib_id.clone())).peekable();
        let is_unit = info.units > 1 && same.peek().is_some();
        let same: Vec<(u32, String)> = same.collect();
        if is_unit && same.iter().any(|(u, other)| *u == unit || *other != id) {
            return refuse(
                format!("{wanted} has a unit {unit} already, or is another part"),
                "give the number of a unit that is missing with unit=",
            );
        }
        let Some(at) = self.point(&mut c, sheet, None)? else {
            return refuse("a new part needs a place", c.usage());
        };
        let quarters = quarters(c.num("rot").unwrap_or(0.0))?;
        let mirror = c.flag("mirror").unwrap_or(false);
        let stand = Stand { sheet, at, quarters, mirror };
        let node = self.put_symbol(&source.doc, &id, unit, stand, &wanted, is_unit)?;
        let page = self.edit.design().sheets[sheet].page;
        for (field, value) in [("Value", c.text("value")), ("Footprint", c.text("footprint"))] {
            if let Some(v) = value {
                self.change(page).set_field(node, field, &v).map_err(failed)?;
            }
        }
        self.number(page, node)?;
        Ok(self.item(PART, sheet, node))
    }

    /// Adds a symbol and gives it a reference on each sheet that shows the page.
    fn put_symbol(
        &mut self,
        source: &ecad_sexpr::Doc,
        id: &str,
        unit: u32,
        stand: Stand,
        wanted: &str,
        is_unit: bool,
    ) -> Result<NodeId, Refusal> {
        let Stand { sheet, at, quarters, mirror } = stand;
        let page = self.design().sheets[sheet].page;
        let design = self.edit.design();
        let letters = if is_unit { wanted } else { checked(design, wanted, &[])? };
        let free = format!("{letters}?");
        let mut e = self.change(page);
        let node = e.add_symbol(source, id, at, unit).map_err(failed)?;
        if mirror {
            e.mirror(&[node], at, Mirror::LeftRight).map_err(failed)?;
        }
        for _ in 0..quarters {
            e.rotate(&[node], at, true).map_err(failed)?;
        }
        // Every sheet with this page gets a part of its own, which is numbered later.
        let design = self.design();
        let is_new = |&i: &usize| {
            let p = &design.parts[i];
            design.sheets[p.sheet].page == page && design.symbol(p).node == node
        };
        let new: Vec<usize> = (0..design.parts.len()).filter(is_new).collect();
        for (k, part) in new.into_iter().enumerate() {
            self.name(part, if k == 0 || is_unit { wanted } else { &free })?;
        }
        self.untidy.insert(page);
        self.added.entry(page).or_default().push(node);
        Ok(node)
    }

    fn new_power(&mut self, mut c: Call) -> Result<Datum, Refusal> {
        let name = c.text("name").unwrap_or_default();
        let rot = c.num("rot").map(quarters).transpose()?;
        let sheet = self.here()?;
        let mut places = Vec::new();
        std::mem::take(&mut c.rest).into_iter().for_each(|d| spread(d, &mut places));
        if places.is_empty() {
            return refuse("a power symbol needs a place", "give pins or points, power(\"GND\",u.pin(4))");
        }
        let is_ground = ["GND", "VSS", "VEE", "EARTH"].iter().any(|g| name.to_uppercase().contains(g));
        let own = self.library("power").ok().and_then(|l| l.symbol(&name).ok());
        let (source, id) = match own {
            Some(s) => (s.doc, format!("power:{name}")),
            None => {
                let (symbol, id) = if is_ground { (GROUND, "power:GND") } else { (SUPPLY, "power:VCC") };
                let text = format!("(kicad_symbol_lib (version 20220914) {symbol})");
                (ecad_sexpr::Doc::parse(text).map_err(|e| failed(e.into()))?, id.to_owned())
            }
        };
        let mut nodes = Vec::new();
        for d in &places {
            let (at, out) = self.spot(d, sheet)?;
            // It goes on the way the pin points.
            let turned = out.map(|o| {
                let up = [pt(0, -STEP), pt(-STEP, 0), pt(0, STEP), pt(STEP, 0)];
                let k = up.iter().position(|u| *u == o).unwrap_or(0) as u32;
                if is_ground { (k + 2) % 4 } else { k }
            });
            let stand = Stand { sheet, at, quarters: rot.or(turned).unwrap_or(0), mirror: false };
            let node = self.put_symbol(&source, &id, 1, stand, "#PWR?", false)?;
            let page = self.edit.design().sheets[sheet].page;
            self.change(page).set_field(node, "Value", &name).map_err(failed)?;
            self.number(page, node)?;
            nodes.push((sheet, node));
        }
        Ok(one_or_list(self.items(PART, nodes)))
    }
}

/// A list with one thing becomes that thing.
pub(super) fn one_or_list(d: Datum) -> Datum {
    match d {
        Datum::List(mut l) if l.len() == 1 => l.remove(0),
        d => d,
    }
}

/// Places in lists of places. A list of two numbers is one place.
pub(super) fn spread(d: Datum, out: &mut Vec<Datum>) {
    match d {
        Datum::List(l) if pair(&l).is_none() => l.into_iter().for_each(|d| spread(d, out)),
        Datum::None => {}
        d => out.push(d),
    }
}

pub(super) fn part_of(p: &PinAt) -> Option<usize> {
    match p.item {
        Item::Pin { part, .. } => Some(part as usize),
        _ => None,
    }
}

/// Whether a part can have this reference, `R7` or `R?` for any number. Gives its letters. `own`
/// are the units of the part itself.
fn checked<'a>(design: &Design, wanted: &'a str, own: &[usize]) -> Result<&'a str, Refusal> {
    let letters = wanted.trim_end_matches(|c: char| c.is_ascii_digit() || c == '?');
    if letters.is_empty() {
        return refuse(
            format!("{wanted} is no reference"),
            "write letters and a number, such as \"R1\" or \"R?\"",
        );
    }
    let is_other = |(i, p): (usize, &Part)| p.reference == wanted && !own.contains(&i);
    if !wanted.ends_with('?') && design.parts.iter().enumerate().any(is_other) {
        return refuse(
            format!("{wanted} is taken"),
            format!("write \"{letters}?\" for the next free number"),
        );
    }
    Ok(letters)
}

/// The turn as quarters to the left, after a mirroring from left to right.
fn standing(turn: Turn) -> (u32, bool) {
    let mirror = turn.is_mirrored();
    let start = Turn::new(0, mirror.then_some(Mirror::LeftRight));
    let same = |q: &u32| start.then(Turn::new(*q as i32 * 90, None)) == turn;
    ((0..4).find(same).unwrap_or(0), mirror)
}

fn quarters(deg: f64) -> Result<u32, Refusal> {
    let q = deg.rem_euclid(360.0) / 90.0;
    if (q - q.round()).abs() > 1e-6 {
        return refuse(format!("a symbol cannot stand at {} degrees", short(deg)), "use 0, 90, 180 or 270");
    }
    Ok(q.round() as u32 % 4)
}

/// A pin's name without the marks for a line above it.
pub(super) fn plain(name: &str) -> String {
    let name = unescape(name);
    if name == "~" { String::new() } else { name.replace("~{", "").replace('}', "") }
}

pub(super) fn pin_name(p: &PinAt) -> String {
    let own = if p.number.is_empty() { plain(&p.name) } else { p.number.clone() };
    format!("{}.{own}", p.owner)
}

/// `3 SDA`
fn pin_title(p: &PinAt) -> String {
    let name = plain(&p.name);
    if name.is_empty() || name == p.number { p.number.clone() } else { format!("{} {name}", p.number) }
}

/// The box around the body of a part, or also around its pins.
pub(super) fn extent(design: &Design, i: usize, with_pins: bool) -> Rect {
    let p = &design.parts[i];
    let s = design.symbol(p);
    let mut own = Rect::EMPTY;
    if let Some(lib) = design.page(p.sheet).lib(s) {
        for d in &lib.drawings {
            let here = (d.unit == 0 || d.unit == p.unit) && (d.body == 0 || d.body == s.body);
            if let (true, false, DrawingKind::Figure(f)) = (here, d.private, &d.kind) {
                own = own.union(bounds(&f.geometry));
            }
        }
    }
    let turned = |q: Pt| s.at + s.turn.apply(q);
    let mut all = if own.is_empty() { own } else { Rect::of([turned(own.min), turned(own.max)]) };
    let pins: Vec<Pt> = design.pins(p).map(|q| q.at).collect();
    if with_pins || all.is_empty() {
        all = all.union(Rect::of(pins));
    }
    if all.is_empty() { Rect::of([s.at]) } else { all }
}

/// Parts whose bodies cover each other.
fn overlaps(design: &Design) -> Vec<[usize; 2]> {
    let mut out = Vec::new();
    for sheet in &design.sheets {
        let real = |i: &usize| !design.parts[*i].reference.starts_with('#');
        let all = sheet.parts.clone().filter(real);
        let boxes: Vec<(usize, Rect)> = all.map(|i| (i, extent(design, i, false))).collect();
        for (k, (i, a)) in boxes.iter().enumerate() {
            for (j, b) in &boxes[k + 1..] {
                let over = a.min.x < b.max.x && b.min.x < a.max.x && a.min.y < b.max.y && b.min.y < a.max.y;
                if over {
                    let mut pair = [*i, *j];
                    pair.sort_by_cached_key(|&i| by_number(&design.parts[i].reference));
                    out.push(pair);
                }
            }
        }
    }
    out
}
