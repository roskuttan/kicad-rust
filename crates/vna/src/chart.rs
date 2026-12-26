//! What comes back, as the two pictures that every network analyzer shows.

use ecad_wave::Complex;

/// One measurement or calculation.
pub struct Curve<'a> {
    pub name: &'a str,
    pub hertz: &'a [f64],
    pub back: &'a [Complex],
}

const COLOURS: [&str; 3] = ["#2563c9", "#d9601a", "#6b7280"];
const GRID: &str = "#dfe3e8";
const INK: &str = "#1f2933";
const QUIET: &str = "#5b6672";

/// The plot of decibels: left, top, wide, high.
const PLOT: [f64; 4] = [70.0, 60.0, 520.0, 360.0];
/// The Smith chart: its middle and radius.
const SMITH: [f64; 3] = [830.0, 240.0, 180.0];
const LOWEST: f64 = -40.0;

fn decibels(v: Complex) -> f64 {
    20.0 * v.magnitude().max(1e-6).log10()
}

fn line(points: impl Iterator<Item = (f64, f64)>, colour: &str, width: f64) -> String {
    let all: Vec<String> = points.map(|(x, y)| format!("{x:.1},{y:.1}")).collect();
    format!(r#"<polyline points="{}" fill="none" stroke="{colour}" stroke-width="{width}" stroke-linejoin="round"/>"#, all.join(" "))
}

fn text(x: f64, y: f64, anchor: &str, colour: &str, size: f64, what: &str) -> String {
    let what = what.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    format!(r#"<text x="{x:.1}" y="{y:.1}" text-anchor="{anchor}" fill="{colour}" font-size="{size}">{what}</text>"#)
}

/// Both pictures side by side, as SVG. The band is where the radio works.
pub fn picture(title: &str, curves: &[Curve], band: Option<[f64; 2]>) -> String {
    let [left, top, wide, high] = PLOT;
    let ends = curves.iter().filter_map(|c| Some((*c.hertz.first()?, *c.hertz.last()?)));
    let (low, most) = ends.fold((f64::INFINITY, 0.0f64), |(a, b), (c, d)| (a.min(c), b.max(d)));
    let x = |f: f64| left + (f - low) / (most - low).max(1.0) * wide;
    let y = |d: f64| top + d.clamp(LOWEST, 0.0) / LOWEST * high;
    let mut out = String::from(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1050 500" font-family="system-ui, sans-serif"><rect width="1050" height="500" fill="#ffffff"/>"##,
    );
    out += &text(left, 30.0, "start", INK, 17.0, title);
    if let Some([a, b]) = band {
        let (a, b) = (x(a.max(low)), x(b.min(most)));
        out += &format!(r##"<rect x="{a:.1}" y="{top}" width="{:.1}" height="{high}" fill="#e4f3e8"/>"##, (b - a).max(1.0));
        out += &text((a + b) / 2.0, top - 6.0, "middle", QUIET, 12.0, "band");
    }
    for i in 0..=4 {
        let d = 0.0 - 10.0 * f64::from(i);
        out += &line([(left, y(d)), (left + wide, y(d))].into_iter(), GRID, 1.0);
        out += &text(left - 8.0, y(d) + 4.0, "end", QUIET, 12.0, &format!("{:.0} dB", d + 0.0));
    }
    // Round steps, about six of them.
    let rough = (most - low) / 6.0;
    let ten = 10f64.powf(rough.max(1.0).log10().floor());
    let step = [1.0, 2.0, 5.0, 10.0].map(|m| m * ten).into_iter().find(|s| *s >= rough).unwrap_or(rough);
    let mut f = (low / step).ceil() * step;
    while f <= most {
        out += &line([(x(f), top), (x(f), top + high)].into_iter(), GRID, 1.0);
        let digits = if step >= 1e9 { 0 } else if step >= 1e8 { 1 } else if step >= 1e7 { 2 } else { 3 };
        out += &text(x(f), top + high + 18.0, "middle", QUIET, 12.0, &format!("{:.digits$}", f / 1e9));
        f += step;
    }
    out += &text(left + wide / 2.0, top + high + 38.0, "middle", QUIET, 12.0, "GHz");
    let [mx, my, r] = SMITH;
    // Circles of equal resistance, and arcs of equal reactance cut off by the outer circle.
    out += r#"<defs><clipPath id="round">"#;
    out += &format!(r#"<circle cx="{mx}" cy="{my}" r="{r}"/></clipPath></defs><g clip-path="url(#round)" fill="none" stroke="{GRID}">"#);
    for ohms in [0.2, 0.5, 1.0, 2.0, 5.0] {
        out += &format!(r#"<circle cx="{:.1}" cy="{my}" r="{:.1}"/>"#, mx + r * ohms / (1.0 + ohms), r / (1.0 + ohms));
    }
    for ohms in [0.2, 0.5, 1.0, 2.0, 5.0] {
        for side in [1.0, -1.0] {
            out += &format!(r#"<circle cx="{:.1}" cy="{:.1}" r="{:.1}"/>"#, mx + r, my - side * r / ohms, r / ohms);
        }
    }
    out += &format!(r#"<path d="M{} {my}H{}"/></g>"#, mx - r, mx + r);
    out += &format!(r#"<circle cx="{mx}" cy="{my}" r="{r}" fill="none" stroke="{QUIET}"/>"#);
    for (ohms, name) in [(0.2, "10"), (0.5, "25"), (1.0, "50"), (2.0, "100"), (5.0, "250")] {
        out += &text(mx + r * (ohms - 1.0) / (ohms + 1.0) + 3.0, my - 4.0, "start", QUIET, 11.0, name);
    }
    out += &text(mx, my + r + 24.0, "middle", QUIET, 12.0, "Impedance in ohms: the middle is a perfect match");
    for (i, c) in curves.iter().enumerate() {
        let colour = COLOURS[i % COLOURS.len()];
        out += &line(c.hertz.iter().zip(c.back).map(|(&f, &v)| (x(f), y(decibels(v)))), colour, 2.0);
        let near = |f: &f64| band.is_none_or(|[a, b]| *f >= a - 4.0 * (b - a) && *f <= b + 4.0 * (b - a));
        let around = c.hertz.iter().zip(c.back).filter(|(f, _)| near(f));
        out += &line(around.map(|(_, v)| (mx + r * v.re, my - r * v.im)), colour, 2.0);
        if let Some([a, b]) = band {
            let inside = c.hertz.iter().zip(c.back).filter(|(f, _)| (a..=b).contains(*f));
            out += &line(inside.map(|(_, v)| (mx + r * v.re, my - r * v.im)), colour, 5.0);
        }
        let at = left + 180.0 * i as f64;
        out += &format!(r#"<rect x="{at:.1}" y="476" width="16" height="4" fill="{colour}"/>"#);
        out += &text(at + 22.0, 482.0, "start", INK, 13.0, c.name);
    }
    out + "</svg>\n"
}
