//! What parts of a condition stand for while it is worked out.

use crate::netclass::NetClass;
use crate::pattern::{matches, matches_ignoring_case, same_ignoring_case};
use ecad_board::{Board, Layer, LayerSet, NetId};
use ecad_geom::Nm;
use std::borrow::Cow;

#[derive(Clone, PartialEq, Debug)]
pub(crate) enum Value<'a> {
    /// The item has no such thing. Neither equal nor unequal to anything.
    Undefined,
    Null,
    Number(f64),
    /// A name from a fixed list, or text as it stands in the rule. Never read as a number.
    Name { text: Cow<'a, str>, pattern: bool },
    /// Text from the board.
    Text(Cow<'a, str>),
    Layer(Option<Layer>),
    PinType(Cow<'a, str>),
    NetClass(&'a NetClass),
    /// The component classes of a footprint, in order.
    ComponentClass(&'a [String]),
    /// `None` is for drawings that cannot have a net.
    Net(NetId, &'a str),
}

use Value::{Name, Net, Null, Number, PinType, Text, Undefined};

impl<'a> Value<'a> {
    pub fn name(text: &'static str) -> Value<'a> {
        Name { text: text.into(), pattern: false }
    }

    pub fn size(v: Nm) -> Value<'a> {
        Number(f64::from(v))
    }

    pub fn flag(v: bool) -> Value<'a> {
        Number(f64::from(u8::from(v)))
    }

    pub fn or_null(v: Option<f64>) -> Value<'a> {
        v.map_or(Null, Number)
    }

    pub fn number(&self) -> f64 {
        match self {
            Number(v) => *v,
            _ => 0.0,
        }
    }

    /// How it reads as text, for those that are text of some kind.
    pub fn text(&self) -> Option<Cow<'_, str>> {
        Some(match self {
            Undefined | Null | Number(_) => return None,
            Name { text, .. } | Text(text) | PinType(text) => Cow::Borrowed(text),
            Value::Layer(layer) => long_name(*layer),
            Value::NetClass(class) => Cow::Borrowed(&class.name),
            Value::ComponentClass(classes) => Cow::Owned(classes.join(",")),
            Net(_, name) => Cow::Borrowed(name),
        })
    }

    /// `4k7` as a number, if it is text from the board.
    pub fn as_quantity(&self) -> Option<f64> {
        match self {
            Text(text) => crate::quantity::parse(text),
            _ => None,
        }
    }

    pub fn equals(&self, other: &Value<'_>, layers: &LayerNames) -> bool {
        self.compare(other, layers).unwrap_or(false)
    }

    pub fn differs(&self, other: &Value<'_>, layers: &LayerNames) -> bool {
        self.compare(other, layers).is_some_and(|same| !same)
    }

    /// `None` if there is nothing to compare. The two sides are not alike: only the right one can
    /// be a pattern.
    fn compare(&self, other: &Value<'_>, layers: &LayerNames) -> Option<bool> {
        match (self, other) {
            (Undefined, _) | (_, Undefined) => return None,
            (Null, Null) => return Some(true),
            (Number(a), Number(b)) => return Some(a == b),
            (Number(n), text) | (text, Number(n)) => return Some(text.as_quantity() == Some(*n)),
            (Null, _) | (_, Null) => return Some(false),
            _ => {}
        }
        let wanted = other.text()?;
        let pattern = matches!(other, Name { pattern: true, .. });
        let fits = |text: &str| {
            if pattern { matches_ignoring_case(&wanted, text) } else { same_ignoring_case(text, &wanted) }
        };
        Some(match (self, other) {
            (Value::Layer(layer), _) => layer.is_some_and(|l| layers.fits(l, &wanted)),
            (Value::NetClass(a), Value::NetClass(b)) => a.name == b.name,
            (Value::ComponentClass(a), Value::ComponentClass(b)) => a == b,
            (Net(a, _), Net(b, _)) => a == b,
            (Value::NetClass(class), _) => class.parts.iter().any(|p| fits(p)) || fits(&class.name),
            (Value::ComponentClass(classes), _) => {
                classes.iter().any(|c| fits(c)) || fits(&classes.join(","))
            }
            (PinType(kind), _) => {
                let is = |name: &str| same_ignoring_case(name, &wanted) || matches(&wanted, name);
                is(kind)
                    || match &**kind {
                        "tri_state" => is("Tri-state"),
                        "power_in" => is("Power input"),
                        "power_out" => is("Power output"),
                        "no_connect" => is("Unconnected"),
                        _ => false,
                    }
            }
            _ => fits(&self.text()?),
        })
    }
}

/// What conditions see when they ask for a property of an item.
#[derive(Clone, PartialEq, Debug)]
pub enum PropertyValue {
    /// The item has no such property.
    Undefined,
    /// It has one, but it is not set.
    Null,
    Number(f64),
    Text(String),
}

impl From<Value<'_>> for PropertyValue {
    fn from(v: Value<'_>) -> PropertyValue {
        match v {
            Undefined => PropertyValue::Undefined,
            Null => PropertyValue::Null,
            Number(n) => PropertyValue::Number(n),
            other => PropertyValue::Text(other.text().unwrap_or_default().into_owned()),
        }
    }
}

/// The layer's name in KiCad's windows, which is also what conditions see.
pub(crate) fn long_name(layer: Option<Layer>) -> Cow<'static, str> {
    let Some(layer) = layer else { return "undefined".into() };
    Cow::Borrowed(match layer {
        Layer::F_SILK => "F.Silkscreen",
        Layer::B_SILK => "B.Silkscreen",
        Layer::F_ADHES => "F.Adhesive",
        Layer::B_ADHES => "B.Adhesive",
        Layer::DWGS => "User.Drawings",
        Layer::CMTS => "User.Comments",
        Layer::ECO1 => "User.Eco1",
        Layer::ECO2 => "User.Eco2",
        Layer::F_COURTYARD => "F.Courtyard",
        Layer::B_COURTYARD => "B.Courtyard",
        other => return other.name().into(),
    })
}

/// Every layer's name in files, and the user's name for it or else the one in KiCad's windows.
#[derive(Debug)]
pub(crate) struct LayerNames(Vec<[String; 2]>);

impl LayerNames {
    pub fn new(board: &Board) -> LayerNames {
        let user = |l: Layer| {
            board.layers.iter().find(|d| d.layer == l).and_then(|d| d.user_name.clone()).filter(|n| !n.is_empty())
        };
        // Layers had only one name before KiCad 6.
        let is_old = |l: Layer| board.version < 20200922 && board.layers.iter().any(|d| d.layer == l);
        let other = |l: Layer| if is_old(l) { l.name() } else { long_name(Some(l)).into_owned() };
        let names = |l: Layer| [l.name(), user(l).unwrap_or_else(|| other(l))];
        LayerNames((0..Layer::COUNT).filter_map(Layer::from_index).map(names).collect())
    }

    /// The name for people.
    pub fn of(&self, layer: Layer) -> &str {
        &self.0[layer.index()][1]
    }

    pub fn fits(&self, layer: Layer, pattern: &str) -> bool {
        self.0[layer.index()].iter().any(|name| matches(pattern, name))
    }

    /// All layers that a pattern stands for.
    pub fn find(&self, pattern: &str) -> LayerSet {
        let all = (0..Layer::COUNT).filter_map(Layer::from_index);
        all.filter(|&l| self.fits(l, pattern)).collect()
    }
}
