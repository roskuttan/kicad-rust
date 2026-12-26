//! What data sheets say of the parts of a board, before what is usual for their families.

use crate::known::{self, Limits, Regulator, Way};
use crate::view::{View, is_called};
use ecad_library::facts::{FIELD, Facts, facts_of};
use std::borrow::Cow;

/// What a switch of a regulator loses while it turns, as seconds at full voltage and current. Sheets
/// don't say it. This fits the curves of efficiency of the NCP1597A at three voltages, see the test.
const TURNS: f64 = 2e-8;
/// What the diode takes that some have instead of a second switch, in volts.
const DIODE: f64 = 0.45;

/// What a regulator with a coil loses.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Loss {
    /// What it passes on of the power it takes, but for the rest here.
    pub efficiency: f64,
    /// What its switches resist on average, in ohms, for the current that comes out.
    pub ohms: f64,
    /// What it takes for itself, in amperes.
    pub idle: f64,
    /// The highest part of its input that comes out of one that steps down.
    pub most: f64,
    /// The voltage at its input at which it makes what it should, for one without regulation.
    pub follows: Option<f64>,
    /// What its output resists, in ohms, if it isn't regulated.
    pub holds: f64,
}

/// One of which nothing is known.
pub const USUAL: Loss =
    Loss { efficiency: 0.88, ohms: 0.0, idle: 0.0, most: 0.98, follows: None, holds: 0.0 };

/// From where on something is on, and from where on off again.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Edge {
    pub up: f64,
    pub down: f64,
}

/// When a regulator works, and how much it gives.
#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub struct Works {
    /// The voltage at the pin that turns it on.
    pub enable: Option<Edge>,
    /// That at its input.
    pub input: Option<Edge>,
    /// The most that comes out, in amperes.
    pub most: Option<f64>,
    /// The most that goes through its switch, which is more than comes out of one that steps up.
    pub through: Option<f64>,
}

fn edge(facts: &Facts, up: &str, down: &str) -> Option<Edge> {
    let (up, down) = (facts.usual(up), facts.usual(down));
    // A tenth is about what they have between both.
    let up = up.or_else(|| Some(down? * 1.1))?;
    Some(Edge { up, down: down.unwrap_or(0.9 * up).min(up) })
}

/// The voltage that a linear one loses at any current, and what it resists besides.
fn line(facts: &Facts) -> Option<(f64, Option<f64>)> {
    let points = facts.all("drop").iter();
    let points: Vec<(f64, f64)> =
        points.filter_map(|p| Some((p.at("a")?, p.value()?))).filter(|p| p.0 > 0.0).collect();
    let by = |a: &&(f64, f64), b: &&(f64, f64)| a.0.total_cmp(&b.0);
    match (points.iter().min_by(by), points.iter().max_by(by)) {
        (Some(low), Some(high)) if high.0 > 1.5 * low.0 => {
            let ohms = ((high.1 - low.1) / (high.0 - low.0)).max(0.0);
            Some(((low.1 - ohms * low.0).max(0.0), Some(ohms)))
        }
        // One with a field transistor loses nothing without a current, one with others most of it.
        (Some(only), _) if only.1 < 0.7 => Some((0.02, Some((only.1 - 0.02).max(0.0) / only.0))),
        (Some(only), _) => Some((only.1, None)),
        _ => facts.usual("drop").map(|volts| (volts, None)),
    }
}

impl View<'_> {
    /// What the data sheet of a part says in numbers.
    pub fn facts(&self, part: u32) -> Option<Cow<'static, Facts>> {
        facts_of(self.footprint(part).field(FIELD), &self.names(part))
    }

    /// How a regulator works.
    pub fn regulator(&self, part: u32) -> Option<Regulator> {
        if self.module(part).is_some() {
            return Some(Regulator { way: Way::Switching, feedback: None, drop: None, ohms: None });
        }
        let family = known::regulator(&self.names(part));
        let Some(facts) = self.facts(part) else { return family };
        regulator(&facts, family)
    }

    pub fn limits(&self, part: u32) -> Limits {
        if let Some(own) = self.module(part) {
            return Limits { volts: Some(own.most()), start: Some(own.start()), speed: None };
        }
        let usual = known::limits(&self.names(part));
        let Some(facts) = self.facts(part) else { return usual };
        Limits {
            volts: facts.most("vin").or(usual.volts),
            start: facts.usual("start").filter(|s| *s > 0.0).or(usual.start),
            speed: usual.speed,
        }
    }

    /// How often a regulator with a coil switches, in hertz.
    pub fn switches(&self, part: u32) -> Option<f64> {
        let own = self.facts(part).and_then(|f| f.usual("fsw"));
        own.or_else(|| known::switches(&self.names(part)))
    }

    /// What a regulator with a coil loses that makes one voltage from another.
    pub fn loss(&self, part: u32, takes: f64, makes: f64) -> Loss {
        self.facts(part).map_or(USUAL, |facts| loss(&facts, takes.abs(), makes.abs()))
    }

    /// How much a regulator is made for, in amperes.
    pub fn rating(&self, part: u32) -> Option<f64> {
        if let Some(own) = self.module(part) {
            return Some(own.told.amps);
        }
        let own = self.facts(part).and_then(|f| f.most("iout").or(f.usual("iout")));
        own.or_else(|| ecad_intent::regulator_amps(self.footprint(part)))
    }

    /// What it takes for itself, in amperes: usually, and at most.
    pub fn idle(&self, part: u32) -> Option<(f64, f64)> {
        let facts = self.facts(part)?;
        let usual = facts.usual("iq")?;
        Some((usual, facts.most("iq").unwrap_or(usual).max(usual)))
    }

    /// What the model of a regulator needs and its sheet doesn't say, so that usual figures stand in.
    pub fn untold(&self, part: u32) -> Vec<&'static str> {
        let Some(facts) = self.facts(part) else { return Vec::new() };
        let has = |keys: &[&str]| keys.iter().any(|k| facts.usual(k).is_some());
        let has_enable = self.pads(part).any(|r| is_called(&self.pin(r), &["EN", "ENABLE", "RUN"]));
        let is_linear = facts.way.as_deref() == Some("linear");
        let mut out = Vec::new();
        let mut needs = |is_there: bool, what| {
            if !is_there {
                out.push(what);
            }
        };
        needs(has(&["ilim", "iout"]), "the most it gives");
        needs(has(&["iq"]), "what it takes for itself");
        needs(has(&["start"]), "how fast it starts");
        needs(!has_enable || has(&["en_up", "en_down"]), "when its enable pin turns it on");
        if is_linear {
            needs(has(&["drop"]), "what it loses");
        } else {
            needs(has(&["ron_high", "ron_low", "ron"]), "what its switches resist");
            needs(has(&["fsw"]), "how often it switches");
            needs(has(&["uvlo_up", "uvlo_down"]), "from what input on it works");
        }
        out
    }

    pub fn works(&self, part: u32) -> Works {
        if let Some(own) = self.module(part) {
            let input = own.works().map(|[up, down]| Edge { up, down });
            return Works { input, most: Some(1.5 * own.told.amps), ..Works::default() };
        }
        let Some(facts) = self.facts(part) else { return Works::default() };
        Works {
            enable: edge(&facts, "en_up", "en_down"),
            input: edge(&facts, "uvlo_up", "uvlo_down"),
            // Without a word on its limit it gives a bit more than it is made for.
            most: facts.most("iout").or(facts.usual("iout")).map(|a| 1.3 * a),
            through: facts.usual("ilim"),
        }
    }
}

/// `family`: what is known by the name.
fn regulator(facts: &Facts, family: Option<Regulator>) -> Option<Regulator> {
    let by_family = family.map(|f| f.way);
    let way = match facts.way.as_deref() {
        // Those whose feedback is held against the output say it by their family.
        Some("linear") if by_family == Some(Way::Adjust) => Way::Adjust,
        Some("linear") => Way::Linear,
        Some("buck" | "boost" | "buckboost" | "invert") => Way::Switching,
        Some("chargepump") => by_family?,
        Some("switch") => Way::Switch,
        Some("charger") => Way::Charger,
        // It is something else, whatever its name looks like.
        Some(_) => return None,
        None => by_family?,
    };
    let line = line(facts);
    Some(Regulator {
        way,
        feedback: facts.usual("vfb").or(family.and_then(|f| f.feedback)),
        drop: line.map(|l| l.0).or(family.and_then(|f| f.drop)),
        ohms: line.map_or(family.and_then(|f| f.ohms), |l| l.1),
    })
}

fn loss(facts: &Facts, takes: f64, makes: f64) -> Loss {
    let idle = facts.usual("iq").unwrap_or(0.0);
    let most = facts.usual("duty_max").filter(|d| (0.1..=1.0).contains(d)).unwrap_or(USUAL.most);
    let [high, low, any] = ["ron_high", "ron_low", "ron"].map(|key| facts.usual(key));
    // The part of the time in which its main switch is on, which takes from the input or fills the
    // coil.
    let is_up = makes > takes;
    let (main, other) = match is_up {
        true => (low.or(any).or(high), high.filter(|_| low.is_some())),
        false => (high.or(any).or(low), low.filter(|_| high.is_some())),
    };
    let Some(main) = main.filter(|_| takes > 0.1 && makes > 0.1) else {
        return Loss { idle, most, ..USUAL };
    };
    let on = if is_up { 1.0 - takes / makes } else { makes / takes };
    let hertz = facts.usual("fsw").unwrap_or(5e5);
    // While it turns, a switch has all of the voltage and all of the current. Without a second
    // switch there is a diode.
    let diode = if other.is_none() { DIODE } else { 0.0 };
    let resists = on * main + (1.0 - on) * other.unwrap_or(0.0);
    let (ohms, lost) = match is_up {
        // The coil carries more than comes out.
        true => (resists / (1.0 - on).powi(2), makes * hertz * TURNS / takes + diode / makes),
        false => (resists, takes * hertz * TURNS / makes + diode * (1.0 - on) / makes),
    };
    Loss { efficiency: 1.0 / (1.0 + lost), ohms, idle, most, ..USUAL }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(text: &str) -> Facts {
        text.parse().unwrap()
    }

    #[test]
    fn two_points_make_a_line() {
        let (drop, ohms) = line(&of("drop=0.1@0.1;0.5@0.5")).unwrap();
        assert!(drop.abs() < 1e-9 && (ohms.unwrap() - 1.0).abs() < 1e-9);
        // As an LM1117: 1.1 V at 0.1 A, 1.2 V at 0.8 A.
        let (drop, ohms) = line(&of("drop=1.1@0.1;1.15@0.5;1.2@0.8")).unwrap();
        assert!((drop - 1.0857).abs() < 1e-3 && (ohms.unwrap() - 0.1429).abs() < 1e-3);
        assert_eq!(line(&of("drop=1.2@0.8")), Some((1.2, None)));
        assert_eq!(line(&of("vin=5")), None);
    }

    /// 12 V to 5 V at 3 A and 500 kHz: 95 mΩ and 65 mΩ lose 0.70 W, turning 0.36 W.
    #[test]
    fn losses_follow_from_the_switches() {
        let own = loss(&of("way=buck ron_high=0.095 ron_low=0.065 fsw=5e5 iq=1e-4"), 12.0, 5.0);
        let lost = 9.0 * own.ohms + 15.0 * (1.0 / own.efficiency - 1.0);
        assert!((lost - (9.0 * (0.095 * 5.0 + 0.065 * 7.0) / 12.0 + 0.36)).abs() < 1e-3, "{lost}");
        assert_eq!(own.idle, 1e-4);
        assert_eq!(loss(&of("way=buck"), 12.0, 5.0), USUAL);
        // With a diode, 0.45 V for 7 of 12 parts of the time.
        let own = loss(&of("way=buck ron_high=0.1"), 12.0, 5.0);
        assert!((1.0 / own.efficiency - 1.0 - 0.024 - 0.45 * 7.0 / 12.0 / 5.0).abs() < 1e-9);
    }

    /// Read off the curves in the data sheet, figures 10, 12 and 14. The coil there loses as well.
    #[test]
    fn efficiency_is_that_of_a_real_one() {
        let facts = ecad_library::facts("NCP1597AMNTWG").unwrap();
        for (makes, amps, measured) in [
            (3.3, 1.0, 0.925),
            (3.3, 2.0, 0.89),
            (1.8, 1.0, 0.88),
            (1.8, 2.0, 0.83),
            (1.2, 1.0, 0.85),
            (1.2, 2.0, 0.775),
        ] {
            let own = loss(facts, 5.0, makes);
            let gives = makes * amps;
            let takes = gives / own.efficiency + amps * amps * own.ohms + 5.0 * own.idle;
            assert!((gives / takes - measured).abs() < 0.025, "{makes} V {amps} A: {}", gives / takes);
        }
    }

    #[test]
    fn a_sheet_counts_before_the_family() {
        let family = known::regulator("AMS1117-3.3");
        let own = regulator(&of("way=linear vfb=1.24~1.25~1.26 drop=1.2@0.8"), family).unwrap();
        assert_eq!((own.way, own.feedback, own.drop), (Way::Adjust, Some(1.25), Some(1.2)));
        assert_eq!(regulator(&of("way=opamp"), family), None);
        assert_eq!(regulator(&of("way=buck vfb=0.8"), None).unwrap().way, Way::Switching);
    }
}
