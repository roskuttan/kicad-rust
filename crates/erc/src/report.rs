use crate::facts::{Fact, Facts, full_uuid};
use crate::{Finding, Involved, Kind, Settings, Severity, describe};
use ecad_geom::Pt;
use ecad_schematic::Design;
use std::collections::HashMap;

/// Collects what a check finds.
pub struct Report<'f, 'a> {
    pub facts: &'f Facts<'a>,
    pub settings: &'f Settings,
    pub found: Vec<Finding<Kind>>,
}

impl<'f, 'a> Report<'f, 'a> {
    pub fn new(facts: &'f Facts<'a>, settings: &'f Settings) -> Self {
        Report { facts, settings, found: Vec::new() }
    }

    pub fn design(&self) -> &'a Design {
        self.facts.design
    }

    pub fn wants(&self, kind: Kind) -> bool {
        self.settings.wants(kind)
    }

    /// Adds a finding on a sheet with the usual sentence for its kind.
    pub fn add(&mut self, kind: Kind, sheet: usize, at: Pt, items: Vec<Involved>) {
        self.say(kind, kind.title(), sheet, at, items);
    }

    pub fn say(
        &mut self,
        kind: Kind,
        message: impl Into<String>,
        sheet: usize,
        at: Pt,
        items: Vec<Involved>,
    ) {
        self.rate(kind, self.settings.severity(kind), message, sheet, at, items);
    }

    /// For kinds that are not always as bad.
    pub fn rate(
        &mut self,
        kind: Kind,
        severity: Severity,
        message: impl Into<String>,
        sheet: usize,
        at: Pt,
        items: Vec<Involved>,
    ) {
        if severity == Severity::Ignore {
            return;
        }
        let mut finding = Finding::new(kind, severity, message, at);
        finding.sheet = Some(sheet);
        finding.items = items;
        self.found.push(finding);
    }

    pub fn item(&self, sheet: usize, fact: &Fact) -> Involved {
        Involved {
            node: fact.node,
            // The ones that only keep the order are not in the file.
            uuid: if fact.uuid.starts_with('~') { String::new() } else { fact.uuid.clone() },
            sheet: Some(sheet),
            at: fact.at,
            name: describe::fact(self.design(), sheet, fact),
        }
    }

    pub fn part(&self, part: usize) -> Involved {
        let p = &self.design().parts[part];
        let symbol = self.design().symbol(p);
        Involved {
            node: symbol.node,
            uuid: full_uuid(&symbol.uuid),
            sheet: Some(p.sheet),
            at: symbol.at,
            name: describe::symbol(self.design(), p),
        }
    }
}

/// Some findings are about a page and not about the part, whichever sheet shows it.
pub fn is_of_page(finding: &Finding<Kind>) -> bool {
    use Kind::*;
    let of_part = [Unannotated, ExtraUnits, DuplicateReference, UnitValueMismatch];
    of_part.contains(&finding.kind)
        || (finding.kind == PinNotConnected && finding.message.starts_with("Hierarchical label"))
}

/// Sorts the findings, leaves out those that say the same, and marks those that people excluded.
pub fn finish(
    mut all: Vec<Finding<Kind>>,
    design: &Design,
    settings: &Settings,
) -> Vec<Finding<Kind>> {
    let mut first: HashMap<usize, usize> = HashMap::new();
    for (i, s) in design.sheets.iter().enumerate() {
        first.entry(s.page).or_insert(i);
    }
    for f in all.iter_mut().filter(|f| is_of_page(f)) {
        f.sheet = f.sheet.map(|s| first[&design.sheets[s].page]);
    }
    let ids =
        |f: &Finding<Kind>| -> Vec<String> { f.items.iter().map(|i| i.uuid.clone()).collect() };
    all.sort_by_cached_key(|f| {
        let worst = std::cmp::Reverse(f.severity);
        (f.sheet, worst, f.kind, f.at.x, f.at.y, f.message.clone(), ids(f))
    });
    all.dedup_by(|a, b| {
        let key = |f: &Finding<Kind>| (f.sheet, f.kind, f.severity, f.at);
        key(a) == key(b) && a.message == b.message && ids(a) == ids(b)
    });
    for f in &mut all {
        let is_it = |e: &&crate::settings::Exclusion| {
            let at = ((f.at.x / 100) as i64, (f.at.y / 100) as i64);
            let same = |(id, item): (&String, &Involved)| full_uuid(id) == item.uuid;
            e.key == f.kind.key() && e.at == at && e.items.iter().zip(&f.items).all(same)
        };
        f.excluded = settings.excluded.iter().find(is_it).map(|e| e.comment.clone());
    }
    all
}
