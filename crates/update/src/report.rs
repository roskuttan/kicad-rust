use ecad_sexpr::NodeId;
use std::fmt;

/// What an update did, or would do.
#[derive(Clone, Debug, Default)]
pub struct Report {
    pub changes: Vec<Change>,
    /// What needs a look, and what could not be done.
    pub notes: Vec<Note>,
    /// The new footprints, for placing them.
    pub added: Vec<NodeId>,
}

impl Report {
    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Change {
    /// Index into the list of components. `None` for tracks and for parts not in the schematic.
    pub component: Option<usize>,
    /// The footprint, track, via, drawing or zone. `None` if it is not on the board yet.
    pub node: Option<NodeId>,
    pub reference: String,
    pub what: What,
}

#[derive(Clone, PartialEq, Debug)]
pub enum What {
    Added {
        footprint: String,
    },
    Replaced {
        from: String,
        to: String,
    },
    Removed,
    /// It was there for a variant that no longer wants it.
    RemovedVariant {
        footprint: String,
    },
    /// The board lists a variant, or lists it with another description.
    Variant {
        name: String,
    },
    VariantGone {
        name: String,
    },
    /// The same as [`What::Attribute`], in one variant.
    VariantAttribute {
        variant: String,
        name: &'static str,
        on: bool,
    },
    /// Nothing about the part is different in this variant any more.
    VariantSame {
        variant: String,
    },
    /// The text of a field in one variant.
    VariantField {
        variant: String,
        name: String,
        to: String,
    },
    Reference {
        from: String,
    },
    Value {
        from: String,
        to: String,
    },
    /// Which symbol the footprint belongs to. Empty if it now belongs to none.
    Link {
        to: String,
    },
    /// `None` where the field is not there.
    Field {
        name: String,
        from: Option<String>,
        to: Option<String>,
    },
    Sheet {
        from: String,
        to: String,
    },
    SheetFile {
        to: String,
    },
    Filters {
        to: String,
    },
    Attribute {
        name: &'static str,
        on: bool,
    },
    /// Which pads are joined inside the part.
    Jumpers,
    Units,
    Classes {
        from: Vec<String>,
        to: Vec<String>,
    },
    /// Empty names are for no net.
    Net {
        pad: String,
        from: String,
        to: String,
    },
    /// A track, via, drawing or zone follows the pads that it is connected to.
    Rewired {
        item: &'static str,
        from: String,
        to: String,
    },
}

impl fmt::Display for Change {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let r = &self.reference;
        let shown = |s: &str| ecad_sexpr::markup::unescape(s);
        match &self.what {
            What::Added { footprint } => write!(f, "Add {r} ({footprint})"),
            What::Replaced { from, to } => {
                write!(f, "Change the footprint of {r} from {from} to {to}")
            }
            What::Removed => write!(f, "Remove {r}, which is not in the schematic"),
            What::RemovedVariant { footprint } => {
                write!(f, "Remove {r} ({footprint}), which no variant uses")
            }
            What::Variant { name } => write!(f, "Note the variant {name}"),
            What::VariantGone { name } => write!(f, "Forget the variant {name}"),
            What::VariantAttribute { variant, name, on } => {
                write!(
                    f,
                    "In {variant}, {r} is {}: {name}",
                    if *on { "marked" } else { "not marked" }
                )
            }
            What::VariantSame { variant } => write!(f, "In {variant}, {r} is as usual"),
            What::VariantField { variant, name, to } => {
                write!(f, "In {variant}, the field {name} of {r} is '{to}'")
            }
            What::Reference { from } => write!(f, "Rename {from} to {r}"),
            What::Value { from, to } => {
                write!(f, "Change the value of {r} from '{from}' to '{to}'")
            }
            What::Link { to } if to.is_empty() => write!(f, "Unlink {r} from its old symbol"),
            What::Link { .. } => write!(f, "Link {r} to its symbol"),
            What::Field { name, from: None, to } => {
                write!(f, "Add the field {name} to {r}: '{}'", to.as_deref().unwrap_or(""))
            }
            What::Field { name, to: None, .. } => write!(f, "Remove the field {name} from {r}"),
            What::Field { name, from: Some(from), to: Some(to) } => {
                write!(f, "Change the field {name} of {r} from '{from}' to '{to}'")
            }
            What::Sheet { to, .. } => write!(f, "Move {r} to the sheet {to}"),
            What::SheetFile { to } => write!(f, "Note that {r} is in the file {to}"),
            What::Filters { .. } => write!(f, "Update which footprints fit {r}"),
            What::Attribute { name, on: true } => write!(f, "Mark {r} as {name}"),
            What::Attribute { name, on: false } => write!(f, "{r} is no longer {name}"),
            What::Jumpers => write!(f, "Update which pads of {r} are joined inside"),
            What::Units => write!(f, "Update the units of {r}"),
            What::Classes { to, .. } if to.is_empty() => {
                write!(f, "{r} is no longer in a component class")
            }
            What::Classes { to, .. } => {
                write!(f, "Put {r} into the component class {}", to.join(", "))
            }
            What::Net { pad, from, to } if to.is_empty() => {
                write!(f, "Disconnect {r} pad {pad} from {}", shown(from))
            }
            What::Net { pad, from, to } if from.is_empty() => {
                write!(f, "Connect {r} pad {pad} to {}", shown(to))
            }
            What::Net { pad, from, to } => {
                write!(f, "Reconnect {r} pad {pad} from {} to {}", shown(from), shown(to))
            }
            What::Rewired { item, from, to } => {
                write!(f, "Reconnect a {item} from {} to {}", shown(from), shown(to))
            }
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Note {
    pub component: Option<usize>,
    pub node: Option<NodeId>,
    pub reference: String,
    pub kind: NoteKind,
}

#[derive(Clone, PartialEq, Debug)]
pub enum NoteKind {
    NoFootprint,
    FootprintNotFound {
        footprint: String,
        why: String,
    },
    /// The footprint would have to change or go, but is locked.
    Locked,
    /// The schematic names a footprint without its library.
    NoLibrary {
        footprint: String,
    },
    PadWithoutPin {
        pad: String,
    },
    PinWithoutPad {
        pin: String,
        footprint: String,
    },
    PinWithoutNumber,
    /// The board file is too old to hold variants.
    NoVariants,
    /// A track, via or zone is on a net that the schematic does not have.
    UnknownNet {
        item: &'static str,
        net: String,
    },
}

impl NoteKind {
    /// Whether something the schematic asks for is missing on the board.
    pub fn is_error(&self) -> bool {
        use NoteKind::*;
        matches!(
            self,
            NoFootprint | FootprintNotFound { .. } | PinWithoutPad { .. } | PinWithoutNumber
        )
    }
}

impl fmt::Display for Note {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let r = &self.reference;
        match &self.kind {
            NoteKind::NoFootprint => write!(f, "{r} has no footprint"),
            NoteKind::FootprintNotFound { footprint, why } => {
                write!(f, "The footprint {footprint} of {r} cannot be used: {why}")
            }
            NoteKind::Locked => write!(f, "{r} is locked and stays as it is"),
            NoteKind::NoLibrary { footprint } => {
                write!(f, "The footprint {footprint} of {r} does not say which library it is from")
            }
            NoteKind::PadWithoutPin { pad } => {
                write!(f, "The symbol of {r} has no pin for pad {pad}")
            }
            NoteKind::PinWithoutPad { pin, footprint } => {
                write!(f, "The footprint {footprint} of {r} has no pad for pin {pin}")
            }
            NoteKind::PinWithoutNumber => write!(f, "The symbol of {r} has pins without a number"),
            NoteKind::NoVariants => write!(
                f,
                "The variants stay in the schematic: the board file is from before KiCad 8 and \
                 cannot hold them until it is saved once by a newer version"
            ),
            NoteKind::UnknownNet { item, net } => write!(
                f,
                "A {item} is on the net {}, which the schematic does not have",
                ecad_sexpr::markup::unescape(net)
            ),
        }
    }
}
