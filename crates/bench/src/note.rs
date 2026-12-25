//! What a person should look at.

use crate::cell::LEAST;
use crate::element::{Curve, Does};
use crate::heat::resistor_watts;
use crate::{Bench, Grade, State, Work, amps, three};
use ecad_board::NetId;
use ecad_roles::Kind;

/// Something that looks wrong, or close to it.
#[derive(Clone, PartialEq, Debug)]
pub struct Note {
    pub part: Option<u32>,
    pub net: Option<NetId>,
    /// Whether it already happens in normal use.
    pub is_bad: bool,
    /// One sentence.
    pub text: String,
}

/// From here on a part is too hot, in °C.
const HOT: f64 = 110.0;

impl Bench<'_> {
    /// Compares what was found with what parts can take. The worst first.
    /// `charging` is the state with the chargers at work, if there are any.
    pub fn notes(&self, normal: &State, most: &State, charging: Option<&State>) -> Vec<Note> {
        let view = self.view();
        let mut out: Vec<Note> = Vec::new();
        for c in &self.conflicts {
            let (part, net) = (view.name(c.part), view.net_name(c.net));
            let who = if c.by_resistors { "its resistors set" } else { "its name says" };
            let text = format!(
                "{part} feeds {net}, but {who} {} V. Taken as {} V here.",
                three(c.made),
                three(c.named)
            );
            out.push(Note { part: Some(c.part), net: Some(c.net), is_bad: true, text });
        }
        for &(part, net) in &self.off {
            let (name, made) = (view.name(part), view.net_name(net));
            let text = format!(
                "{name} is off, as its enable pin is at ground. {made} has no power from it."
            );
            out.push(Note { part: Some(part), net: Some(net), is_bad: true, text });
        }
        for (state, work) in [(normal, Work::Normal), (most, Work::Most)] {
            let when = if work == Work::Normal { "" } else { " when all chips take their most" };
            let mut add = |part: Option<u32>, net: Option<NetId>, text: String| {
                let is_known = out.iter().any(|n| n.part == part && n.net == net);
                if !is_known {
                    out.push(Note {
                        part,
                        net,
                        is_bad: work == Work::Normal,
                        text: format!("{text}{when}."),
                    });
                }
            };
            for s in self.supplies(state) {
                let Some(wanted) = s.wanted.filter(|w| w.abs() > 0.5) else { continue };
                let part = s.volts / wanted;
                if part < LEAST && !s.from.is_empty() {
                    let name = view.net_name(s.net);
                    let text = format!(
                        "{name} has only {} V instead of {} V",
                        three(s.volts),
                        three(wanted)
                    );
                    add(None, Some(s.net), text);
                }
            }
            for part in 0..self.parts.len() as u32 {
                let watts = state.watts[part as usize];
                let name = view.name(part);
                let celsius = self.celsius(state, part);
                // What chips take is only typical, too little to call them too hot.
                let is_load = self
                    .elements
                    .iter()
                    .any(|e| e.part == part && matches!(e.does, Does::Load { .. }));
                if view.part_kind(part) == Kind::Resistor {
                    let rating = resistor_watts(&view.footprint(part).lib_id);
                    if let Some(rating) = rating.filter(|&r| watts > r) {
                        let text = format!(
                            "{name} turns {} into heat, and its size can take {}",
                            self::watts(watts),
                            self::watts(rating)
                        );
                        add(Some(part), None, text);
                    }
                } else if celsius > HOT
                    && !is_load
                    && self.parts[part as usize].grade != Grade::Guess
                {
                    let text = format!(
                        "{name} gets about {celsius:.0} °C warm, from {}",
                        self::watts(watts)
                    );
                    add(Some(part), None, text);
                }
            }
            for (e, flows) in self.elements.iter().zip(&state.amps) {
                let (first, second) = (flows[0].abs(), flows.get(1).map_or(0.0, |a| a.abs()));
                match e.does {
                    Does::Linear { .. } | Does::Switching { .. } => {
                        let rating = ecad_intent::regulator_amps(view.footprint(e.part));
                        if let Some(rating) = rating.filter(|&r| second > r) {
                            let text = format!(
                                "{} has to give {}, and it can give {}",
                                view.name(e.part),
                                amps(second),
                                amps(rating)
                            );
                            add(Some(e.part), None, text);
                        }
                    }
                    Does::Diode(Curve::Light(_)) if first > 0.03 => {
                        add(
                            Some(e.part),
                            None,
                            format!(
                                "{} gets {}, which is a lot for a light",
                                view.name(e.part),
                                amps(first)
                            ),
                        );
                    }
                    Does::Resistor { .. } if view.part(e.part).kind == Kind::Fuse => {
                        let rating = ecad_intent::fuse_amps(view.footprint(e.part));
                        if let Some(rating) = rating.filter(|&r| first > r) {
                            let text = format!(
                                "{} carries {}, and is made for {}",
                                view.name(e.part),
                                amps(first),
                                amps(rating)
                            );
                            add(Some(e.part), None, text);
                        }
                    }
                    _ => {}
                }
            }
        }
        // Chargers get slower instead of too hot, which takes time.
        for part in 0..self.parts.len() as u32 {
            let does_charge =
                |e: &crate::Element| e.part == part && matches!(e.does, Does::Charger { .. });
            let Some(state) = charging.filter(|_| self.elements.iter().any(does_charge)) else {
                continue;
            };
            let celsius = self.celsius(state, part);
            if celsius > HOT {
                let text = format!(
                    "{} would get about {celsius:.0} °C warm while it charges, from {}. Most chargers \
                     then charge slower instead.",
                    view.name(part),
                    self::watts(state.watts[part as usize])
                );
                out.push(Note { part: Some(part), net: None, is_bad: false, text });
            }
        }
        for f in self.fades(most).unwrap_or_default() {
            out.push(self.note_of(&f));
        }
        out
    }
}

/// `35 mW`, `1.2 W`.
pub(crate) fn watts(watts: f64) -> String {
    amps(watts).replace('A', "W")
}
