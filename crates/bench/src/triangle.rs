//! Operational amplifiers and comparators by the pins of their symbols, which are called `+` and `-`
//! at all of them. So those work whose names are in no table as well.

use crate::view::View;
use ecad_roles::PadRef;
use ecad_schematic::PinKind;

/// Comparators, by the starts of their names, and how long they take, in nanoseconds.
const COMPARATORS: &str = "LM393 1300 LM2903 1300 LM339 1300 LM2901 1300 LMV393 300 LMV339 300 LMV331 300 TL331 1300 \
    LM311 200 LM211 200 LM111 200 LM319 80 LM397 900 LMV7219 7 LMV7235 45 LMV7239 45 LMV7271 800 LMV7272 800 LMV7275 800 \
    LMV761 200 LMV762 200 TLV3011 6000 TLV3012 6000 TLV3201 40 TLV3202 40 TLV3401 80000 TLV3402 80000 TLV3404 80000 \
    TLV3491 6000 TLV3492 6000 TLV3501 5 TLV3502 5 TLV3601 3 TLV3603 3 TLV3605 1 TLV1701 560 TLV1702 560 TLV1704 560 \
    TLV1805 250 TLV7011 260 TLV7021 260 TLV7031 3000 TLV7041 3000 TLV7211 4000 TLC3702 2700 TLC3704 2700 TLC393 2500 \
    TLC339 2500 TLC372 200 TLC374 200 TS331 210 TS391 1300 TS393 1300 TS3011 8 TS3021 40 TS3022 40 TS861 500 \
    MCP6541 4000 MCP6542 4000 MCP6543 4000 MCP6544 4000 MCP6546 4000 MCP6547 4000 MCP6548 4000 MCP6549 4000 \
    MCP6561 56 MCP6562 56 MCP6564 56 MCP6566 56 MCP6567 56 MCP6569 56 MCP6567 56 LT1011 150 LT1716 3000 LT1719 5 \
    LT1720 5 LT1721 5 LT1711 5 LT1713 5 LTC1440 8000 LTC1540 50000 LTC6702 500 LTC6752 3 LTC6754 2 MAX941 80 MAX942 80 \
    MAX944 80 MAX961 5 MAX962 5 MAX985 450 MAX986 450 MAX987 220 MAX988 220 MAX9021 3000 MAX9022 3000 MAX9024 3000 \
    MAX40 900 ADCMP600 4 ADCMP601 4 ADCMP602 4 ADCMP603 4 ADCMP608 40 ADCMP609 40 AD8561 7 AD8564 7 AD8611 4 AD8612 4 \
    AD790 45 NCS2200 1000 NCS2250 50 NCS3402 40000 NCV2903 1300 NCV2200 1000 KA319 80 KA393 1300 BA10393 1300 CA3290 1300 \
    MIC845 20000 MIC833 20000 ADCMP391 5000 ADCMP392 5000 ADCMP393 5000";

/// Those whose pins look the same and that do something else: they give a current, or have a
/// resistor for their gain inside or beside them.
const OTHERS: [&str; 34] = [
    "CA3080", "LM13600", "LM13700", "AS13704", "OPA660", "OPA860", "OPA861", "INA", "MAX408", "MAX407", "MAX417", "MAX419",
    "AD820", "AD821", "AD841", "AD62", "AD822", "AD842", "AD827", "AD830", "LT610", "LTC610", "LT199", "LTC199", "LT611",
    "LMP860", "LMP864", "TSC", "ZXCT", "NCS21", "MCP6C", "LTC2053", "MAX441", "TPA",
];

/// How long a comparator takes, in seconds. None if it isn't one by its name.
pub(crate) fn delay(names: &str) -> Option<f64> {
    let words = || names.split(|c: char| c.is_whitespace() || matches!(c, '_' | '/' | '(' | ')' | ','));
    let mut table = COMPARATORS.split_whitespace();
    let pairs = std::iter::from_fn(|| Some((table.next()?, table.next()?)));
    let fits = pairs.filter(|(name, _)| words().any(|w| w.starts_with(name)));
    let (_, time) = fits.max_by_key(|p| p.0.len())?;
    Some(time.parse::<f64>().ok()? * 1e-9)
}

/// A pin as its symbol has it, with its name in capitals.
#[derive(Clone, Debug)]
pub(crate) struct Pin {
    pub number: String,
    pub name: String,
    pub kind: Option<PinKind>,
    /// Whether it leads anywhere.
    pub is_used: bool,
}

/// The amplifiers or comparators in one chip, by the places of their pins.
#[derive(Clone, Debug)]
pub(crate) struct Triangles {
    /// Plus, minus and output of each.
    pub places: Vec<[usize; 3]>,
    pub high: usize,
    pub low: usize,
    pub is_comparator: bool,
    /// Whether outputs only pull down.
    pub is_open: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Leg {
    Plus,
    Minus,
    Out,
}

/// Which pins, by number and what they are, belong together: three neighbours do, in almost all
/// packages. In the usual one with four comparators the outputs are at the corners.
fn groups(legs: &[(u32, Leg)]) -> Option<Vec<[usize; 3]>> {
    let find = |own: &[usize]| {
        let one = |leg| own.iter().copied().find(|&i| legs[i].1 == leg);
        Some([one(Leg::Plus)?, one(Leg::Minus)?, one(Leg::Out)?])
    };
    let mut order: Vec<usize> = (0..legs.len()).collect();
    order.sort_by_key(|&i| legs[i].0);
    let near: Option<Vec<_>> =
        if legs.len().is_multiple_of(3) { order.chunks(3).map(find).collect() } else { None };
    near.or_else(|| {
        let at = |n: u32| legs.iter().position(|l| l.0 == n);
        let four = [[2, 4, 5], [1, 6, 7], [14, 8, 9], [13, 10, 11]];
        let all = four.map(|own| find(&[at(own[0])?, at(own[1])?, at(own[2])?]));
        (legs.len() == 12).then(|| all.into_iter().collect())?
    })
}

/// The same for a part of a board.
pub(crate) fn of(v: &View, part: u32) -> Option<Triangles> {
    let pin = |r: PadRef| {
        let pad = v.roles.pad(r);
        let is_used = v.on(v.net(r)).len() > 1;
        Pin { number: pad.number.clone(), name: v.pin(r), kind: pad.pin, is_used }
    };
    let pins: Vec<Pin> = v.by_number(part).into_iter().map(pin).collect();
    find(&v.names(part), &pins)
}

/// The amplifiers or comparators of a chip, if its pins tell of nothing else.
pub(crate) fn find(names: &str, pins: &[Pin]) -> Option<Triangles> {
    let mut words = names.split(|c: char| c.is_whitespace() || matches!(c, '_' | '/' | '(' | ')' | ','));
    if words.any(|w| OTHERS.iter().any(|o| w.starts_with(o))) {
        return None;
    }
    // Something else belongs to these.
    if pins.iter().any(|p| matches!(&*p.name, "RG" | "REF" | "REF1" | "REF2" | "Q")) {
        return None;
    }
    let supply = |names: &[&str]| {
        let own = || (0..pins.len()).filter(|&k| names.contains(&&*pins[k].name));
        own().find(|&k| pins[k].is_used).or_else(|| own().next())
    };
    let high = supply(&["V+", "VS+", "+VS", "VCC", "VDD", "VS", "VCC+", "V_S+"])?;
    let low = supply(&["V-", "VS-", "-VS", "VEE", "VSS", "GND", "VCC-", "V_S-"])?;
    let places = places(pins, false)?;
    let is_open = pins[places[0][2]].kind == Some(PinKind::OpenCollector);
    let is_comparator = is_open || delay(names).is_some();
    Some(Triangles { places, high, low, is_comparator, is_open })
}

/// The places of plus, minus and output of every amplifier. `is_wide`: also with names that other chips
/// use as well.
pub(crate) fn places(pins: &[Pin], is_wide: bool) -> Option<Vec<[usize; 3]>> {
    let mut legs = Vec::new();
    for (k, pin) in pins.iter().enumerate() {
        let is_silent = matches!(pin.kind, Some(PinKind::NoConnect | PinKind::Passive | PinKind::Free));
        let leg = match &*pin.name {
            "VIN+" | "+VIN" | "RS+" if is_wide => Leg::Plus,
            "VIN-" | "-VIN" | "RS-" if is_wide => Leg::Minus,
            "VOUT" if is_wide => Leg::Out,
            "+" | "IN+" | "+IN" => Leg::Plus,
            "-" | "IN-" | "-IN" => Leg::Minus,
            "OUT" => Leg::Out,
            // Its symbol leaves the name of the output away.
            name if (name.is_empty() || name == pin.number) && !is_silent => Leg::Out,
            
            _ => continue,
        };
        legs.push((k, (pin.number.parse::<u32>().unwrap_or(k as u32 + 1), leg)));
    }
    let own: Vec<(u32, Leg)> = legs.iter().map(|l| l.1).collect();
    let places = groups(&own).filter(|g| !g.is_empty())?;
    Some(places.iter().map(|g| g.map(|i| legs[i].0)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neighbours_belong_together() {
        use Leg::{Minus, Out, Plus};
        // LM358, then LM339.
        let two = [(1, Out), (2, Minus), (3, Plus), (5, Plus), (6, Minus), (7, Out)];
        assert_eq!(groups(&two).unwrap(), [[2, 1, 0], [3, 4, 5]]);
        let four = [
            (1, Out), (2, Out), (4, Minus), (5, Plus), (6, Minus), (7, Plus),
            (8, Minus), (9, Plus), (10, Minus), (11, Plus), (13, Out), (14, Out),
        ];
        assert_eq!(groups(&four).unwrap()[0], [3, 2, 1]);
        assert_eq!(groups(&four[..5]), None);
    }

    #[test]
    fn comparators_are_told_by_their_names() {
        assert_eq!(delay("TLV3501AIDBV"), Some(5e-9));
        assert_eq!(delay("LM358"), None);
    }
}
