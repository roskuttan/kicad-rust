use crate::numbers::pair;
use crate::site::Site;
use crate::{Kind, describe};
use ecad_board::Layer;
use ecad_finding::{Finding, Involved};
use ecad_geom::{Nm, Pt};
use ecad_rules::{Item, Limit};

/// Collects what a check finds.
pub(crate) struct Report<'s, 'a> {
    pub site: &'s Site<'a>,
    pub found: Vec<Finding<Kind>>,
}

/// A number that is smaller or larger than a rule allows.
pub(crate) struct Broken<'l> {
    /// Who says so, for people.
    pub source: &'l str,
    /// Such as `min width`.
    pub name: &'l str,
    pub wanted: Nm,
    pub actual: Nm,
    /// Follows the number, such as ` on F.Cu`.
    pub more: &'l str,
}

impl<'s, 'a> Report<'s, 'a> {
    pub fn new(site: &'s Site<'a>) -> Self {
        Report { site, found: Vec::new() }
    }

    /// Adds a finding and returns it, unless nobody wants to know. `detail` follows the title of
    /// its kind. `limit` is the rule that is broken, if there is one.
    pub fn add(
        &mut self,
        kind: Kind,
        limit: Option<&Limit>,
        detail: &str,
        at: Pt,
        layer: Option<Layer>,
        items: &[Item<'a>],
    ) -> Option<&mut Finding<Kind>> {
        let is_ignored = limit.is_some_and(|l| l.severity() == ecad_rules::Severity::Ignore);
        if is_ignored || !self.site.wants(kind) {
            return None;
        }
        let severity = self.site.severity(kind, limit);
        let title = kind.title();
        let message = if detail.is_empty() { title.to_owned() } else { format!("{title} {detail}") };
        let mut finding = Finding::new(kind, severity, message, at);
        finding.layer = layer.map(Layer::name);
        finding.items = items.iter().filter_map(|i| self.involved(*i)).collect();
        finding.rule = limit.and_then(|l| l.rule).map(|r| r.name.clone());
        self.found.push(finding);
        self.found.last_mut()
    }

    /// The same for a number: `(rule min width 0.2 mm; actual 0.1 mm)`.
    pub fn add_size(
        &mut self,
        kind: Kind,
        limit: &Limit,
        broken: Broken,
        at: Pt,
        layer: Option<Layer>,
        items: &[Item<'a>],
    ) -> Option<&mut Finding<Kind>> {
        let Broken { source, name, wanted, actual, more } = broken;
        let [to_have, is] = pair(wanted, actual);
        let detail = format!("({source} {name} {to_have}; actual {is}{more})");
        let f = self.add(kind, Some(limit), &detail, at, layer, items)?;
        (f.wanted, f.actual) = (Some(wanted), Some(actual));
        Some(f)
    }

    fn involved(&self, item: Item<'a>) -> Option<Involved> {
        let site = self.site;
        Some(Involved {
            node: item.node().or(matches!(item, Item::Board).then(|| site.board.doc.root()))?,
            uuid: site.id(item),
            sheet: None,
            at: describe::place(item),
            name: describe::name(site.board, site.rules, item),
        })
    }
}
