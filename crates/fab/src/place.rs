//! Where a machine puts the parts. Follows KiCad's `place_file_exporter.cpp`.

use crate::sorting::by_number;
use crate::{File, Job};
use ecad_board::{Footprint, Layer, PadKind};
use ecad_geom::{Angle, Pt};
use std::fmt::Write;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Side {
    Front,
    Back,
    Both,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PlaceOptions {
    pub side: Side,
    /// What becomes 0, 0 in the file.
    pub origin: Pt,
    pub inches: bool,
    /// Values separated by commas instead of columns.
    pub csv: bool,
    /// Turns parts on the back around so that X grows to the right when looking at the back.
    pub negate_back_x: bool,
    pub only_smd: bool,
    pub skip_through_hole: bool,
    /// Leaves out parts marked "do not populate".
    pub skip_dnp: bool,
}

impl Default for PlaceOptions {
    fn default() -> PlaceOptions {
        PlaceOptions {
            side: Side::Both,
            origin: Pt::default(),
            inches: false,
            csv: false,
            negate_back_x: false,
            only_smd: false,
            skip_through_hole: false,
            skip_dnp: false,
        }
    }
}

struct Part<'a> {
    footprint: &'a Footprint,
    reference: String,
    value: String,
    package: &'a str,
}

/// The positions of all parts that a machine places.
pub fn place(job: &Job, o: &PlaceOptions) -> File {
    let mut parts: Vec<Part> = job
        .board
        .footprints
        .iter()
        .filter(|f| wanted(f, o))
        .map(|f| Part {
            footprint: f,
            reference: one_line(&ecad_scene::shown(f.reference(), job.board, Some(f), "")),
            value: one_line(&unescape(f.value())),
            package: f.lib_id.split_once(':').map_or(&*f.lib_id, |(_, name)| name),
        })
        .collect();
    parts.sort_by(|a, b| {
        // The back comes first, as in KiCad.
        let front = |p: &Part| p.footprint.side == Layer::F_CU;
        front(a).cmp(&front(b)).then_with(|| by_number(&a.reference, &b.reference))
    });
    let side = match o.side {
        Side::Front => "top",
        Side::Back => "bottom",
        Side::Both => "all",
    };
    let (name, text) = if o.csv {
        (format!("{}-{side}-pos.csv", job.name), csv(&parts, o))
    } else {
        (format!("{}-{side}.pos", job.name), columns(job, &parts, o))
    };
    File { name, text }
}

/// Whether a machine places this part, whatever the options say.
pub(crate) fn is_placed(f: &Footprint) -> bool {
    !f.has_attribute("exclude_from_pos_files") && !f.has_attribute("virtual")
}

fn wanted(f: &Footprint, o: &PlaceOptions) -> bool {
    let side = match o.side {
        Side::Both => true,
        Side::Front => f.side == Layer::F_CU,
        Side::Back => f.side == Layer::B_CU,
    };
    let has_hole = |f: &Footprint| {
        f.pads.iter().any(|p| matches!(p.kind, PadKind::ThroughHole | PadKind::Mechanical))
    };
    side && is_placed(f)
        && !(o.only_smd && !f.has_attribute("smd"))
        && !(o.skip_through_hole && has_hole(f))
        && !(o.skip_dnp && f.has_attribute("dnp"))
}

/// Position and angle as they are written.
fn placement(f: &Footprint, o: &PlaceOptions) -> (f64, f64, f64) {
    let unit = if o.inches { 0.001 / 25_400.0 } else { 1.0 / 1e6 };
    let mut p = f.transform.translate - o.origin;
    let mut angle = half_turn(f.transform.rotate);
    if f.side == Layer::B_CU && o.negate_back_x {
        p.x = -p.x;
        angle = half_turn(Angle(180.0 - angle));
    }
    (p.x as f64 * unit, (-p.y) as f64 * unit, angle)
}

/// The same direction, above -180° and up to 180°.
pub(crate) fn half_turn(a: Angle) -> f64 {
    let mut a = a.0 % 360.0;
    if a <= -180.0 {
        a += 360.0;
    } else if a > 180.0 {
        a -= 360.0;
    }
    a
}

fn side_name(f: &Footprint) -> &'static str {
    if f.side == Layer::F_CU { "top" } else { "bottom" }
}

fn csv(parts: &[Part], o: &PlaceOptions) -> String {
    let mut out = "Ref,Val,Package,PosX,PosY,Rot,Side\n".to_owned();
    let quote = |s: &str| s.replace('"', "\"\"");
    for p in parts {
        let (x, y, angle) = placement(p.footprint, o);
        _ = writeln!(
            out,
            "\"{}\",\"{}\",\"{}\",{x:.6},{y:.6},{angle:.6},{}",
            quote(&p.reference),
            quote(&p.value),
            quote(p.package),
            side_name(p.footprint)
        );
    }
    out
}

fn columns(job: &Job, parts: &[Part], o: &PlaceOptions) -> String {
    let width = |least: usize, text: for<'a> fn(&'a Part) -> &'a str| {
        parts.iter().map(|p| text(p).chars().count()).fold(least, usize::max)
    };
    let (w1, w2, w3) =
        (width(8, |p| &p.reference), width(8, |p| &p.value), width(16, |p| p.package));
    let mut out = format!(
        "### Footprint positions - created on {} ###\n\
         ### Printed by {} version {}\n\
         ## Unit = {}, Angle = deg.\n\
         ## Side : {}\n",
        job.stamp.time,
        job.stamp.program,
        job.stamp.version,
        if o.inches { "inches" } else { "mm" },
        match o.side {
            Side::Front => "top",
            Side::Back => "bottom",
            Side::Both => "All",
        }
    );
    _ = writeln!(
        out,
        "{:w1$}  {:w2$}  {:w3$}  {:>9}  {:>9}  {:>8}  Side",
        "# Ref", "Val", "Package", "PosX", "PosY", "Rot"
    );
    // Spaces separate the columns.
    let word = |s: &str| s.replace(' ', "_");
    for p in parts {
        let (x, y, angle) = placement(p.footprint, o);
        _ = writeln!(
            out,
            "{:w1$}  {:w2$}  {:w3$}  {x:9.4}  {y:9.4}  {angle:8.4}  {}",
            word(&p.reference),
            word(&p.value),
            word(p.package),
            side_name(p.footprint)
        );
    }
    out.push_str("## End\n");
    out
}

pub(crate) fn one_line(text: &str) -> String {
    text.replace("\r\n", " ").replace(['\r', '\n', '\t'], " ")
}

/// Undoes KiCad's `{slash}` and the like, which stand for characters that are special in names.
pub(crate) fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let is_markup = rest[..open].ends_with(['$', '~', '^', '_']);
        let after = &rest[open + 1..];
        let mut depth = 1;
        let close = after.find(|c| {
            depth += i32::from(c == '{') - i32::from(c == '}');
            depth == 0
        });
        let Some(close) = close else {
            out.push('{');
            rest = after;
            continue;
        };
        let name = &after[..close];
        let known = match name {
            _ if is_markup => None,
            "dblquote" => Some("\""),
            "quote" => Some("'"),
            "lt" => Some("<"),
            "gt" => Some(">"),
            "backslash" => Some("\\"),
            "slash" => Some("/"),
            "bar" => Some("|"),
            "comma" => Some(","),
            "colon" => Some(":"),
            "space" => Some(" "),
            "dollar" => Some("$"),
            "tab" => Some("\t"),
            "return" => Some("\n"),
            "brace" => Some("{"),
            _ => None,
        };
        match known {
            Some(c) => out.push_str(c),
            None => _ = write!(out, "{{{}}}", unescape(name)),
        }
        rest = &after[close + 1..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unescapes() {
        assert_eq!(unescape("10k{slash}5%"), "10k/5%");
        assert_eq!(unescape("${VALUE}~{RST}{odd}{open"), "${VALUE}~{RST}{odd}{open");
        assert_eq!(unescape("~{A{slash}B}"), "~{A/B}");
    }

    #[test]
    fn angles() {
        assert_eq!(half_turn(Angle(270.0)), -90.0);
        assert_eq!(half_turn(Angle(-180.0)), 180.0);
        assert_eq!(half_turn(Angle(180.0)), 180.0);
    }
}
