//! Several finished boards of one schematic to choose from: the usual one, the smallest, the cheapest
//! to make and the coolest. All are placed and routed to the end, so what they are called is measured.

use crate::build::{Built, How, Wish, build_with};
use crate::doubts::About;
use crate::facts::Facts;
use crate::making::{dearness, extras};
use crate::smaller::{Heat, can_shrink};
use ecad_arrange::Form;
use ecad_board::{BLANK, Board};
use ecad_compute::{Compute, Watch};
use ecad_library::Libraries;
use ecad_roles::{Drawn, Roles};
use ecad_schematic::Design;
use serde_json::{Value, json};
use std::error::Error;
use std::path::Path;

type Failure = Box<dyn Error + Send + Sync>;

/// What a board is the best at.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Aim {
    /// Good at everything.
    Usual,
    Smallest,
    Cheapest,
    Coolest,
}

/// What a person gives up to get a smaller board. Nothing that the board needs to work is among it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Allowed {
    /// Resistors and capacitors in packages that are hard to solder by hand.
    pub small_parts: bool,
    /// Parts on both sides, which are soldered in two runs.
    pub both_sides: bool,
    /// Thin tracks and small vias, which some makers ask more for.
    pub fine: bool,
    /// Two copper layers more.
    pub layers: bool,
}

impl Allowed {
    pub const ALL: Allowed = Allowed { small_parts: true, both_sides: true, fine: true, layers: true };
    pub const NONE: Allowed = Allowed { small_parts: false, both_sides: false, fine: false, layers: false };
}

pub struct Layout {
    /// A short name for it, also that of its folder.
    pub name: String,
    /// What it is the best at. Empty for steps on the way to the smallest one.
    pub aims: Vec<Aim>,
    pub built: Built,
    pub facts: Facts,
    /// What sets it apart from the usual one, one thing each.
    pub why: Vec<String>,
    /// What about it costs extra.
    pub extras: Vec<String>,
}

/// A step to a smaller board is only worth what it costs if it saves at least this part of the area.
const WORTH: f64 = 0.04;
const CLOSE: &str = "the parts as close as everything still gets connected";
const BOTH: &str = "parts on both sides";
/// Boards on which nothing gets warmer than this above the air have no need of a cool layout.
const WARM: f64 = 20.0;
/// A layout is only cooler if the difference is more than what the simulation is worth.
const COOLER: f64 = 2.0;
/// And only cheaper if the difference is more than this, in the numbers of [`dearness`].
const CHEAPER: f64 = 2.0;
/// Thin tracks with their gaps, and small vias with their holes, in millimetres. All makers of cheap
/// boards can do these.
const FINE: (f64, f64, f64) = (0.12, 0.45, 0.2);

/// One board to be made.
#[derive(Clone)]
struct Plan<'a> {
    name: String,
    how: How<'a>,
    layers: Option<usize>,
    fine: bool,
}

struct Maker<'a> {
    design: &'a Design,
    libraries: &'a Libraries,
    project: &'a Path,
    folder: &'a Path,
    compute: &'a Compute,
    watch: &'a Watch,
}

impl Maker<'_> {
    /// Makes a board in a folder of its own, with its own rules beside it. `None` if something is
    /// left open, or if the time is up.
    fn make(&self, plan: &Plan) -> Result<Option<Layout>, Failure> {
        let folder = self.folder.join(&plan.name);
        let file = folder.join(self.project.file_name().unwrap_or_default()).with_extension("kicad_pcb");
        std::fs::create_dir_all(&folder)?;
        let mut settings = ecad_project::settings_beside(self.project).unwrap_or_else(|| json!({}));
        if plan.fine {
            make_fine(&mut settings);
        }
        std::fs::write(file.with_extension("kicad_pro"), format!("{settings:#}\n"))?;
        let rules = self.project.with_extension("kicad_dru");
        if rules.exists() {
            std::fs::copy(rules, file.with_extension("kicad_dru"))?;
        }
        let update = ecad_update::Options::default();
        let wish = Wish { update: &update, anew: false, layers: plan.layers, how: plan.how, show: &|_| {} };
        let board = Board::open_as(&file, BLANK)?;
        let mut built = build_with(self.design, board, self.libraries, wish, self.compute, self.watch)?;
        let is_open = built.doubts.iter().any(|d| matches!(d.about, About::Connections | About::Outline));
        if self.watch.is_stopped() && is_open || plan.how.small && is_open {
            remove(&file)?;
            return Ok(None);
        }
        let facts = Facts::of(&built.board, &Roles::with_hints(&built.board, &Drawn::of(self.design)));
        std::fs::write(&file, built.board.doc.write(Default::default()))?;
        ecad_classes::keep(&mut built.board, &file)?;
        let extras = extras(&facts);
        Ok(Some(Layout { name: plan.name.clone(), aims: Vec::new(), built, facts, why: Vec::new(), extras }))
    }
}

/// Takes away what was written for a board, but nothing else.
fn remove(file: &Path) -> std::io::Result<()> {
    for file in ["kicad_pcb", "kicad_pro", "kicad_dru"].map(|e| file.with_extension(e)) {
        if file.exists() {
            std::fs::remove_file(file)?;
        }
    }
    file.parent().map_or(Ok(()), std::fs::remove_dir)
}

/// Makes boards of a schematic to choose from, each in a folder of its own below `folder`. `project` is
/// the file of the schematic, with the rules beside it. `made` gets to see each board as soon as it is
/// done. If `watch` is stopped, this gives those that are finished.
pub fn layouts(
    design: &Design, project: &Path, folder: &Path, libraries: &Libraries, form: Form, allowed: Allowed,
    compute: &Compute, watch: &Watch, made: &mut dyn FnMut(&Layout),
) -> Result<Vec<Layout>, Failure> {
    let maker = Maker { design, libraries, project, folder, compute, watch };
    let how = How { form, ..How::default() };
    let usual = Plan { name: "usual".into(), how, layers: None, fine: false };
    let Some(first) = maker.make(&usual)? else { return Ok(Vec::new()) };
    made(&first);
    let heat = Heat::of(&first.built.board, &Roles::with_hints(&first.built.board, &Drawn::of(design)));
    let layers = first.facts.layers;
    let is_warm = first.facts.warmth.as_ref().is_some_and(|w| w.part.max(w.board) > WARM);
    let mut all = vec![first];

    if layers > 2 && !watch.is_stopped() {
        if let Some(mut l) = maker.make(&Plan { name: "two-layers".into(), layers: Some(2), ..usual.clone() })? {
            l.why.push("2 copper layers".into());
            made(&l);
            all.push(l);
        }
    }
    if is_warm && !watch.is_stopped() {
        let how = How { cool: true, ..how };
        if let Some(mut l) = maker.make(&Plan { name: "cool".into(), how, ..usual.clone() })? {
            l.why.push("more room, and hot parts away from each other".into());
            made(&l);
            all.push(l);
        }
    }

    // One step after the other to the smallest board. Those that do not make it smaller are left out again.
    let faults = all[0].facts.faults;
    let mut least = all[0].facts.area;
    let mut plan = Plan { how: How { small: true, ..how }, ..usual };
    let mut why = Vec::new();
    type Step<'a> = (bool, &'static str, &'a dyn Fn(&mut Plan<'a>));
    let steps: [Step; 5] = [
        (true, CLOSE, &|_| ()),
        (
            allowed.small_parts && can_shrink(design, libraries, &heat),
            "resistors and capacitors in smaller packages",
            &|p| p.how.swaps = Some(&heat),
        ),
        (allowed.both_sides, BOTH, &|p| p.how.both_sides = true),
        (allowed.fine, "tracks of 0.12 mm and vias of 0.45 mm", &|p| p.fine = true),
        (allowed.layers, "two copper layers more", &|p| p.layers = Some(layers + 2)),
    ];
    let mut count = 1;
    for (_, what, change) in steps.into_iter().filter(|s| s.0) {
        if watch.is_stopped() {
            break;
        }
        let mut next = Plan { name: format!("small-{count}"), ..plan.clone() };
        change(&mut next);
        next.how.below = Some(least * (1.0 - WORTH));
        let Some(mut l) = maker.make(&next)? else { continue };
        if l.facts.faults > faults {
            remove(&l.built.board.path)?;
            continue;
        }
        least = l.facts.area;
        count += 1;
        // It may have got smaller without anything on the back, just by another try.
        if what == BOTH && l.facts.on_back <= all[0].facts.on_back {
            next.how.both_sides = false;
            if why.is_empty() {
                why.push(CLOSE.to_owned());
            }
        } else {
            why.push(what.to_owned());
        }
        plan = next;
        l.why.clone_from(&why);
        made(&l);
        all.push(l);
    }
    name_aims(&mut all);
    Ok(all)
}

/// Says what each board is the best at.
fn name_aims(all: &mut [Layout]) {
    all[0].aims.push(Aim::Usual);
    let least = |all: &[Layout], of: &dyn Fn(&Facts) -> f64| {
        // Of equal ones the usual one, and only the most complete ones.
        let open = all.iter().map(|l| l.facts.open).min().unwrap_or(0);
        let fit = (0..all.len()).filter(|&i| all[i].facts.open <= open);
        fit.min_by(|&a, &b| of(&all[a].facts).total_cmp(&of(&all[b].facts))).unwrap_or(0)
    };
    let small = least(all, &|f| f.area);
    all[small].aims.push(Aim::Smallest);
    let cheap = least(all, &dearness);
    let is_whole = all[0].facts.open <= all[cheap].facts.open;
    let is_cheaper = !is_whole || dearness(&all[cheap].facts) < dearness(&all[0].facts) - CHEAPER;
    let cheap = if is_cheaper { cheap } else { 0 };
    all[cheap].aims.push(Aim::Cheapest);
    let warm = |f: &Facts| f.warmth.as_ref().map_or(f64::INFINITY, |w| w.part.max(w.board));
    let cool = least(all, &warm);
    if warm(&all[0].facts) > WARM && warm(&all[0].facts).is_finite() {
        let is_cooler = !is_whole || warm(&all[cool].facts) < warm(&all[0].facts) - COOLER;
        all[if is_cooler { cool } else { 0 }].aims.push(Aim::Coolest);
    }
}

/// Lets tracks and vias be as small as [`FINE`] says. Classes that somebody made stay as they are.
fn make_fine(settings: &mut Value) {
    let (track, via, hole) = FINE;
    let set = |to: &mut Value, key: &str, value: f64, is_limit: bool| {
        let now = to[key].as_f64();
        if now.is_some_and(|n| n > value) || now.is_none() && !is_limit {
            to[key] = json!(value);
        }
    };
    if !settings["net_settings"]["classes"].is_array() {
        settings["net_settings"]["classes"] = json!([{ "name": "Default" }]);
    }
    for class in settings["net_settings"]["classes"].as_array_mut().into_iter().flatten() {
        if class["name"] == "Default" {
            [("track_width", track), ("clearance", track), ("via_diameter", via), ("via_drill", hole)]
                .into_iter()
                .for_each(|(key, value)| set(class, key, value, false));
        }
    }
    let rules = &mut settings["board"]["design_settings"]["rules"];
    let limits = [
        ("min_clearance", track, 0.0),
        ("min_track_width", track, 0.2),
        ("min_via_diameter", via, 0.5),
        ("min_through_hole_diameter", hole, 0.3),
        ("min_via_annular_width", (via - hole) / 2.0, 0.1),
    ];
    for (key, value, usual) in limits {
        if rules[key].as_f64().unwrap_or(usual) > value {
            rules[key] = json!(value);
        }
    }
}
