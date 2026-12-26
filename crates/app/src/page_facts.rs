//! What the side panel says about something on a schematic.

use crate::document::{Document, Goal, Target};
use crate::facts::{Facts, Link, Unit, connected, degrees};
use crate::keep;
use crate::pages::{Owner, Pages, What};
use crate::settings::shape_name;
use ecad_arrange::FIELD;
use ecad_board::NetId;
use ecad_scene::Source;
use ecad_schematic::{DrawingKind, Field, Item, LabelKind, Mirror, Part, PinKind, Power, unescape};

impl Document {
    pub(crate) fn page_facts(&self, pages: &Pages, t: Target, unit: Unit) -> Facts {
        match t {
            Target::Part(p) => match pages.owner(p) {
                Owner::Symbol(i) => self.symbol_facts(pages, i, unit),
                Owner::Sheet(i) => self.sheet_facts(pages, i),
                Owner::Label(i) => {
                    let l = &pages.page().labels[i as usize];
                    let kind = match l.kind {
                        LabelKind::Local => "Label",
                        LabelKind::Global => "Global label",
                        LabelKind::Hierarchical => "Label to the sheet above",
                    };
                    let has_shape = l.kind != LabelKind::Local;
                    let rows = has_shape.then(|| ("Shape", shape_name(l.shape).to_owned()));
                    Facts {
                        kind: kind.to_owned(),
                        title: unescape(&l.text),
                        rows: rows.into_iter().collect(),
                        links: self.up(pages, i).into_iter().chain(self.net_link_of(t)).collect(),
                        links_title: "Net".to_owned(),
                        ..Facts::default()
                    }
                }
                Owner::Directive(i) => {
                    let d = &pages.page().directives[i as usize];
                    Facts {
                        kind: "Net class flag".to_owned(),
                        title: d.fields.first().map_or(String::new(), |f| f.value.clone()),
                        fields: fields(pages, &d.fields),
                        ..Facts::default()
                    }
                }
            },
            Target::Net(n) => self.page_net_facts(pages, n),
            Target::Item(i) => {
                let item = *self.item(i);
                let mut facts = self.page_item_facts(pages, item.source, unit);
                if let Some(link) = self.net_link_of(t) {
                    facts.links.insert(0, link);
                }
                facts
            }
        }
    }

    fn net_link_of(&self, t: Target) -> Option<Link> {
        let n = self.net_of(t);
        (n != NetId::NONE).then(|| self.net_link(n))
    }

    /// From a label to the sheet pin that it is on the sheet above.
    fn up(&self, pages: &Pages, label: u32) -> Option<Link> {
        let l = &pages.page().labels[label as usize];
        let (above, symbol) = pages.design.sheets[pages.sheet].parent?;
        let pins = &pages.design.page(above).sheets[symbol].pins;
        let pin = pins.iter().find(|p| l.kind == LabelKind::Hierarchical && p.name == l.text)?;
        Some(Link {
            label: "Sheet above".to_owned(),
            note: pages.sheet_name(above).to_owned(),
            target: Goal::There(above, Source::Node(pin.node)),
        })
    }

    fn symbol_facts(&self, pages: &Pages, i: u32, unit: Unit) -> Facts {
        let page = pages.page();
        let s = pages.symbol(i);
        let part = pages.part(i);
        let lib = page.lib(s);
        let power = lib.is_some_and(|l| l.power != Power::No);
        let (angle, mirror) = s.turn.parts();
        let turn = match mirror {
            None => degrees(angle as f64),
            Some(Mirror::UpsideDown) => format!("{}, upside down", degrees(angle as f64)),
            Some(Mirror::LeftRight) => format!("{}, mirrored", degrees(angle as f64)),
        };
        let yes = |on: bool| {
            if power {
                ""
            } else if on {
                "yes"
            } else {
                "no"
            }
            .to_owned()
        };
        let place = match power || !s.on_board {
            true => String::new(),
            false => keep::words(s.field(FIELD).unwrap_or_default(), unit),
        };
        let mut rows = vec![
            ("Value", unescape(&part.value)),
            ("Symbol", unescape(&s.lib_id)),
            ("X", unit.length(s.at.x as f64)),
            ("Y", unit.length(s.at.y as f64)),
            ("Rotation", turn),
            ("Place", place),
            ("Fitted", yes(!s.dnp)),
            ("In the parts list", yes(s.in_bom)),
            ("On the board", yes(s.on_board)),
        ];
        rows.retain(|r| !r.1.is_empty());
        let has_row = ["Reference", "Value", FIELD];
        let own = |f: &&Field| !has_row.contains(&&*f.name);
        let more: Vec<Field> = s.fields.iter().filter(own).cloned().collect();
        let mut links: Vec<Link> = pages
            .design
            .pins(part)
            .map(|p| {
                let source = Source::Pin { symbol: i, pin: p.index as u32 };
                // Hidden pins are not drawn, but they still have a net.
                let item = self.scene.items.iter().find(|i| i.source == source);
                let net = item.map_or("", |i| self.net_name(i.net));
                Link {
                    label: format!("{}  {}", p.pin.number, plain(p.name)).trim().to_owned(),
                    note: connected(net).to_owned(),
                    target: Goal::There(pages.sheet, source),
                }
            })
            .collect();
        links.sort_by(|a, b| ecad_schematic::natural_order(&a.label, &b.label));
        if power {
            let whole = Target::Part(pages.part_number(Owner::Symbol(i)));
            links = self.net_link_of(whole).into_iter().collect();
        }
        Facts {
            kind: if power { "Power symbol" } else { "Part" }.to_owned(),
            title: match power {
                true => unescape(&part.value),
                false => pages.design.reference_with_unit(part),
            },
            rows,
            fields: own_fields(pages, &more, !power),
            links_title: if power { "Net" } else { "Pins" }.to_owned(),
            links,
        }
    }

    fn sheet_facts(&self, pages: &Pages, i: u32) -> Facts {
        let s = &pages.page().sheets[i as usize];
        let below = pages.below(Owner::Sheet(i));
        let mut links: Vec<Link> = below
            .map(|sheet| Link {
                label: "Open this sheet".to_owned(),
                note: format!("page {}", pages.design.sheets[sheet].number),
                target: Goal::Sheet(sheet),
            })
            .into_iter()
            .collect();
        links.extend(s.pins.iter().map(|p| Link {
            label: unescape(&p.name),
            note: shape_name(p.shape).to_owned(),
            target: Goal::There(pages.sheet, Source::Node(p.node)),
        }));
        let mut rows = vec![("File", s.file.clone())];
        rows.extend(s.dnp.then(|| ("Fitted", "no".to_owned())));
        rows.extend((!s.on_board).then(|| ("On the board", "no".to_owned())));
        Facts {
            kind: "Sheet".to_owned(),
            title: s.name.clone(),
            rows,
            links_title: "Goes to".to_owned(),
            links,
            ..Facts::default()
        }
    }

    fn page_net_facts(&self, pages: &Pages, n: NetId) -> Facts {
        let Some(net) = (n.0 as usize).checked_sub(1).and_then(|i| pages.nets.all.get(i)) else {
            return Facts::default();
        };
        let design = &pages.design;
        let mut links = Vec::new();
        let mut power = 0;
        for &(sheet, item) in &net.items {
            let Item::Pin { part, pin } = item else { continue };
            let part = &design.parts[part as usize];
            if part.reference.starts_with('#') {
                power += 1;
                continue;
            }
            let Some(p) = design.pin(part, pin as usize) else { continue };
            let there = match sheet == pages.sheet {
                true => String::new(),
                false => format!("  {}", pages.sheet_name(sheet)),
            };
            links.push(Link {
                label: format!("{}  {}", part.reference, p.pin.number),
                note: format!("{}{there}", plain(p.name)),
                target: pages.pin_goal(part, pin),
            });
        }
        links.sort_by(|a, b| ecad_schematic::natural_order(&a.label, &b.label));
        let mut sheets: Vec<usize> = net.items.iter().map(|i| i.0).collect();
        sheets.sort_unstable();
        sheets.dedup();
        let mut rows = vec![("Pins", links.len().to_string())];
        rows.extend((power > 0).then(|| ("Power symbols", power.to_string())));
        rows.extend((sheets.len() > 1).then(|| ("Sheets", sheets.len().to_string())));
        rows.extend(
            (!net.members.is_empty()).then(|| ("Nets in it", net.members.len().to_string())),
        );
        Facts {
            kind: if net.members.is_empty() { "Net" } else { "Bus" }.to_owned(),
            title: self.net_name(n).to_owned(),
            rows,
            links_title: "Pins".to_owned(),
            links,
            ..Facts::default()
        }
    }

    fn page_item_facts(&self, pages: &Pages, source: Source, unit: Unit) -> Facts {
        let page = pages.page();
        let titled = |kind: &str, title: String| Facts {
            kind: kind.to_owned(),
            title,
            links_title: "Net".to_owned(),
            ..Facts::default()
        };
        let what = match source {
            Source::Pin { symbol, pin } => {
                let part = pages.part(symbol);
                let Some(p) = pages.design.pin(part, pin as usize) else {
                    return Facts::default();
                };
                let mut rows = vec![("Name", plain(p.name)), ("Kind", kind(p.kind).to_owned())];
                rows.retain(|r| !r.1.is_empty());
                let mut facts = titled("Pin", format!("{} {}", part.reference, p.pin.number));
                facts.rows = rows;
                facts.links_title = "Belongs to".to_owned();
                facts.links = vec![self.part_link(pages, part)];
                return facts;
            }
            Source::Node(n) => pages.what(n),
            _ => None,
        };
        match what {
            Some(What::Line(i)) => {
                let l = &page.lines[i as usize];
                let mut facts =
                    titled(if l.is_bus { "Bus line" } else { "Wire" }, self.net_title(source));
                facts.rows = vec![("Length", unit.length(l.from.distance(l.to).round()))];
                facts
            }
            Some(What::BusEntry(_)) => titled("Way into a bus", self.net_title(source)),
            Some(What::Junction(_)) => titled("Junction", self.net_title(source)),
            Some(What::NoConnect(_)) => titled("Stays unconnected", String::new()),
            Some(What::Field(o, k)) => {
                let field = &pages.parts_of(o).1[k as usize];
                let mut facts = titled(&field.name, value(pages, field, o));
                facts.links_title = "Belongs to".to_owned();
                if let Owner::Symbol(i) = o {
                    facts.links = vec![self.part_link(pages, pages.part(i))];
                }
                facts
            }
            Some(What::SheetPin(sheet, pin)) => {
                let s = &page.sheets[sheet as usize];
                let p = &s.pins[pin as usize];
                let mut facts = titled("Sheet pin", unescape(&p.name));
                facts.rows =
                    vec![("Shape", shape_name(p.shape).to_owned()), ("Sheet", s.name.clone())];
                let below = pages.below(Owner::Sheet(sheet)).and_then(|below| {
                    let labels = &pages.design.page(below).labels;
                    let is_it = |l: &&ecad_schematic::Label| {
                        l.kind == LabelKind::Hierarchical && l.text == p.name
                    };
                    let l = labels.iter().find(is_it)?;
                    Some(Link {
                        label: "Inside the sheet".to_owned(),
                        note: pages.sheet_name(below).to_owned(),
                        target: Goal::There(below, Source::Node(l.node)),
                    })
                });
                facts.links.extend(below);
                facts
            }
            Some(What::Drawing(i)) => {
                let shown = |text: &str| {
                    let text = pages.design.shown(&unescape(text), pages.sheet, &[]);
                    text.split_whitespace().collect::<Vec<_>>().join(" ")
                };
                match &page.drawings[i as usize].kind {
                    DrawingKind::Note(n) => titled("Text", shown(&n.text)),
                    DrawingKind::Box(b) => titled("Text box", shown(&b.text)),
                    DrawingKind::Table(t) => {
                        let rows = t.cells.len() / t.columns.max(1);
                        titled("Table", format!("{} × {rows}", t.columns))
                    }
                    DrawingKind::Figure(_) => titled("Drawing", String::new()),
                    DrawingKind::RuleArea(_) => titled("Rule area", String::new()),
                }
            }
            Some(What::Whole(_)) | None => Facts::default(),
        }
    }

    fn net_title(&self, source: Source) -> String {
        let item = self.scene.items.iter().find(|i| i.source == source);
        item.map_or(String::new(), |i| connected(self.net_name(i.net)).to_owned())
    }

    fn part_link(&self, pages: &Pages, part: &Part) -> Link {
        Link {
            label: pages.design.reference_with_unit(part),
            note: unescape(&part.value),
            target: pages.part_goal(part),
        }
    }
}

/// A pin's name as people read it. `~` is how files say that there is none.
fn plain(name: &str) -> String {
    if name == "~" { String::new() } else { unescape(name) }
}

fn value(pages: &Pages, f: &Field, o: Owner) -> String {
    let text = unescape(&f.value);
    match o {
        Owner::Symbol(i) => {
            let part = pages.part(i);
            match f.name.as_str() {
                "Reference" => pages.design.reference_with_unit(part),
                "Value" => unescape(&part.value),
                _ => {
                    let s = pages.design.symbol(part);
                    pages.design.symbol_value(s, &text, pages.sheet)
                }
            }
        }
        _ => pages.design.shown(&text, pages.sheet, pages.parts_of(o).1),
    }
}

/// The fields that say something, with their names.
fn fields(pages: &Pages, all: &[Field]) -> Vec<(String, String)> {
    own_fields(pages, all, false)
}

/// The same, and with `place` also the footprint if there is none yet.
fn own_fields(pages: &Pages, all: &[Field], place: bool) -> Vec<(String, String)> {
    all.iter()
        .map(|f| (f.name.clone(), pages.design.shown(&unescape(&f.value), pages.sheet, all)))
        .filter(|(n, v)| (place && n == "Footprint") || (!v.trim().is_empty() && v != "~"))
        .collect()
}

fn kind(k: PinKind) -> &'static str {
    match k {
        PinKind::Input => "input",
        PinKind::Output => "output",
        PinKind::Bidirectional => "both ways",
        PinKind::TriState => "three states",
        PinKind::Passive => "passive",
        PinKind::Free => "free",
        PinKind::Unspecified => "not specified",
        PinKind::PowerIn => "power input",
        PinKind::PowerOut => "power output",
        PinKind::OpenCollector => "open collector",
        PinKind::OpenEmitter => "open emitter",
        PinKind::NoConnect => "not connected inside",
    }
}
