//! Works out conditions for actual items.

use crate::expr::{Expr, Field, Op, Place, Subject};
use crate::function::Function;
use crate::item::Item;
use crate::kind::Kind;
use crate::known::Known;
use crate::local::Facts;
use crate::pattern::{is_pattern, matches, starts_ignoring_case};
use crate::shapes::{Part, Shapes};
use crate::value::Value;
use ecad_board::{Board, Footprint, Layer, LayerSet, NetId, ViaKind};
use std::borrow::Cow;
use std::ops::Range;

/// The items under test and all that conditions may ask about them.
#[derive(Clone, Copy)]
pub(crate) struct Context<'c, 'a> {
    pub board: &'a Board,
    /// Its zones that have a name, sorted by it. The others may be many: teardrops have none.
    pub named: &'c [Item<'a>],
    pub known: &'a Known,
    pub shapes: &'a dyn Shapes,
    pub kind: Kind,
    pub a: Item<'a>,
    pub b: Option<Item<'a>>,
    pub layer: Option<Layer>,
    /// Which part of `a` it is about.
    pub part: Part,
}

impl<'a> Context<'_, 'a> {
    /// Whether a condition holds for the items in one order or the other.
    pub fn holds(&self, condition: &'a Expr) -> bool {
        self.number(condition) != 0.0
            || self.b.is_some_and(|b| {
                let turned = Context { a: b, b: Some(self.a), ..*self };
                turned.number(condition) != 0.0
            })
    }

    pub fn number(&self, e: &'a Expr) -> f64 {
        match e {
            Expr::Number(v, _) => *v,
            Expr::Not(x) => f64::from(u8::from(self.number(x) == 0.0)),
            Expr::Binary(op, sides) => self.binary(*op, &sides.0, &sides.1),
            _ => self.value(e).number(),
        }
    }

    /// The number if it is the same for all items of these sorts, see [`crate::sort::Sort`].
    pub fn sure_number(&self, e: &'a Expr) -> Option<f64> {
        let truth = |b: bool| f64::from(u8::from(b));
        match e {
            Expr::Not(x) => self.sure_number(x).map(|v| truth(v == 0.0)),
            Expr::Binary(op @ (Op::And | Op::Or), sides) => {
                let is = |e| self.sure_number(e).map(|v| v != 0.0);
                let decides = *op == Op::Or;
                match (is(&sides.0), is(&sides.1)) {
                    (Some(l), _) if l == decides => Some(truth(decides)),
                    (_, Some(r)) if r == decides => Some(truth(decides)),
                    (Some(_), Some(_)) => Some(truth(!decides)),
                    _ => None,
                }
            }
            _ => e.is_about_sorts().then(|| self.number(e)),
        }
    }

    /// Whether a condition holds for all items of these sorts, or for none.
    pub fn surely_holds(&self, condition: &'a Expr) -> Option<bool> {
        let is = |cx: &Context<'_, 'a>| cx.sure_number(condition).map(|v| v != 0.0);
        let Some(b) = self.b else { return is(self) };
        match (is(self), is(&Context { a: b, b: Some(self.a), ..*self })) {
            (Some(true), _) | (_, Some(true)) => Some(true),
            (Some(false), Some(false)) => Some(false),
            _ => None,
        }
    }

    fn binary(&self, op: Op, left: &'a Expr, right: &'a Expr) -> f64 {
        let truth = |b: bool| f64::from(u8::from(b));
        match op {
            Op::And => return truth(self.number(left) != 0.0 && self.number(right) != 0.0),
            Op::Or => return truth(self.number(left) != 0.0 || self.number(right) != 0.0),
            _ => {}
        }
        let (a, b) = (self.value(left), self.value(right));
        match op {
            Op::Equal => return truth(a.equals(&b, &self.known.layer_names)),
            Op::NotEqual => return truth(a.differs(&b, &self.known.layer_names)),
            _ => {}
        }
        // Text counts as a number only next to one.
        let number = |v: &Value<'_>, other: &Value<'_>| match other {
            Value::Number(_) => v.as_quantity().unwrap_or(v.number()),
            _ => v.number(),
        };
        op.apply(number(&a, &b), number(&b, &a))
    }

    fn value(&self, e: &'a Expr) -> Value<'a> {
        match e {
            Expr::Number(..) | Expr::Not(_) | Expr::Binary(..) => Value::Number(self.number(e)),
            Expr::Text { text, pattern } => Value::Name { text: Cow::Borrowed(text), pattern: *pattern },
            Expr::Null => Value::Null,
            Expr::Layer => Value::Layer(self.layer),
            Expr::Item(_) => Value::Undefined,
            Expr::Field(place, field) => {
                self.item(*place).map_or(Value::Undefined, |item| self.field(item, *field))
            }
            Expr::Call(place, function, args) => self.call(*place, *function, args),
        }
    }

    fn item(&self, place: Place) -> Option<Item<'a>> {
        let mut item = match place.subject {
            Subject::A => self.a,
            Subject::B => self.b?,
            Subject::Pair => return None,
        };
        for _ in 0..place.up {
            item = item.parent()?;
        }
        Some(item)
    }

    fn field(&self, item: Item<'a>, field: Field) -> Value<'a> {
        match field {
            Field::Property(property) => property.of(item, self),
            Field::Type => Value::name(item.type_name(self.is_teardrop(item))),
            Field::NetClass => match item.net_field() {
                Some(net) => Value::NetClass(self.known.nets.class(net.unwrap_or_default())),
                None => Value::Undefined,
            },
            Field::NetName => match item.net_field() {
                Some(net) => {
                    let net = net.unwrap_or(NetId::NONE);
                    Value::Net(net, self.board.nets.get(net.0 as usize).map_or("", String::as_str))
                }
                None => Value::Undefined,
            },
            Field::ComponentClass => match self.own_or_parent(item) {
                Some(f) => Value::ComponentClass(self.known.classes_of(f)),
                None => Value::Undefined,
            },
        }
    }

    pub fn is_teardrop(&self, item: Item<'_>) -> bool {
        matches!(item, Item::Zone(_, z) if z.teardrop.is_some())
    }

    fn own_or_parent(&self, item: Item<'a>) -> Option<&'a Footprint> {
        match item {
            Item::Footprint(f) => Some(f),
            _ => item.footprint(),
        }
    }

    fn call(&self, place: Place, function: Function, args: &'a [Expr]) -> Value<'a> {
        if function == Function::IsCoupledDiffPair {
            return Value::flag(self.is_coupled());
        }
        let gives_text = matches!(function, Function::GetField | Function::CustomProperty);
        let nothing = if gives_text { Value::Text("".into()) } else { Value::flag(false) };
        let Some(item) = self.item(place) else { return nothing };
        let values: Vec<Value<'a>> = args.iter().map(|a| self.value(a)).collect();
        let text = |i: usize| values.get(i).and_then(Value::text).unwrap_or_default();
        let first = text(0);
        match function {
            Function::CustomProperty | Function::HasCustomProperty => {
                let of = |node| Facts::of(self.board, node).custom_property(&first);
                let own = item.node().and_then(of);
                let found = own.or_else(|| of(item.footprint()?.node));
                if gives_text {
                    Value::Text(found.unwrap_or_default().into())
                } else {
                    Value::flag(found.is_some())
                }
            }
            Function::GetField => match item {
                Item::Footprint(f) => match f.field(&first) {
                    Some(text) => Value::Text(text.into()),
                    None => Facts::of(self.board, f.node).property(&first).map_or(nothing, Value::Text),
                },
                _ => nothing,
            },
            _ if function.argument_count() == 1 && first.is_empty() => nothing,
            _ => Value::flag(self.test(function, item, &first, &text(1))),
        }
    }

    fn is_coupled(&self) -> bool {
        let pair = self.a.net_field().flatten().and_then(|n| self.known.nets.pair(n));
        let Some(other) = pair.and_then(|p| p.other_net) else { return false };
        let is_about_pairs = matches!(
            self.kind,
            Kind::PairGap | Kind::Length | Kind::NetChainLength | Kind::Skew
        );
        is_about_pairs || self.b.is_some_and(|b| b.net_field().flatten() == Some(other))
    }

    fn test(&self, function: Function, item: Item<'a>, arg: &str, second: &str) -> bool {
        // Whether a blind via is blind or buried is decided by its layers. This counts its open ends.
        let is_blind = |ends: Range<usize>| match item {
            Item::Via(v) if matches!(v.kind, ViaKind::Blind | ViaKind::Buried) => {
                ends.contains(&[v.top, v.bottom].into_iter().filter(|l| l.is_outer_copper()).count())
            }
            _ => false,
        };
        let nets = &self.known.nets;
        let node = item.node().map(|n| Facts::of(self.board, n));
        let above = item.footprint().map(|f| Facts::of(self.board, f.node));
        match function {
            Function::ExistsOnLayer => {
                item.layers(self.board).iter().any(|l| self.known.layer_names.fits(l, arg))
            }
            Function::IsPlated => item.is_plated(),
            Function::IsMicroVia => matches!(item, Item::Via(v) if v.kind == ViaKind::Micro),
            Function::IsBlindVia => is_blind(1..2),
            Function::IsBuriedVia => is_blind(0..1),
            Function::IsBlindBuriedVia => is_blind(0..2),
            Function::IsStackedVia => matches!(item, Item::Via(v) if self.shapes.is_stacked(v)),
            Function::MemberOfGroup => {
                let named = |id: Option<Facts<'a>>| {
                    let id = id.and_then(Facts::id)?;
                    let mut groups = self.known.locals.groups(&id).peekable();
                    groups.peek()?;
                    Some(groups.any(|g| matches(arg, g)))
                };
                named(node).or_else(|| named(above)).unwrap_or(false)
            }
            Function::MemberOfFootprint => item.footprint().is_some_and(|f| self.is_selected(f, arg)),
            Function::MemberOfSheet => self.sheet(item).is_some_and(|sheet| {
                let wanted = arg.strip_suffix('/').unwrap_or(arg);
                matches(wanted, sheet) || (matches!(wanted, "" | "/") && sheet.is_empty())
            }),
            Function::MemberOfSheetOrChildren => self.sheet(item).is_some_and(|sheet| {
                let wanted = arg.strip_suffix('/').unwrap_or(arg);
                let mut path = split_path(sheet).into_iter();
                split_path(wanted).iter().all(|w| path.next().is_some_and(|s| matches(w, &s)))
            }),
            Function::FromTo => self.shapes.on_path(item, arg, second),
            Function::IsCoupledDiffPair
            | Function::GetField
            | Function::CustomProperty
            | Function::HasCustomProperty => unreachable!("not a test of one item"),
            Function::InDiffPair => item.net().and_then(|n| nets.pair(n)).is_some_and(|p| {
                let short = p.base.strip_suffix('_');
                p.other_net.is_some() && (matches(arg, &p.base) || short.is_some_and(|s| matches(arg, s)))
            }),
            Function::InNetChain => {
                item.net().and_then(|n| nets.chain(n)).is_some_and(|(name, _)| matches(arg, name))
            }
            Function::HasNetChain => item.net().and_then(|n| nets.chain(n)).is_some(),
            Function::InNetChainClass => {
                let class = item.net().and_then(|n| nets.chain(n)).and_then(|(_, class)| class);
                class.is_some_and(|c| !c.is_empty() && matches(arg, c))
            }
            Function::HasNetclass => item.net().is_some_and(|n| nets.class(n).has_part(arg)),
            Function::HasExactNetclass => item.net().is_some_and(|n| nets.class(n).name == arg),
            Function::HasComponentClass => {
                let of = self.own_or_parent(item);
                of.is_some_and(|f| self.known.classes_of(f).iter().any(|c| c == arg))
            }
            Function::IntersectsCourtyard => {
                self.in_courtyards(item, arg, Layer::F_CU) || self.in_courtyards(item, arg, Layer::B_CU)
            }
            Function::IntersectsFrontCourtyard => self.in_own_courtyards(item, arg, true),
            Function::IntersectsBackCourtyard => self.in_own_courtyards(item, arg, false),
            Function::IntersectsArea => self.areas(arg, |area| self.in_area(item, area, false)),
            Function::IntersectsKeepout => self.areas(arg, |area| self.in_area(item, area, true)),
            Function::EnclosedByArea => self.areas(arg, |area| {
                self.shares_layers(item, area) && self.shapes.enclosed(item, area, self.layer)
            }),
        }
    }

    fn sheet(&self, item: Item<'a>) -> Option<&'a str> {
        let sheet = &self.known.locals.footprint(self.own_or_parent(item)?)?.sheet;
        Some(sheet.strip_suffix('/').unwrap_or(sheet))
    }

    /// Whether a footprint is meant by a reference, a library name or `${Class:NAME}`.
    fn is_selected(&self, f: &Footprint, selector: &str) -> bool {
        let class = starts_ignoring_case(selector, "${CLASS:").and_then(|c| c.strip_suffix('}'));
        if let Some(class) = class {
            return self.known.classes_of(f).iter().any(|c| c == class);
        }
        matches(selector, f.reference()) || (selector.contains(':') && matches(selector, &f.lib_id))
    }

    fn in_courtyards(&self, item: Item<'a>, selector: &str, side: Layer) -> bool {
        self.footprints(selector, |f| self.shapes.in_courtyard(item, f, side, self.layer))
    }

    /// The front of a footprint on the back of the board is on the back.
    fn in_own_courtyards(&self, item: Item<'a>, selector: &str, front: bool) -> bool {
        self.footprints(selector, |f| {
            let side = if f.side.is_back() == front { Layer::B_CU } else { Layer::F_CU };
            self.shapes.in_courtyard(item, f, side, self.layer)
        })
    }

    /// Whether something holds for any of the footprints that an argument stands for.
    fn footprints(&self, selector: &str, hit: impl Fn(&Footprint) -> bool) -> bool {
        match selector {
            "A" => matches!(self.a, Item::Footprint(f) if hit(f)),
            "B" => matches!(self.b, Some(Item::Footprint(f)) if hit(f)),
            _ => self.board.footprints.iter().any(|f| self.is_selected(f, selector) && hit(f)),
        }
    }

    /// Whether something holds for any of the zones that an argument stands for.
    fn areas(&self, selector: &str, test: impl Fn(Item<'a>) -> bool) -> bool {
        let one = |item: Item<'a>| matches!(item, Item::Zone(..)) && test(item);
        match selector {
            "A" => return one(self.a),
            "B" => return self.b.is_some_and(one),
            _ => {}
        }
        let by_id = is_id(selector);
        if !by_id && !matches(selector, "") {
            if !is_pattern(selector) {
                let from = self.named.partition_point(|z| zone_name(z) < selector);
                return self.named[from..].iter().take_while(|z| zone_name(z) == selector).any(|z| test(*z));
            }
            return self.named.iter().any(|z| matches(selector, zone_name(z)) && test(*z));
        }
        let fits = |zone: &ecad_board::Zone| {
            if by_id {
                Facts::of(self.board, zone.node).id().is_some_and(|id| id == selector)
            } else {
                matches(selector, &zone.name)
            }
        };
        self.board.zones.iter().any(|z| fits(z) && test(Item::Zone(None, z)))
            || self.board.footprints.iter().any(|f| {
                f.zones.iter().any(|z| fits(z) && test(Item::Zone(Some(f), z)))
            })
    }

    /// Whether an area can enclose an item at all.
    fn shares_layers(&self, item: Item<'a>, area: Item<'a>) -> bool {
        if area.is(item) || is_part_of(area, item) {
            return false;
        }
        let (own, of_area) = (item.layers(self.board), area.layers(self.board));
        let misses = |l: Layer| own.contains(l) && !of_area.contains(l);
        matches!(item, Item::Footprint(_))
            || !(own & of_area).is_empty() && !self.layer.is_some_and(misses)
    }

    pub fn in_area(&self, item: Item<'a>, area: Item<'a>, poured: bool) -> bool {
        if area.is(item) || is_part_of(area, item) {
            return false;
        }
        let mut layers = area.layers(self.board);
        if let (Kind::SilkClearance, Some(layer)) = (self.kind, self.layer) {
            // Silk is tested against other layers of the same side.
            let same_side = side(layer);
            if !(layers & same_side & LayerSet::of(&[Layer::F_SILK, Layer::B_SILK])).is_empty() {
                layers.insert(layer);
            }
        }
        let common = layers & item.layers(self.board);
        let mut tested = self.layer.map_or(common, |l| LayerSet::of(&[l]));
        // Drawings and copper need the layer itself in the area. Holes, courtyards and zones do not.
        if self.part == Part::Copper && !matches!(item, Item::Footprint(_) | Item::Zone(..)) {
            tested = tested & layers;
        }
        !common.is_empty() && self.shapes.in_area(item, self.part, area, tested, poured)
    }
}

pub(crate) fn zone_name<'a>(item: &Item<'a>) -> &'a str {
    match item {
        Item::Zone(_, z) => &z.name,
        _ => "",
    }
}

fn is_part_of(part: Item<'_>, whole: Item<'_>) -> bool {
    part.footprint().is_some_and(|f| Item::Footprint(f).is(whole))
}

/// The layers on one side of a board. `side` is any of them.
pub fn side(side: Layer) -> LayerSet {
    use Layer as L;
    const FRONT: [Layer; 7] =
        [L::F_CU, L::F_ADHES, L::F_PASTE, L::F_SILK, L::F_MASK, L::F_COURTYARD, L::F_FAB];
    const BACK: [Layer; 7] =
        [L::B_CU, L::B_ADHES, L::B_PASTE, L::B_SILK, L::B_MASK, L::B_COURTYARD, L::B_FAB];
    let all = [FRONT, BACK].into_iter().find(|s| s.contains(&side));
    all.map_or(LayerSet::EMPTY, |s| LayerSet::of(&s))
}

/// Like `wxSplit`: a backslash keeps a slash, and an empty path has no parts.
fn split_path(path: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut part = String::new();
    for c in path.chars() {
        if c != '/' {
            part.push(c);
        } else if part.ends_with('\\') {
            part.pop();
            part.push(c);
        } else {
            parts.push(std::mem::take(&mut part));
        }
    }
    if !parts.is_empty() || !part.is_empty() {
        parts.push(part);
    }
    parts
}

/// Whether text looks like the id of an item rather than a name.
fn is_id(text: &str) -> bool {
    text.len() == 36 && text.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
}
