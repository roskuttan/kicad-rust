//! What the objects in a Gerber file are for, and which part, pad and net they belong to.

use std::fmt::Write;

/// The job of everything drawn with one aperture.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum Function {
    #[default]
    None,
    /// Copper that is itself a part, such as an antenna.
    EtchedComponent,
    Conductor,
    Profile,
    ViaPad,
    NonConductor,
    ComponentPad,
    SmdPad,
    BgaPad,
    ConnectorPad,
    WasherPad,
    HeatsinkPad,
    TestPad,
    GlobalFiducial,
    LocalFiducial,
    CastellatedPad,
    ViaDrill,
    BackDrill,
    CastellatedDrill,
    PressFitDrill,
    PadDrill,
    PadSlot,
    MechanicalDrill,
    MechanicalSlot,
    Filling,
    Capping,
    Covering,
    Plugging,
    Tenting,
    PartMiddle,
    PadsOutline,
    Courtyard,
    Pin,
}

impl Function {
    pub fn name(self) -> &'static str {
        match self {
            Function::None => "",
            Function::EtchedComponent => "EtchedComponent",
            Function::Conductor => "Conductor",
            Function::Profile => "Profile",
            Function::ViaPad => "ViaPad",
            Function::NonConductor => "NonConductor",
            Function::ComponentPad => "ComponentPad",
            Function::SmdPad => "SMDPad,CuDef",
            Function::BgaPad => "BGAPad,CuDef",
            Function::ConnectorPad => "ConnectorPad",
            Function::WasherPad => "WasherPad",
            Function::HeatsinkPad => "HeatsinkPad",
            Function::TestPad => "TestPad",
            Function::GlobalFiducial => "FiducialPad,Global",
            Function::LocalFiducial => "FiducialPad,Local",
            Function::CastellatedPad => "CastellatedPad",
            Function::ViaDrill => "ViaDrill",
            Function::BackDrill => "BackDrill",
            Function::CastellatedDrill => "CastellatedDrill",
            Function::PressFitDrill => "ComponentDrill,PressFit",
            Function::PadDrill | Function::PadSlot => "ComponentDrill",
            Function::MechanicalDrill | Function::MechanicalSlot => "MechanicalDrill",
            Function::Filling => "Other,Filling",
            Function::Capping => "Other,Capping",
            Function::Covering => "Other,Covering",
            Function::Plugging => "Other,Plugging",
            Function::Tenting => "Other,Tenting",
            Function::PartMiddle => "ComponentMain",
            Function::PadsOutline => "ComponentOutline,Footprint",
            Function::Courtyard => "ComponentOutline,Courtyard",
            Function::Pin => "ComponentPin",
        }
    }

    /// Slots are milled, so they must not share an aperture with round holes.
    pub fn is_slot(self) -> bool {
        matches!(self, Function::PadSlot | Function::MechanicalSlot)
    }
}

/// A pad by its part's reference and its number. The pin's name comes from the schematic.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PadName<'a> {
    pub part: &'a str,
    pub number: &'a str,
    pub pin: &'a str,
}

/// Who an object belongs to. The file only mentions what is set.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Owner<'a> {
    pub pad: Option<PadName<'a>>,
    /// Empty for copper that is never part of a net.
    pub net: Option<&'a str>,
    /// Left out when `pad` names it already.
    pub part: Option<&'a str>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Meta<'a> {
    pub function: Function,
    pub owner: Owner<'a>,
}

impl Meta<'_> {
    pub fn of(function: Function) -> Meta<'static> {
        Meta { function, owner: Owner::default() }
    }
}

/// The owner as last written to the file. It counts until it is changed or cleared.
#[derive(Default)]
pub struct Current {
    /// The lines for pad, net and part, empty where there is none.
    lines: [String; 3],
    buffer: String,
}

impl Current {
    pub fn is_set(&self) -> bool {
        self.lines.iter().any(|l| !l.is_empty())
    }

    /// Forgets the owner, if there is one.
    pub fn clear(&mut self, out: &mut String) {
        if self.is_set() {
            out.push_str("%TD*%\n");
            self.lines.iter_mut().for_each(String::clear);
        }
    }

    /// Pads follow that name the same part, so it needs no line of its own.
    pub fn name_pads(&mut self) {
        self.lines[2].clear();
    }

    /// Writes what has changed. An object without any owner keeps the last one, as in KiCad.
    pub fn set(&mut self, owner: &Owner, out: &mut String) {
        if *owner == Owner::default() {
            return;
        }
        let part = owner.part.filter(|_| owner.pad.is_none());
        let wanted = [owner.pad.is_some(), owner.net.is_some(), part.is_some()];
        if self.lines.iter().zip(wanted).any(|(line, wanted)| !line.is_empty() && !wanted) {
            self.clear(out);
        }
        for (i, line) in self.lines.iter_mut().enumerate() {
            let new = &mut self.buffer;
            new.clear();
            match i {
                0 => owner.pad.iter().for_each(|p| pad_line(p, new)),
                1 => owner.net.iter().for_each(|n| name_line("N", n, new)),
                _ => part.iter().for_each(|p| name_line("C", p, new)),
            }
            if line != new {
                out.push_str(new);
                std::mem::swap(line, new);
            }
        }
    }
}

fn pad_line(pad: &PadName, out: &mut String) {
    out.push_str("%TO.P,");
    escape(pad.part, out);
    out.push(',');
    if !pad.number.is_empty() {
        escape_all(pad.number, out);
        if !pad.pin.is_empty() {
            out.push(',');
            escape_all(pad.pin, out);
        }
    }
    out.push_str("*%\n");
}

fn name_line(kind: &str, name: &str, out: &mut String) {
    out.push_str("%TO.");
    out.push_str(kind);
    out.push(',');
    escape(name, out);
    out.push_str("*%\n");
}

/// `text` as a name. Only what would end it is escaped.
pub fn name(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\\' | '%' | '*' | ',' => _ = write!(out, "\\u{:04X}", c as u32),
            c => out.push(c),
        }
    }
    out
}

/// Escapes what Gerber cannot hold. KiCad takes text in quotes for escaped already.
fn escape(text: &str, out: &mut String) {
    if text.starts_with('"') && text.ends_with('"') {
        out.push_str(text);
    } else {
        escape_all(text, out);
    }
}

fn escape_all(text: &str, out: &mut String) {
    for c in text.chars() {
        if matches!(c, '\\' | '%' | '*' | ',') || c > '\x7f' {
            // Only four digits fit, so rarer characters are cut off.
            let _ = write!(out, "\\u{:04X}", c as u32 & 0xffff);
        } else {
            out.push(c);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owner_writes_only_changes() {
        let mut current = Current::default();
        let mut write = |owner: Owner| {
            let mut out = String::new();
            current.set(&owner, &mut out);
            out
        };
        let pad = |number| Some(PadName { part: "R1", number, pin: "" });
        let first = Owner { pad: pad("1"), net: Some("GND"), part: None };
        assert_eq!(write(first), "%TO.P,R1,1*%\n%TO.N,GND*%\n");
        assert_eq!(write(Owner { pad: pad("2"), ..first }), "%TO.P,R1,2*%\n");
        assert_eq!(write(Owner::default()), "");
        let net = Owner { net: Some("A,B"), ..Owner::default() };
        assert_eq!(write(net), "%TD*%\n%TO.N,A\\u002CB*%\n");
    }
}
