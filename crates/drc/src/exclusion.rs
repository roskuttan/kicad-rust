//! Findings that someone looked at and decided to keep, as project files have them.

use crate::{Finding, Kind, PARITY};
use ecad_board::Layer;
use ecad_geom::{Nm, Pt, pt};
use serde_json::{Map, Value, json};

const NO_ITEM: &str = "00000000-0000-0000-0000-000000000000";
/// Two programs that measure the same place can differ by some nanometres.
const NEAR: Nm = 1_000;
/// KiCad's pages are some micrometres larger than their names say, and frames follow the page.
const NEAR_IN_FRAME: Nm = 100_000;

/// By which a finding is known again. What it says does not count.
#[derive(Debug, Clone, PartialEq)]
struct Mark {
    kind: Kind,
    at: Pt,
    /// Without those that have no id.
    items: Vec<String>,
    /// Only of the kinds that the same items can have once for each layer.
    layer: Option<String>,
    /// It is about the frame around the board. KiCad gives its texts new ids each time.
    in_frame: bool,
    /// What it says, if it has neither items nor a place. KiCad cannot tell these apart: whoever
    /// accepts one part that is missing on the board never hears of the others.
    says: Option<String>,
}

/// Marks of KiCad 10 and older name the layer of these, where others name their second item.
fn has_one_item(kind: Kind) -> bool {
    matches!(kind, Kind::CopperSliver | Kind::GenericWarning | Kind::GenericError)
}

fn has_layer(kind: Kind) -> bool {
    use Kind::*;
    matches!(kind, CopperSliver | GenericWarning | GenericError | UnconnectedItems | StarvedThermal)
}

impl Mark {
    fn of(f: &Finding<Kind>) -> Mark {
        let ids = f.items.iter().map(|i| i.uuid.to_lowercase());
        let mut items: Vec<String> = ids.filter(|i| is_id(i)).collect();
        // Of the whole board, whose middle moves with all that is on it.
        let is_nowhere = items.is_empty() && (f.at == Pt::default() || f.kind == Kind::InvalidOutline);
        let in_frame = f.items.is_empty()
            && !is_nowhere
            && matches!(f.kind, Kind::UnresolvedVariable | Kind::GenericWarning | Kind::GenericError);
        // KiCad tells only the last item of these, we all of them.
        if matches!(f.kind, Kind::SkewOutOfRange | Kind::TooManyVias) {
            items.drain(..items.len().saturating_sub(1));
        }
        let layer = || f.layer.clone().unwrap_or_else(|| Layer::F_CU.name());
        let says = is_nowhere.then(|| f.message.clone());
        let at = if is_nowhere { Pt::default() } else { f.at };
        Mark { kind: f.kind, at, items, layer: has_layer(f.kind).then(layer), in_frame, says }
    }

    /// One that has neither items nor a place, nor words.
    fn is_empty(&self) -> bool {
        self.items.is_empty() && self.at == Pt::default() && self.says.is_none()
    }


    /// Whether this one, which a file has, is that of a finding, but for the place.
    fn has_same(&self, found: &Mark) -> bool {
        // Connections are missing between items, on whatever layer.
        let any_layer = self.kind == Kind::UnconnectedItems || self.layer.is_none();
        // Older files only name the first two.
        let named = if has_one_item(self.kind) { 1 } else { 2 };
        let has_all = self.items.len() >= found.items.len().min(named);
        // Files of KiCad 5 have no ids, so there it is the place alone.
        let has_same_items = has_all && self.items.iter().all(|i| found.items.contains(i));
        self.kind == found.kind
            && self.in_frame == found.in_frame
            && self.says == found.says
            && (any_layer || self.layer == found.layer)
            && (self.in_frame || found.items.is_empty() || has_same_items)
    }

    fn is_near(&self, place: Pt) -> bool {
        let near = if self.in_frame { NEAR_IN_FRAME } else { NEAR };
        self.at.distance(place) <= f64::from(near)
    }

    /// `KEY|X|Y|ITEM|ITEM`, and for some kinds the layer.
    fn read_old(text: &str) -> Option<Mark> {
        let parts: Vec<&str> = text.split('|').collect();
        let [key, x, y, first, second, ref rest @ ..] = parts[..] else { return None };
        let kind = match key {
            "text_thickness" => Kind::LineWidth,
            "hole_near_hole" => Kind::HoleToHole,
            key => Kind::parse(key)?,
        };
        let (ids, layer) = match (kind, rest) {
            (kind, _) if has_one_item(kind) => (vec![first], Some(second)),
            // KEY|X|Y|LAYER|SORT OF MARK|ITEM|ITEM
            (Kind::UnconnectedItems, [a, b, ..]) => (vec![*a, *b], Some(first)),
            (_, rest) => (vec![first, second], rest.first().copied()),
        };
        Some(Mark {
            kind,
            at: pt(x.parse().ok()?, y.parse().ok()?),
            items: ids.into_iter().filter(|i| is_id(i)).map(str::to_lowercase).collect(),
            layer: layer.filter(|_| has_layer(kind)).map(from_long),
            in_frame: kind == Kind::UnresolvedVariable && first.is_empty() && second.is_empty(),
            says: None,
        })
    }

    fn write_old(&self) -> String {
        let Mark { kind, at, items, .. } = self;
        let item = |i: usize| items.get(i).map_or(NO_ITEM, String::as_str);
        // The name that KiCad 10 and KiCad 11 both know.
        let key = if *kind == Kind::LineWidth { "text_thickness" } else { kind.key() };
        let start = format!("{key}|{}|{}", at.x, at.y);
        let layer = self.layer.as_deref().map_or("F.Cu", to_long);
        match kind {
            Kind::UnresolvedVariable if self.in_frame => format!("{start}||"),
            kind if has_one_item(*kind) => format!("{start}|{}|{layer}", item(0)),
            Kind::UnconnectedItems => format!("{start}|{layer}|4|{}|{}", item(0), item(1)),
            Kind::StarvedThermal => format!("{start}|{}|{}|{layer}", item(0), item(1)),
            _ => format!("{start}|{}|{}", item(0), item(1)),
        }
    }

    /// As KiCad 11 has them: `{"error_type", "position", "items", "layer", "marker_type"}`.
    fn read_new(marker: &Value) -> Option<Mark> {
        // Large numbers are texts here, and zeros are left out.
        let number = |v: &Value| v.as_i64().or_else(|| v.as_str()?.parse().ok()).unwrap_or(0);
        let place = &marker["position"];
        let [x, y] = ["x_nm", "y_nm"].map(|k| Nm::try_from(number(&place[k])));
        let kind = of_name(marker["error_type"].as_str()?)?;
        let ids = marker["items"].as_array().into_iter().flatten().filter_map(|i| i["value"].as_str());
        let layer = marker["layer"].as_str().and_then(|l| l.strip_prefix("BL_"));
        Some(Mark {
            kind,
            at: pt(x.ok()?, y.ok()?),
            items: ids.filter(|i| is_id(i)).map(str::to_lowercase).collect(),
            layer: layer.filter(|_| has_layer(kind)).map(|l| l.replace('_', ".")),
            in_frame: marker["marker_type"] == "MT_DRAWING_SHEET",
            says: None,
        })
    }

    fn write_new(&self) -> Value {
        let group = match self.kind {
            _ if self.in_frame => "MT_DRAWING_SHEET",
            Kind::UnconnectedItems => "MT_RATSNEST",
            k if PARITY.contains(&k) => "MT_PARITY",
            _ => "MT_DRC",
        };
        let mut marker = json!({
            "error_type": name_of(self.kind),
            "position": { "x_nm": self.at.x.to_string(), "y_nm": self.at.y.to_string() },
            "items": self.items.iter().map(|i| json!({ "value": i })).collect::<Vec<_>>(),
            "marker_type": group,
        });
        if let Some(layer) = &self.layer {
            marker["layer"] = format!("BL_{}", layer.replace('.', "_")).into();
        }
        marker
    }
}

fn is_id(text: &str) -> bool {
    text.bytes().any(|b| !matches!(b, b'0' | b'-'))
}

/// Names of layers that differ between the older marks and board files.
const LAYERS: [(&str, &str); 10] = [
    ("F.SilkS", "F.Silkscreen"),
    ("B.SilkS", "B.Silkscreen"),
    ("F.Adhes", "F.Adhesive"),
    ("B.Adhes", "B.Adhesive"),
    ("F.CrtYd", "F.Courtyard"),
    ("B.CrtYd", "B.Courtyard"),
    ("Dwgs.User", "User.Drawings"),
    ("Cmts.User", "User.Comments"),
    ("Eco1.User", "User.Eco1"),
    ("Eco2.User", "User.Eco2"),
];

fn from_long(name: &str) -> String {
    LAYERS.iter().find(|l| l.1 == name).map_or(name, |l| l.0).to_owned()
}

fn to_long(name: &str) -> &str {
    LAYERS.iter().find(|l| l.0 == name).map_or(name, |l| l.1)
}

/// Kinds that KiCad 11 calls something else than their key in capitals.
const NAMES: [(Kind, &str); 23] = [
    (Kind::ItemsNotAllowed, "ALLOWED_ITEMS"),
    (Kind::TextOnEdgeCuts, "TEXT_ON_EDGECUTS"),
    (Kind::CopperEdgeClearance, "EDGE_CLEARANCE"),
    (Kind::ViaDangling, "DANGLING_VIA"),
    (Kind::TrackDangling, "DANGLING_TRACK"),
    (Kind::HoleToHole, "DRILLED_HOLES_TOO_CLOSE"),
    (Kind::HolesCoLocated, "DRILLED_HOLES_COLOCATED"),
    (Kind::CourtyardsOverlap, "OVERLAPPING_FOOTPRINTS"),
    (Kind::PthInsideCourtyard, "PTH_IN_COURTYARD"),
    (Kind::NpthInsideCourtyard, "NPTH_IN_COURTYARD"),
    (Kind::ItemOnDisabledLayer, "DISABLED_LAYER_ITEM"),
    (Kind::DuplicateFootprints, "DUPLICATE_FOOTPRINT"),
    (Kind::FootprintSymbolMismatch, "SCHEMATIC_PARITY"),
    (Kind::FootprintFiltersMismatch, "FOOTPRINT_FILTERS"),
    (Kind::FootprintSymbolFieldMismatch, "SCHEMATIC_FIELDS_PARITY"),
    (Kind::SolderMaskBridge, "SOLDERMASK_BRIDGE"),
    (Kind::SilkOverCopper, "SILK_MASK_CLEARANCE"),
    (Kind::SilkOverlap, "SILK_CLEARANCE"),
    (Kind::NetChainStubLength, "NET_CHAIN_STUB_TOO_LONG"),
    (Kind::NetChainReturnPath, "NET_CHAIN_RETURN_PATH_BREAK"),
    (Kind::TooManyVias, "VIA_COUNT_OUT_OF_RANGE"),
    (Kind::ThroughHolePadWithoutHole, "PAD_TH_WITH_NO_HOLE"),
    (Kind::TuningProfileTrackGeometries, "TUNING_PROFILE_IMPLICIT_RULES"),
];

fn of_name(name: &str) -> Option<Kind> {
    let name = name.strip_prefix("DRCET_")?;
    // Before it also held for other lines.
    if name == "TEXT_THICKNESS" {
        return Some(Kind::LineWidth);
    }
    let known = NAMES.iter().find(|n| n.1 == name).map(|n| n.0);
    known.or_else(|| Kind::parse(&name.to_lowercase()))
}

fn name_of(kind: Kind) -> String {
    let known = NAMES.iter().find(|n| n.0 == kind).map(|n| n.1.to_owned());
    format!("DRCET_{}", known.unwrap_or_else(|| kind.key().to_uppercase()))
}

/// What a finding says besides its kind. Two that differ in nothing else are different for us, not
/// for KiCad: a footprint can have another value and also be on other nets than its symbol.
fn words(f: &Finding<Kind>) -> Option<String> {
    // Those have a size, and are the same as long as it does not get worse.
    let has_size = f.actual.is_some() || f.message.contains("actual ");
    let is_plain = f.message == f.kind.title() && f.details.is_empty();
    let all = || std::iter::once(&f.message).chain(&f.details).map(String::as_str).collect::<Vec<_>>();
    (!has_size && !is_plain).then(|| all().join("\n"))
}

/// A short name for a finding that people can type. It stays the same as long as the finding does.
pub fn code(finding: &Finding<Kind>) -> String {
    // The hash called FNV-1a. It has to be the same in all versions.
    let add = |sum: u32, b: u8| (sum ^ u32::from(b)).wrapping_mul(0x0100_0193);
    let all = Mark::of(finding).write_old() + &words(finding).unwrap_or_default();
    format!("{:08x}", all.bytes().fold(0x811c_9dc5, add))
}

/// Whether two findings are the same for all that people decide.
pub fn is_same(a: &Finding<Kind>, b: &Finding<Kind>) -> bool {
    Mark::of(a) == Mark::of(b) && words(a) == words(b)
}

#[derive(Debug, Clone)]
pub(crate) struct Exclusion {
    mark: Mark,
    pub comment: String,
    /// How large the gap, or whatever else was too small or large, was then. KiCad does not keep
    /// this.
    pub actual: Option<Nm>,
    /// What it said then. KiCad does not keep this either, so without it any words count.
    words: Option<String>,
    /// What the file has, for those that come from one. It may hold more than we know.
    found: Option<Value>,
}

impl Exclusion {
    pub fn new(finding: &Finding<Kind>, comment: &str) -> Exclusion {
        let actual = finding.wanted.and(finding.actual);
        let words = words(finding);
        Exclusion { mark: Mark::of(finding), comment: comment.to_owned(), actual, words, found: None }
    }

    /// Either `{"marker", "comment"}`, or `[MARK, COMMENT]`, or only the text of the mark.
    pub fn read(json: &Value) -> Option<Exclusion> {
        let (mark, comment) = match json {
            Value::Object(all) => (Mark::read_new(all.get("marker")?)?, all.get("comment")),
            Value::Array(all) => (Mark::read_old(all.first()?.as_str()?)?, all.get(1)),
            text => (Mark::read_old(text.as_str()?)?, None),
        };
        if mark.is_empty() {
            return None;
        }
        let comment = comment.and_then(Value::as_str).unwrap_or("").to_owned();
        Some(Exclusion { mark, comment, actual: None, words: None, found: Some(json.clone()) })
    }

    /// From the own part of a project file, which [`Exclusion::write_own`] made.
    pub fn read_own(json: &Value) -> Option<Exclusion> {
        let kind = Kind::parse(json["kind"].as_str()?)?;
        let says = Some(json["says"].as_str()?.to_owned());
        let layer = has_layer(kind).then(|| Layer::F_CU.name());
        let mark = Mark { kind, at: Pt::default(), items: Vec::new(), layer, in_frame: false, says };
        let comment = json["comment"].as_str().unwrap_or("").to_owned();
        Some(Exclusion { mark, comment, actual: None, words: None, found: None })
    }

    /// For findings that KiCad cannot tell apart, so that it must not hear of them.
    pub fn write_own(&self) -> Option<Value> {
        let says = self.mark.says.as_ref()?;
        Some(json!({ "kind": self.mark.kind.key(), "says": says, "comment": self.comment }))
    }

    /// Takes the size from the own part of a project file, which [`Exclusion::add_size`] made.
    pub fn read_size(&mut self, sizes: &Value) {
        self.actual = sizes[self.mark.write_old()].as_i64().and_then(|v| v.try_into().ok());
    }

    pub fn add_size(&self, sizes: &mut Map<String, Value>) {
        if let Some(actual) = self.actual {
            sizes.insert(self.mark.write_old(), actual.into());
        }
    }

    /// One for each of the words in the own part of a project file, which [`Exclusion::add_words`]
    /// made. KiCad has only one for all of them.
    pub fn with_words(self, all: &Value) -> Vec<Exclusion> {
        let known = all[self.mark.write_old()].as_array().into_iter().flatten().filter_map(Value::as_str);
        let each: Vec<_> = known.map(|w| Exclusion { words: Some(w.to_owned()), ..self.clone() }).collect();
        if each.is_empty() { vec![self] } else { each }
    }

    pub fn add_words(&self, all: &mut Map<String, Value>) {
        if let Some(words) = self.words.as_ref().filter(|_| self.mark.says.is_none()) {
            let list = all.entry(self.mark.write_old()).or_insert_with(|| json!([]));
            list.as_array_mut().into_iter().for_each(|l| l.push(words.clone().into()));
        }
    }

    /// Whether KiCad takes the two for one.
    pub fn has_same_mark(&self, other: &Exclusion) -> bool {
        self.mark == other.mark
    }

    /// As KiCad has it. `is_new` for files of KiCad 11.
    pub fn write(&self, is_new: bool) -> Value {
        if let Some(found) = self.found.as_ref().filter(|f| f.is_object() == is_new) {
            return found.clone();
        }
        if !is_new {
            return json!([self.mark.write_old(), self.comment]);
        }
        let marker = self.mark.write_new();
        match self.comment.is_empty() {
            true => json!({ "marker": marker }),
            false => json!({ "marker": marker, "comment": self.comment }),
        }
    }

    pub fn kind(&self) -> Kind {
        self.mark.kind
    }

    pub fn at(&self) -> Pt {
        self.mark.at
    }

    pub fn fits(&self, finding: &Finding<Kind>) -> bool {
        let is_near = self.mark.says.is_some() || self.mark.is_near(finding.at);
        is_near && self.mark.has_same(&Mark::of(finding)) && self.says_same(finding)
    }

    /// Whether it is about the same things, wherever they are too close to each other. KiCad may
    /// have another place for them, or copper was poured anew since.
    pub fn has_same_items(&self, finding: &Finding<Kind>) -> bool {
        let has = |id: &String| finding.items.iter().any(|i| i.uuid.eq_ignore_ascii_case(id));
        if !self.mark.items.iter().all(has) {
            return false;
        }
        let found = Mark::of(finding);
        // What is wrong with one thing alone can be so at several places, and one of them may be
        // fine. These two are only about looks and paper.
        let is_harmless = matches!(finding.kind, Kind::SilkOverCopper | Kind::MalformedCourtyard);
        let is_known = found.items.len() > 1 || is_harmless && !found.items.is_empty();
        is_known && self.mark.has_same(&found) && self.says_same(finding)
    }

    fn says_same(&self, finding: &Finding<Kind>) -> bool {
        self.words.is_none() || self.words == words(finding)
    }

    /// Whether it names an opening of the solder mask and the two things in it. These can be far
    /// from each other, and are at one place only. KiCad 10 does not name the third.
    pub fn is_of_opening(&self) -> bool {
        self.mark.kind == Kind::SolderMaskBridge && self.mark.items.len() > 2
    }

    /// Whether the same has become worse since. A track can grow towards its neighbour while the
    /// place that is closest stays where it is.
    pub fn is_outgrown(&self, finding: &Finding<Kind>) -> bool {
        let (Some(then), Some(now), Some(wanted)) = (self.actual, finding.actual, finding.wanted) else {
            return false;
        };
        let more = if now < wanted { then.saturating_sub(now) } else { now.saturating_sub(then) };
        more > NEAR
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Involved, Severity};
    use ecad_sexpr::Doc;

    const ID: &str = "11659109-eea0-488c-af3a-a134aa53be7b";
    const OTHER: &str = "86b7aa3e-5fae-4956-9584-486046f4c3e7";

    fn finding(kind: Kind, layer: Option<Layer>, ids: &[&str]) -> Finding<Kind> {
        let node = Doc::parse("(a)").unwrap().root();
        let mut f = Finding::new(kind, Severity::Error, "", pt(100_221_000, -45_955_001));
        f.layer = layer.map(Layer::name);
        let item = |id: &&str| Involved { node, uuid: (*id).into(), sheet: None, at: f.at, name: String::new() };
        f.items = ids.iter().map(item).collect();
        f
    }

    #[test]
    fn each_kind_is_known_again_from_both_forms() {
        for &kind in Kind::ALL {
            for f in [
                finding(kind, Some(Layer::F_SILK), &[ID, OTHER]),
                finding(kind, Layer::inner(3), &[ID]),
                finding(kind, None, &[OTHER, ID, "c052616e-f433-48e4-989c-8abaf3b77f5f"]),
            ] {
                let own = Exclusion::new(&f, "fine");
                for is_new in [false, true] {
                    let json = own.write(is_new);
                    let read = Exclusion::read(&json).unwrap();
                    assert_eq!(read.comment, "fine");
                    assert!(read.fits(&f), "{json} {f:?}");
                    assert_eq!(read.write(is_new), json);
                    // The other form follows from what was read.
                    assert!(Exclusion::read(&read.write(!is_new)).unwrap().fits(&f), "{json}");
                }
            }
        }
    }

    #[test]
    fn reads_what_kicad_wrote() {
        let text = format!("courtyards_overlap|100221000|-45955000|{ID}|{OTHER}");
        let f = finding(Kind::CourtyardsOverlap, None, &[OTHER, &ID.to_uppercase()]);
        assert!(Exclusion::read(&json!([text, "Intentional Overlap"])).unwrap().fits(&f));
        assert!(Exclusion::read(&json!(text)).unwrap().fits(&f));
        let loose = finding(Kind::UnconnectedItems, Some(Layer::B_CU), &[ID, OTHER]);
        for middle in ["", "F.Cu|4|"] {
            let text = format!("unconnected_items|100221000|-45955001|{middle}{ID}|{OTHER}");
            assert!(Exclusion::read(&json!([text, ""])).unwrap().fits(&loose));
        }
        for broken in ["", "clearance|1|2", "nothing|1|2|a|b", "clearance|x|2|a|b"] {
            assert!(Exclusion::read(&json!([broken, ""])).is_none());
        }
        assert!(Exclusion::read(&json!([])).is_none() && Exclusion::read(&json!(7)).is_none());
    }

    #[test]
    fn other_findings_are_not_meant() {
        let f = finding(Kind::StarvedThermal, Some(Layer::F_CU), &[ID, OTHER]);
        let own = Exclusion::new(&f, "");
        let mut moved = f.clone();
        moved.at.x += 2 * NEAR;
        assert!(own.fits(&f) && !own.fits(&moved) && own.has_same_items(&moved));
        for other in [
            finding(Kind::StarvedThermal, Some(Layer::B_CU), &[ID, OTHER]),
            finding(Kind::StarvedThermal, Some(Layer::F_CU), &[ID]),
            finding(Kind::StarvedThermal, Some(Layer::F_CU), &[ID, ID]),
            finding(Kind::Clearance, Some(Layer::F_CU), &[ID, OTHER]),
        ] {
            assert!(!own.fits(&other) && !own.has_same_items(&other), "{other:?}");
        }
    }

    #[test]
    fn missing_parts_are_told_apart() {
        let missing = |name: &str| {
            let mut f = Finding::new(Kind::MissingFootprint, Severity::Warning, name, Pt::default());
            f.items.clear();
            f
        };
        let (one, two) = (missing("Missing footprint R1"), missing("Missing footprint R2"));
        let own = Exclusion::new(&one, "later");
        assert!(own.fits(&one) && !own.fits(&two));
        assert_ne!(code(&one), code(&two));
        let read = Exclusion::read_own(&own.write_own().unwrap()).unwrap();
        assert!(read.fits(&one) && !read.fits(&two) && read.comment == "later");
        // KiCad means all of them.
        assert!([false, true].iter().all(|&is_new| Exclusion::read(&own.write(is_new)).is_none()));
    }

    #[test]
    fn texts_of_the_frame_have_no_ids() {
        let f = finding(Kind::UnresolvedVariable, None, &[]);
        let own = Exclusion::new(&f, "");
        assert_eq!(own.write(false)[0], "unresolved_variable|100221000|-45955001||");
        assert_eq!(own.write(true)["marker"]["marker_type"], "MT_DRAWING_SHEET");
        let mut theirs = own.write(true);
        theirs["marker"]["items"] = json!([{ "value": ID }]);
        assert!(Exclusion::read(&theirs).unwrap().fits(&f));
        assert!(!own.fits(&finding(Kind::UnresolvedVariable, None, &[ID])));
    }
}
