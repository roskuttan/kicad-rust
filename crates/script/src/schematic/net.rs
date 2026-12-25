//! Nets, and pins that are on none.

use super::part::{part_of, pin_name};
use super::*;

impl SheetWorld<'_, '_> {
    pub(super) fn net_words(&mut self, mut c: Call) -> Result<Datum, Refusal> {
        match c.word() {
            "net" => {
                let n = self.net_named(Datum::Text(c.text("name").unwrap_or_default().into()))?;
                Ok(self.net_things(vec![n]))
            }
            "nets" => {
                let pattern = c.text("pattern");
                let all = self.joined()?.nets.all.iter().enumerate();
                // Pins that nothing touches are no nets that people think of.
                let named = all.filter(|(_, n)| !n.name.starts_with("unconnected-"));
                let found =
                    named.filter(|(_, n)| pattern.as_ref().is_none_or(|p| fits(p, &unescape(&n.name))));
                let found: Vec<usize> = found.map(|(i, _)| i).collect();
                let names: Vec<String> = found.iter().map(|&i| self.net_title(i)).collect();
                Ok(list(names.into_iter().map(|n| self.thing(NET, Key::Net(n)))))
            }
            "wires" => match c.take("net") {
                Some(d) => {
                    let n = self.net_named(d)?;
                    self.wires_on(n)
                }
                None => {
                    let s = self.here()?;
                    let all = self.edit.design().page(s).lines.iter().map(|l| (s, l.node)).collect();
                    Ok(self.items(WIRE, all))
                }
            },
            _ => {
                let all = self.open_pins(None)?;
                Ok(self.pin_things(all))
            }
        }
    }

    /// The full name, as the file writes it.
    fn net_title(&self, i: usize) -> String {
        self.joined.as_ref().map_or(String::new(), |j| j.nets.all[i].name.clone())
    }

    /// One net by itself, several as a list. [`SheetWorld::joined`] must be up to date.
    pub(super) fn net_things(&mut self, all: Vec<usize>) -> Datum {
        let names: Vec<String> = all.iter().map(|&i| self.net_title(i)).collect();
        let nets = list(names.into_iter().map(|n| self.thing(NET, Key::Net(n))));
        part::one_or_list(nets)
    }

    /// A net by its full name, or by that of a label on this sheet, or on only one other.
    pub(super) fn net_named(&mut self, d: Datum) -> Result<usize, Refusal> {
        let (name, exact) = match d {
            Datum::Thing(t) => match self.keys[t.id as usize].clone() {
                Key::Net(name) => (name, true),
                _ => return gone(),
            },
            Datum::Text(t) => (t.to_string(), false),
            _ => return gone(),
        };
        let here = self.here()?;
        let here = unescape(&self.edit.design().sheets[here].name);
        let all = &self.joined()?.nets.all;
        if let Some(i) = all.iter().position(|n| n.name == name) {
            return Ok(i);
        }
        if exact {
            return refuse(
                format!("the net {} is gone", unescape(&name)),
                "look for it again after a change",
            );
        }
        let names: Vec<String> = all.iter().map(|n| unescape(&n.name)).collect();
        let local = format!("{here}{name}");
        if let Some(i) = names.iter().position(|n| *n == name || *n == local) {
            return Ok(i);
        }
        let end = format!("/{name}");
        let ends: Vec<usize> = (0..names.len()).filter(|&i| names[i].ends_with(&end)).collect();
        if let [one] = ends[..] {
            return Ok(one);
        }
        let near = nearest(&name, names.iter().map(String::as_str));
        let near = near.or_else(|| nearest(&local, names.iter().map(String::as_str)));
        let fix = match (ends.as_slice(), near) {
            ([], Some(n)) => format!("did you mean \"{n}\"?"),
            ([], None) => "look at nets(), or name a net with label(name,pin)".to_owned(),
            (all, _) => format!(
                "write one of {}",
                all.iter().map(|&i| names[i].as_str()).collect::<Vec<_>>().join(" ")
            ),
        };
        refuse(format!("there is no net {name}"), fix)
    }

    /// The name of the net that a pin is on, for messages.
    pub(super) fn net_of(&mut self, p: &PinAt) -> Result<String, Refusal> {
        let joined = self.joined()?;
        let net = joined.of.get(&(p.sheet, p.item)).map(|&n| &joined.nets.all[n]);
        Ok(match net {
            Some(n) if n.name.starts_with("unconnected-") => "-".to_owned(),
            Some(n) => unescape(&n.name),
            None => "-".to_owned(),
        })
    }

    pub(super) fn pins_on(&mut self, d: Datum) -> Result<Vec<PinAt>, Refusal> {
        let n = self.net_named(d)?;
        Ok(self.pins_in(n))
    }

    fn pins_in(&self, n: usize) -> Vec<PinAt> {
        let Some(joined) = &self.joined else { return Vec::new() };
        let design = self.edit.design();
        let mut out: Vec<PinAt> = Vec::new();
        for &(sheet, item) in &joined.nets.all[n].items {
            let all = match item {
                Item::Pin { part, .. } => self.pins_of(part as usize),
                Item::SheetPin { sheet: s, .. } => {
                    let below = design.below(sheet, s as usize);
                    below.map_or(Vec::new(), |s| self.sheet_pins(s))
                }
                _ => continue,
            };
            out.extend(all.into_iter().find(|p| p.item == item));
        }
        out.sort_by_cached_key(|p| (crate::board::by_number(&p.owner), crate::board::by_number(&p.number)));
        out
    }

    /// Pins that are alone on their net and have no cross.
    pub(super) fn open_pins(&mut self, sheet: Option<usize>) -> Result<Vec<PinAt>, Refusal> {
        self.joined()?;
        let Some(joined) = &self.joined else { return Ok(Vec::new()) };
        let design = self.edit.design();
        let mut out = Vec::new();
        for (i, n) in joined.nets.all.iter().enumerate() {
            let is_pin = |(_, i): &&(usize, Item)| matches!(i, Item::Pin { .. } | Item::SheetPin { .. });
            let crossed = n.items.iter().any(|(_, i)| matches!(i, Item::NoConnect(_)));
            let mut pins = n.items.iter().filter(is_pin);
            let (Some(first), false) = (pins.next(), crossed || !n.members.is_empty()) else { continue };
            // Pins of one part that stand on each other are connected to nothing else either.
            let place = |&(sheet, item): &(usize, Item)| match item {
                Item::Pin { part, pin } => {
                    design.pin(&design.parts[part as usize], pin as usize).map(|p| (sheet, part, p.at))
                }
                Item::SheetPin { sheet: s, pin } => {
                    let at = design.page(sheet).sheets[s as usize].pins[pin as usize].at;
                    Some((sheet, s, at))
                }
                _ => None,
            };
            if pins.any(|p| place(p) != place(first)) || sheet.is_some_and(|s| s != first.0) {
                continue;
            }
            let own = self.pins_in(i);
            let stays_open = |p: &PinAt| matches!(p.kind, "no_connect" | "free");
            out.extend(own.into_iter().next().filter(|p| !stays_open(p) && !p.owner.starts_with('#')));
        }
        out.sort_by_cached_key(|p| (crate::board::by_number(&p.owner), crate::board::by_number(&p.number)));
        Ok(out)
    }

    fn wires_on(&mut self, n: usize) -> Result<Datum, Refusal> {
        let Some(joined) = &self.joined else { return Ok(list([])) };
        let design = self.edit.design();
        let line = |&(s, i): &(usize, Item)| match i {
            Item::Line(l) => Some((s, design.page(s).lines[l as usize].node)),
            _ => None,
        };
        let all = joined.nets.all[n].items.iter().filter_map(line).collect();
        Ok(self.items(WIRE, all))
    }

    pub(super) fn of_net(&mut self, t: Thing, c: &Call) -> Result<Datum, Refusal> {
        let n = self.net_named(Datum::Thing(t))?;
        Ok(match c.word() {
            "pins" => {
                let all = self.pins_in(n).into_iter().filter(|p| !p.owner.starts_with('#')).collect();
                self.pin_things(all)
            }
            "parts" => {
                let mut all: Vec<usize> = self.pins_in(n).iter().filter_map(part_of).collect();
                all.dedup();
                let design = self.edit.design();
                all.retain(|&i| !design.parts[i].reference.starts_with('#'));
                self.part_things(all)
            }
            "wires" => self.wires_on(n)?,
            "labels" => {
                let Some(joined) = &self.joined else { return Ok(list([])) };
                let design = self.edit.design();
                let label = |&(s, i): &(usize, Item)| match i {
                    Item::Label(l) => Some((s, design.page(s).labels[l as usize].node)),
                    _ => None,
                };
                let all = joined.nets.all[n].items.iter().filter_map(label).collect();
                self.items(LABEL, all)
            }
            _ => text(unescape(&self.net_title(n))),
        })
    }

    pub(super) fn show_net(&mut self, t: Thing, full: bool) -> Result<String, Refusal> {
        let Key::Net(name) = self.keys[t.id as usize].clone() else { return gone() };
        if !full {
            return Ok(unescape(&name));
        }
        let n = self.net_named(Datum::Thing(t))?;
        let pins = self.pins_in(n);
        let mut names: Vec<String> =
            pins.iter().filter(|p| !p.owner.starts_with('#')).map(pin_name).collect();
        let count = names.len();
        let more = if count > 40 { " and more" } else { "" };
        names.truncate(40);
        Ok(format!("{}, {}: {}{more}", unescape(&name), many(count, "pin"), names.join(" ")))
    }
}
