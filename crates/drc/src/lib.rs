//! Design rule checks for boards. They find what KiCad finds, with the same words and numbers.

mod alike;
mod bridges;
mod chains;
mod clearance;
mod courtyards;
mod creepage;
mod decisions;
mod describe;
mod disallow;
mod edge;
mod ends;
mod exclusion;
mod given;
mod holes;
mod kind;
mod lengths;
mod library;
mod lines;
mod live;
mod mask;
mod microvias;
mod near;
mod necks;
mod numbers;
mod outline;
mod pads;
mod pairs;
mod parity;
mod physical;
mod pile;
mod report;
mod sheet;
mod silk;
mod site;
mod sizes;
mod slivers;
mod stitches;
mod surface;
mod texts;
mod thermal;
mod variables;

pub use decisions::{Decisions, usual};
pub use describe::{name, place};
pub use ecad_finding::{Finding, Involved, Severity};
pub use exclusion::{code, is_same};
pub use kind::Kind;
pub use lengths::{Compared, LengthRule, Stretch};
pub use live::Live;

use ecad_board::{Board, NetId};
use ecad_connect::{Length, Network, Paths, WithPaths, settle_nets};
use ecad_geom::Nm;
use ecad_rules::{RuleError, Rules};
use ecad_schematic::Component;
use ecad_sexpr::NodeId;
use ecad_shape::{Places, item::Outlines};
use rayon::prelude::*;
use site::Site;
use std::collections::BTreeSet;
use std::sync::atomic::Ordering::Relaxed;

/// The kinds of findings that a check can have, and the check.
type Check = (&'static [Kind], fn(&Site) -> Vec<Finding<Kind>>);

const CHECKS: &[Check] = &[
    (&[Kind::Clearance, Kind::ShortingItems, Kind::TracksCrossing, Kind::HoleClearance], distances),
    (&[Kind::Creepage], creepage::creepage),
    (&[Kind::UnconnectedItems], ends::gaps),
    (&[Kind::TrackDangling, Kind::ViaDangling], ends::loose),
    (&[Kind::TrackNotCenteredOnVia], ends::off_center),
    (&[Kind::TrackOnPostMachinedLayer], ends::drilled_away),
    (&[Kind::IsolatedCopper], ends::islands),
    (&[Kind::TrackWidth], sizes::track_widths),
    (&[Kind::ViaDiameter], sizes::via_diameters),
    (&[Kind::DrillOutOfRange, Kind::MicroviaDrillOutOfRange], sizes::hole_sizes),
    (&[Kind::AnnularWidth], sizes::rings),
    (&[Kind::HoleToHole, Kind::HolesCoLocated], holes::near_holes),
    (COURTYARDS, courtyards::courtyards),
    (TEXTS, texts::texts),
    (&[Kind::CopperEdgeClearance], edge::copper),
    (&[Kind::CopperOutsideBoard], edge::outside),
    (&[Kind::SilkEdgeClearance], edge::silk),
    (&[Kind::InvalidOutline], outline::outline),
    (&[Kind::SilkOverlap, Kind::SilkOverCopper], silk),
    (&[Kind::SolderMaskBridge], bridges::bridges),
    (&[Kind::ItemsNotAllowed], disallow::disallowed),
    (&[Kind::TextOnEdgeCuts], disallow::texts_on_edge),
    (FOOTPRINTS, pads::footprints),
    (PADS, pads::pads),
    (&[Kind::StarvedThermal], thermal::spokes),
    (&[Kind::ConnectionWidth], necks::necks),
    (MICROVIAS, microvias::microvias),
    (&[Kind::HoleAspectRatio], microvias::aspect_ratios),
    (&[Kind::ItemOnDisabledLayer], given::on_missing_layers),
    (&[Kind::UnresolvedVariable, Kind::GenericWarning, Kind::GenericError], variables::variables),
    (&[Kind::AssertionFailure], given::assertions),
    (&[Kind::MissingTuningProfile, Kind::GenericWarning], given::net_classes),
    (LENGTHS, lengths::lengths),
    (&[Kind::NetChainTuningProfiles], chains::tuning_profiles),
    (PAIRS, pairs::pairs),
    (&[Kind::TrackAngle], lines::track_angles),
    (&[Kind::TrackSegmentLength], lines::track_pieces),
    (&[Kind::CopperSliver], slivers::slivers),
    (&[Kind::ViaStitchOverlap], stitches::overlaps),
    (&[Kind::LibFootprintIssues, Kind::LibFootprintMismatch], library::footprints),
    (PARITY, parity::parity),
];

/// What only a comparison with the schematic finds.
pub const PARITY: &[Kind] = &[
    Kind::MissingFootprint,
    Kind::DuplicateFootprints,
    Kind::ExtraFootprint,
    Kind::NetConflict,
    Kind::FootprintSymbolMismatch,
    Kind::FootprintFiltersMismatch,
    Kind::FootprintSymbolFieldMismatch,
];

const COURTYARDS: &[Kind] = &[
    Kind::MalformedCourtyard,
    Kind::MissingCourtyard,
    Kind::CourtyardsOverlap,
    Kind::PthInsideCourtyard,
    Kind::NpthInsideCourtyard,
];
const FOOTPRINTS: &[Kind] = &[Kind::FootprintTypeMismatch, Kind::FootprintScaledWithPads, Kind::Footprint];
const MICROVIAS: &[Kind] = &[
    Kind::MicroviaCrossesCore,
    Kind::MicroviaSpansDielectrics,
    Kind::MicroviaStackDepth,
    Kind::MicroviaStackNotFilled,
    Kind::MalformedMicroviaStackSpan,
];
const PADS: &[Kind] = &[Kind::Padstack, Kind::PadstackInvalid, Kind::ThroughHolePadWithoutHole];
const LENGTHS: &[Kind] = &[
    Kind::LengthOutOfRange,
    Kind::NetChainStubLength,
    Kind::NetChainReturnPath,
    Kind::SkewOutOfRange,
    Kind::TooManyVias,
];
const PAIRS: &[Kind] = &[Kind::DiffPairGapOutOfRange, Kind::DiffPairUncoupledLengthTooLong];
const TEXTS: &[Kind] =
    &[Kind::LineWidth, Kind::TextHeight, Kind::MirroredTextOnFrontLayer, Kind::NonmirroredTextOnBackLayer];

fn distances(site: &Site) -> Vec<Finding<Kind>> {
    let (mut all, more) = rayon::join(|| clearance::clearances(site), || physical::physical(site));
    all.extend(more);
    all
}

fn silk(site: &Site) -> Vec<Finding<Kind>> {
    let (mut all, more) = rayon::join(|| silk::overlaps(site), || silk::in_openings(site));
    all.extend(more);
    all
}

/// What is wrong with a board.
#[derive(Debug, Default)]
pub struct Checked {
    /// By kind, then from left to right. Those that someone decided to keep are marked.
    pub findings: Vec<Finding<Kind>>,
    /// The kinds that this project does not want to hear of, and others usually do.
    pub hidden: Vec<Kind>,
    /// How many more there are. A rule can find more than anyone wants to read.
    pub left_out: usize,
    /// Why the board's rule file was not used.
    pub rule_error: Option<RuleError>,
}

/// The kinds that [`check`] looks for.
pub fn kinds() -> impl Iterator<Item = Kind> {
    Kind::ALL.iter().copied().filter(|k| CHECKS.iter().any(|c| c.0.contains(k)))
}

/// The kinds that [`check`] does not look for yet. Nothing about them in its findings does not
/// mean that all is well.
pub fn unchecked() -> impl Iterator<Item = Kind> {
    Kind::ALL.iter().copied().filter(|k| !kinds().any(|c| c == *k))
}

/// Checks a board by the rules of its project. Findings that the project ignores are left out,
/// unless `everything` is wanted.
pub fn check(board: Board, everything: bool) -> Checked {
    check_against(board, None, everything)
}

/// The same, and whether the board has what its schematic asks for: these components.
pub fn check_against(board: Board, components: Option<&[Component]>, everything: bool) -> Checked {
    let decisions = Decisions::of(&board);
    check_with(board, components, &decisions, everything)
}

/// The same with other decisions than those in the project file.
pub fn check_with(
    mut board: Board,
    components: Option<&[Component]>,
    decisions: &Decisions,
    everything: bool,
) -> Checked {
    settle_nets(&mut board);
    check_settled(&board, components, decisions, everything)
}

/// The same for a board whose tracks and vias have the nets that they should have.
pub fn check_settled(
    board: &Board,
    components: Option<&[Component]>,
    decisions: &Decisions,
    everything: bool,
) -> Checked {
    let rules = Rules::load(board, &Places::new(board));
    on_site(board, &rules, components, everything, |site| find(site, decisions))
}

fn find(site: &Site, decisions: &Decisions) -> Checked {
    let wanted = CHECKS.par_iter().with_max_len(1).filter(|c| c.0.iter().any(|&k| site.wants(k)));
    let mut findings: Vec<_> = wanted.flat_map_iter(|c| c.1(site)).collect();
    let ids = |f: &Finding<Kind>| f.items.iter().map(|i| i.uuid.clone()).collect::<Vec<_>>();
    findings.sort_by_cached_key(|f| (f.kind, f.at.x, f.at.y, f.layer.clone(), ids(f), f.message.clone()));
    decisions.mark(site, &mut findings);
    let left_out = site.left_out.load(Relaxed);
    Checked { findings, hidden: decisions.hidden().collect(), left_out, rule_error: site.rules.error.clone() }
}

fn on_site<R>(
    board: &Board,
    rules: &Rules,
    components: Option<&[Component]>,
    everything: bool,
    f: impl FnOnce(&Site) -> R,
) -> R {
    let places = Places::with_rules(board, rules);
    let outlines = Outlines::new(board, rules);
    let network = Network::new(&outlines);
    let paths = Paths::new(&network);
    let places = WithPaths { shapes: &places, paths: &paths };
    let check = rules.on(board, &places);
    f(&Site::new(&network, &check, components, everything))
}

/// How long connections are, and the rules about it.
#[derive(Clone, Debug, Default)]
pub struct Measured {
    pub rules: Vec<LengthRule>,
    /// Of what was asked for.
    pub lengths: Vec<Length>,
    /// The nets that are not complete yet.
    pub open: BTreeSet<NetId>,
}

/// How far the tracks of pairs may run without the other one beside them, and how far they do.
/// None for pairs without a rule about it. The nets of the board have to be settled.
pub fn runs_alone(board: &Board, rules: &Rules, pairs: &[[NetId; 2]]) -> Vec<Option<(Nm, i64)>> {
    match rules.has(ecad_rules::Kind::MaxUncoupled) {
        true => on_site(board, rules, None, true, |site| pairs::runs_alone(site, pairs)),
        false => vec![None; pairs.len()],
    }
}

/// Measures all connections that have a rule about their length, and some other tracks, vias and
/// pads together. The nets of the board have to be settled.
pub fn measure(board: &Board, rules: &Rules, others: &[Vec<NodeId>]) -> Measured {
    on_site(board, rules, None, true, |site| Measured {
        rules: lengths::rules(site),
        lengths: lengths::measure(site, others),
        open: site.network.gaps().into_iter().map(|g| g.net).collect(),
    })
}
