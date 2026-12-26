//! What came onto a board since some moment, to put it into one group.

use crate::board::*;

/// How much of everything a board has.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Counts([usize; 7]);

impl Counts {
    /// How many things there are.
    pub fn sum(&self) -> usize {
        self.0.iter().sum()
    }
}

impl Board {
    pub fn counts(&self) -> Counts {
        Counts([
            self.footprints.len(),
            self.tracks.len(),
            self.vias.len(),
            self.zones.len(),
            self.drawings.len(),
            self.texts.len(),
            self.dimensions.len(),
        ])
    }

    pub fn new_group(&mut self, name: &str) -> usize {
        self.groups.push(name.to_owned());
        self.groups.len() - 1
    }

    /// Puts what is new since then into a group.
    pub fn group_since(&mut self, group: usize, since: &Counts) {
        let [footprints, tracks, vias, zones, drawings, texts, dimensions] = since.0;
        let group = Some(group);
        self.footprints[footprints..].iter_mut().for_each(|i| i.group = group);
        self.tracks[tracks..].iter_mut().for_each(|i| i.group = group);
        self.vias[vias..].iter_mut().for_each(|i| i.group = group);
        self.zones[zones..].iter_mut().for_each(|i| i.group = group);
        self.drawings[drawings..].iter_mut().for_each(|i| i.group = group);
        self.texts[texts..].iter_mut().for_each(|i| i.group = group);
        self.dimensions[dimensions..].iter_mut().for_each(|i| i.group = group);
    }
}

/// Splits a text at the number that is this length in one of the units.
pub fn dimension_format(text: &str, length: f64, units: &[Units]) -> Option<DimensionFormat> {
    let is_number = |c: char| c.is_ascii_digit() || c == '.';
    let mut start = 0;
    while let Some(from) = text[start..].find(is_number).map(|i| i + start) {
        let len = text[from..].find(|c| !is_number(c)).unwrap_or(text.len() - from);
        let number = &text[from..from + len];
        start = from + len;
        let precision = number.split_once('.').map_or(0, |(_, after)| after.len());
        if precision > 5 || number.contains("..") {
            continue;
        }
        let full = if number.starts_with('.') { format!("0{number}") } else { number.to_owned() };
        for unit in units {
            let one = match unit {
                Units::Inch => 25.4e6,
                Units::Mils => 25.4e3,
                _ => 1e6,
            };
            if format!("{:.precision$}", length / one) == full {
                return Some(DimensionFormat {
                    prefix: text[..from].to_owned(),
                    suffix: text[start..].to_owned(),
                    units: *unit,
                    units_style: UnitsStyle::None,
                    precision,
                    instead: None,
                    trim_zeroes: false,
                });
            }
        }
    }
    None
}
