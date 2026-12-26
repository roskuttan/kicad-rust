//! From the dimensions that a footprint is made of to the body that stands on it.

use crate::{Balls, Casing, Chip, ChipKind, Dual, FIELD, GullWing, Header, NoLead, Pins};
use ecad_package::{Density, Form, Made, Mistake, Package, Size};

/// What a footprint does not need to know, but the eye sees. All in millimetres.
struct More {
    height: f32,
    gap: Option<f32>,
    thick: Option<f32>,
}

/// The footprint that follows from the answers, with the body of the part written into it if its
/// height is known.
pub fn footprint<'a>(
    form: Form,
    family: &str,
    density: Density,
    answer: impl Fn(&str) -> &'a str,
) -> Result<Made, Mistake> {
    let made = form.footprint(family, density, &answer)?;
    let size = |key: &'static str| -> Result<Option<f32>, Mistake> {
        let text = answer(key).trim();
        if text.is_empty() || !form.fields().iter().any(|f| f.key == key) {
            return Ok(None);
        }
        let wrong = |e: ecad_package::NotASize| Mistake { field: Some(key), why: e.to_string() };
        text.parse::<Size>().map(|s| Some(s.nominal as f32)).map_err(wrong)
    };
    let (gap, thick) = (size("gap")?, size("thick")?);
    let Some(height) = size("height")? else { return Ok(made) };
    let package = form.package(family, &answer)?;
    let casing = Casing::of(&package, &More { height, gap, thick });
    // Dimensions that do not go together still give a good footprint.
    let casing = casing.filter(|c| c.check().is_ok());
    Ok(match casing {
        Some(c) => made.with_field(FIELD, &c.to_string()),
        None => made,
    })
}

impl Casing {
    /// `None` for packages that this crate cannot draw.
    fn of(package: &Package, more: &More) -> Option<Casing> {
        let one = |s: &Size| s.nominal as f32;
        let two = |s: &[Size; 2]| [one(&s[0]), one(&s[1])];
        let all = |p: &ecad_package::Pins, pitch: f64| Pins {
            rows: p.rows,
            columns: p.columns,
            pitch: pitch as f32,
            gaps: p.gaps.clone(),
        };
        let height = more.height;
        Some(match package {
            Package::GullWing { is_flat: true, .. } => return None,
            Package::GullWing {
                body, span, lead_length, lead_width, pitch, pins, middle, ..
            } => {
                // Usual ones of JEDEC: MS-012 for wide pitches, MO-153 and MS-026 for fine ones.
                let usual = if *pitch > 1.0 { (0.17, 0.21) } else { (0.10, 0.15) };
                Casing::GullWing(GullWing {
                    body: two(body),
                    span: two(span),
                    height,
                    standoff: more.gap.unwrap_or(usual.0).min(0.2 * height),
                    lead_width: one(lead_width),
                    lead_length: one(lead_length),
                    lead_thickness: more.thick.unwrap_or(usual.1).min(0.25 * height),
                    pins: all(pins, *pitch),
                    middle: middle.as_ref().map(two),
                })
            }
            Package::NoLead {
                body, lead_length, lead_width, pitch, pins, middle, inset, ..
            } => {
                if inset.nominal > 0.0 {
                    return None;
                }
                Casing::NoLead(NoLead {
                    body: two(body),
                    height,
                    lead_width: one(lead_width),
                    lead_length: one(&lead_length[0]),
                    // MO-220
                    lead_thickness: more.thick.unwrap_or(0.2).min(0.3 * height),
                    pins: all(pins, *pitch),
                    middle: middle.as_ref().map(two),
                })
            }
            Package::Balls { name, body, ball, pitch, columns, rows, without } => {
                // Flat contacts have only a little solder below them.
                let is_flat = name.to_uppercase().contains("LGA");
                let low = if is_flat { 0.04 } else { 0.67 * one(ball) };
                let places = (0..*rows).flat_map(|r| (0..*columns).map(move |c| (c, r)));
                let is_empty = |(c, r): &(u32, u32)| {
                    let name = format!("{}{}", ecad_package::row_name(*r), c + 1);
                    without.iter().any(|w| w.trim().eq_ignore_ascii_case(&name))
                };
                Casing::Balls(Balls {
                    body: two(body),
                    height,
                    // A ball sinks to about two thirds when it is melted on.
                    standoff: more.gap.unwrap_or(low).min(0.45 * height),
                    ball: one(ball),
                    pitch: pitch.map(|p| p as f32),
                    columns: *columns,
                    rows: *rows,
                    without: places.filter(is_empty).collect(),
                })
            }
            Package::Chip { name, length, width, contact, .. } => {
                let kind = match name.to_uppercase().as_str() {
                    n if n == "R" || n.starts_with("R_") || n.starts_with("RES") => {
                        ChipKind::Resistor
                    }
                    n if n == "C" || n.starts_with("C_") || n.starts_with("CAP") => {
                        ChipKind::Capacitor
                    }
                    // Diodes, coils and fuses look different.
                    _ => return None,
                };
                let (length, width, contact) = (one(length), one(width), one(contact));
                Casing::Chip(Chip { kind, length, width, height, contact })
            }
            Package::Through { body, lead, pitch, rows, between, in_pairs, .. } => {
                let (lead, pitch) = (*lead as f32, *pitch as f32);
                if let (Some(between), false) = (between, in_pairs) {
                    let lead_thickness = more.thick.unwrap_or(0.25);
                    let wide = (lead * lead - lead_thickness * lead_thickness).max(0.0).sqrt();
                    return Some(Casing::Dual(Dual {
                        body: two(body),
                        between: *between as f32,
                        height,
                        standoff: more.gap.unwrap_or(0.5).min(0.2 * height),
                        lead_width: wide.max(0.2),
                        lead_thickness,
                        pitch,
                        rows: *rows,
                    }));
                }
                let pins = [if between.is_some() { 2 } else { 1 }, *rows];
                // Others have a box around the pins, or a body beside the board.
                let usual = pins.map(|n| n as f32 * pitch);
                let is_usual = two(body).iter().zip(usual).all(|(a, b)| (a - b).abs() < 0.3);
                let pin = lead / std::f32::consts::SQRT_2;
                return is_usual.then_some(Casing::Header(Header { height, pin, pitch, pins }));
            }
        })
    }
}
