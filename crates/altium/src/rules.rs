//! Design rules as the file has them, and which of them is about what.

use crate::props::Props;
use crate::scope::{Classes, Scope, Subject};
use ecad_geom::Nm;
use ecad_import::board::Connect;

#[derive(Clone, Debug)]
pub struct Rule {
    pub name: String,
    pub kind: String,
    /// 1 wins over all others.
    pub priority: i64,
    pub enabled: bool,
    /// Rules between two things have a query for each.
    pub scopes: [Scope; 2],
    pub queries: [String; 2],
    pub props: Props,
}

/// All rules, the strongest of each kind first.
#[derive(Clone, Debug, Default)]
pub struct RuleBook {
    pub all: Vec<Rule>,
}

/// How a polygon or plane takes in what belongs to its net.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Joint {
    pub connect: Connect,
    pub gap: Nm,
    pub spoke: Nm,
    /// Spokes run at 45 degrees.
    pub turned: bool,
}

impl RuleBook {
    pub fn read(rules: &[Props]) -> RuleBook {
        let mut all: Vec<Rule> = rules
            .iter()
            .map(|p| {
                let queries =
                    ["SCOPE1EXPRESSION", "SCOPE2EXPRESSION"].map(|k| p.text(k).trim().to_owned());
                Rule {
                    name: p.text("NAME").to_owned(),
                    kind: p.text("RULEKIND").to_owned(),
                    priority: p.int("PRIORITY").unwrap_or(1),
                    enabled: p.get("ENABLED").is_none_or(|_| p.yes("ENABLED")),
                    scopes: [0, 1].map(|i| Scope::parse(&queries[i])),
                    queries,
                    props: p.clone(),
                }
            })
            .collect();
        all.sort_by_key(|r| r.priority);
        RuleBook { all }
    }

    pub fn of_kind<'a>(&'a self, kind: &'a str) -> impl DoubleEndedIterator<Item = &'a Rule> + 'a {
        self.all.iter().filter(move |r| r.enabled && r.kind == kind)
    }

    /// The rule for everything without one of its own.
    pub fn usual<'a>(&'a self, kind: &'a str) -> Option<&'a Rule> {
        self.of_kind(kind).find(|r| r.scopes[0].is_all() && r.scopes[1].is_all())
    }

    /// The strongest rule about a thing, whatever the other side of the rule is.
    pub fn about(&self, kind: &str, s: &Subject, c: &Classes) -> Option<&Rule> {
        self.all
            .iter()
            .filter(|r| r.enabled && r.kind == kind)
            .find(|r| r.scopes[0].holds(s, c) == Some(true))
    }

    /// The strongest rule between two things, in either order.
    pub fn between(&self, kind: &str, a: &Subject, b: &Subject, c: &Classes) -> Option<&Rule> {
        self.all.iter().filter(|r| r.enabled && r.kind == kind).find(|r| {
            let both = |a: &Subject, b: &Subject| {
                r.scopes[0].holds(a, c) == Some(true) && r.scopes[1].holds(b, c) == Some(true)
            };
            both(a, b) || both(b, a)
        })
    }
}

impl Rule {
    /// How polygons join vias.
    pub fn via_joint(&self) -> Joint {
        self.joint_of("VIA.")
    }

    /// How polygons join pads with holes (`true`) or without (`false`) under this rule.
    pub fn joint(&self, hole: bool) -> Joint {
        // Newer rules have a setting for each kind of pad.
        self.joint_of(if hole { "THPAD." } else { "SMDPAD." })
    }

    fn joint_of(&self, prefix: &str) -> Joint {
        let p = &self.props;
        let key = |k: &str| {
            let own = format!("{prefix}{k}");
            if p.has(&own) { own } else { k.to_owned() }
        };
        let plane = self.kind == "PlaneConnect";
        let style = if plane { p.text("PLANECONNECTSTYLE") } else { p.text(&key("CONNECTSTYLE")) };
        let connect = match style {
            "Direct" => Connect::Solid,
            "NoConnect" | "None" => Connect::None,
            _ => Connect::Thermal,
        };
        let gap = p.length(&if plane { "RELIEFAIRGAP".to_owned() } else { key("AIRGAPWIDTH") });
        Joint {
            connect,
            gap: gap.unwrap_or(254_000),
            spoke: p.length(&key("RELIEFCONDUCTORWIDTH")).unwrap_or(254_000),
            turned: p.text(&key("POLYGONRELIEFANGLE")).starts_with("45"),
        }
    }

    /// The largest distance a clearance rule asks for between copper areas and other things.
    pub fn polygon_gap(&self) -> Option<Nm> {
        let usual = self.props.length("GAP");
        let own = object_gaps(self.props.text("OBJECTCLEARANCES"));
        let polygons = own.iter().filter(|(a, b, _)| (a == "Poly") != (b == "Poly")).map(|o| o.2);
        // Between a polygon and a track, as this is what most of them are next to.
        let track =
            own.iter().find(|(a, b, _)| a == "Track" && b == "Poly" || a == "Poly" && b == "Track");
        track.map(|t| t.2).or_else(|| polygons.max()).or(usual)
    }
}

/// Distances for pairs of kinds, as `ClearanceObj_Arc-ClearanceObj_Poly:118110;...`.
pub fn object_gaps(text: &str) -> Vec<(String, String, Nm)> {
    let one = |part: &str| {
        let (pair, gap) = part.trim().split_once(':')?;
        let (a, b) = pair.split_once('-')?;
        let name = |s: &str| s.trim().trim_start_matches("ClearanceObj_").to_owned();
        Some((name(a), name(b), crate::props::nm(gap.trim().parse().ok()?)))
    };
    text.split(';').filter_map(one).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scope::What;

    fn book(rules: &[&str]) -> RuleBook {
        RuleBook::read(&rules.iter().map(|r| Props::parse(r.as_bytes())).collect::<Vec<_>>())
    }

    #[test]
    fn the_strongest_rule_wins() {
        let b = book(&[
            "|RULEKIND=Clearance|NAME=all|PRIORITY=3|ENABLED=TRUE|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All|GAP=5mil",
            "|RULEKIND=Clearance|NAME=off|PRIORITY=1|ENABLED=FALSE|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All",
            "|RULEKIND=Clearance|NAME=poly|PRIORITY=2|ENABLED=TRUE|SCOPE1EXPRESSION=InPoly|SCOPE2EXPRESSION=All|GAP=8mil",
        ]);
        let c = Classes::default();
        let polygon = Subject { what: What::Polygon, ..Subject::default() };
        let via = Subject { what: What::Via, ..Subject::default() };
        assert_eq!(b.usual("Clearance").unwrap().name, "all");
        assert_eq!(b.between("Clearance", &via, &polygon, &c).unwrap().name, "poly");
        assert_eq!(b.about("Clearance", &via, &c).unwrap().name, "all");
        assert_eq!(b.usual("Clearance").unwrap().polygon_gap(), Some(127_000));
    }

    #[test]
    fn pads_can_join_in_their_own_way() {
        let b = book(&[
            "|RULEKIND=PolygonConnect|ENABLED=TRUE|THPAD.CONNECTSTYLE=Relief|SMDPAD.CONNECTSTYLE=Direct\
                        |THPAD.AIRGAPWIDTH=10mil|OBJECTCLEARANCES=ClearanceObj_Arc-ClearanceObj_Poly:118110;x",
        ]);
        assert_eq!(b.all[0].joint(true).connect, Connect::Thermal);
        assert_eq!(b.all[0].joint(false).connect, Connect::Solid);
        assert_eq!(b.all[0].joint(true).gap, 254_000);
        assert_eq!(b.all[0].polygon_gap(), Some(300_000));
    }
}
