use crate::shapes::{At, Shapes, UNIT, number, units};
use crate::{Color, Page, Part};
use ecad_scene::Tile;
use std::fmt::Write;

/// One page as an SVG file.
pub fn svg(page: &Page) -> String {
    let (w, h) = page.area.size();
    let mm = |v: i64| v as f64 / 1e6 * page.scale;
    let um = |v: i64| v as f64 / 1e3;
    let mut out = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{}mm\" height=\"{}mm\" viewBox=\"0 0 {} {}\">\n\
         <title>{}</title>\n",
        mm(w),
        mm(h),
        um(w),
        um(h),
        escaped(&page.title),
    );
    if let Some(c) = page.paper {
        _ = writeln!(out, "<rect width=\"100%\" height=\"100%\" fill=\"{}\"/>", hex(c));
    }
    page.parts().for_each(|p| part(&mut out, &p, page.scale));
    out + "</svg>\n"
}

fn part(out: &mut String, p: &Part, page_scale: f64) {
    let um = |v: i64| v as f64 / 1e3;
    // All is in units of the page, whose scale can differ.
    let scale = p.scale / page_scale;
    let is_moved = p.flipped || scale != 1.0;
    if is_moved {
        let (x, side) =
            if p.flipped { (um(p.area.size().0) * scale, -scale) } else { (0.0, scale) };
        _ = writeln!(out, "<g transform=\"translate({x} 0) scale({side} {scale})\">");
    }
    let min = [p.area.min.x, p.area.min.y];
    for &(surface, color) in &p.paints {
        let tiles = p.scene.tiles.iter().filter(|t| t.surface == surface);
        tiles.for_each(|t| picture(out, t, min));
        let Some(sheet) = p.scene.sheet(surface).filter(|_| color[3] > 0.0) else { continue };
        let shapes = Shapes::of(sheet, min);
        let opacity = match color[3] {
            a if a < 1.0 => format!(" opacity=\"{a}\""),
            _ => String::new(),
        };
        let c = hex(color);
        _ = writeln!(
            out,
            "<g fill=\"none\" stroke=\"{c}\" stroke-linecap=\"round\" stroke-linejoin=\"round\"{opacity}>"
        );
        for (width, lines) in &shapes.lines {
            *out += "<path stroke-width=\"";
            number(out, *width);
            *out += "\" d=\"";
            lines.iter().for_each(|l| path(out, l, false));
            *out += "\"/>\n";
        }
        if !shapes.areas.is_empty() {
            _ = write!(out, "<path fill=\"{c}\" stroke=\"none\" d=\"");
            shapes.areas.iter().for_each(|a| path(out, a, true));
            *out += "\"/>\n";
        }
        *out += "</g>\n";
    }
    if !p.words.is_empty() {
        *out += "<g fill-opacity=\"0\" font-family=\"sans-serif\">\n";
    }
    for word in p.words {
        let (x, y) = (word.at.x - f64::from(min[0]), word.at.y - f64::from(min[1]));
        let place = format!("translate({:.1} {:.1}) rotate({})", x / 1e3, y / 1e3, -word.angle.0);
        _ = writeln!(
            out,
            "<text transform=\"{place}\" font-size=\"{:.1}\" textLength=\"{:.1}\" lengthAdjust=\"spacingAndGlyphs\">{}</text>",
            f64::from(word.height) / 1e3,
            f64::from(word.width) / 1e3,
            escaped(&word.text),
        );
    }
    if !p.words.is_empty() {
        *out += "</g>\n";
    }
    if is_moved {
        *out += "</g>\n";
    }
}

fn path(out: &mut String, points: &[At], is_closed: bool) {
    let mut last = [0, 0];
    for (i, &p) in points.iter().enumerate() {
        let (letter, p) = if i == 0 { ('M', p) } else { ('l', [p[0] - last[0], p[1] - last[1]]) };
        out.push(letter);
        number(out, p[0]);
        // A minus is enough to tell two numbers apart.
        if p[1] >= 0 {
            out.push(' ');
        }
        number(out, p[1]);
        last = points[i];
    }
    if is_closed {
        out.push('z');
    }
}

fn picture(out: &mut String, t: &Tile, min: [i32; 2]) {
    let p = &t.picture;
    let um = |v: f64| units(v) as f64 * UNIT / 1e3;
    let side = |v: [f32; 2], n: u32| v.map(|v| f64::from(v) * 2.0 / 1e3 / f64::from(n));
    let (right, down) = (side(t.across, p.width), side(t.down, p.height));
    let corner = |i: usize| {
        let half = f64::from(t.across[i]) + f64::from(t.down[i]);
        um(f64::from(t.center[i]) - f64::from(min[i]) - half)
    };
    _ = writeln!(
        out,
        "<image width=\"{}\" height=\"{}\" opacity=\"{}\" transform=\"matrix({} {} {} {} {} {})\" href=\"data:{};base64,{}\"/>",
        p.width,
        p.height,
        t.opacity,
        right[0],
        right[1],
        down[0],
        down[1],
        corner(0),
        corner(1),
        kind(p.file()),
        base64(p.file()),
    );
}

fn kind(file: &[u8]) -> &'static str {
    match file {
        [0xFF, 0xD8, ..] => "image/jpeg",
        [b'B', b'M', ..] => "image/bmp",
        [b'G', b'I', b'F', ..] => "image/gif",
        _ => "image/png",
    }
}

fn base64(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for three in bytes.chunks(3) {
        let all = three.iter().fold(0u32, |n, b| n << 8 | u32::from(*b)) << (8 * (3 - three.len()));
        for i in 0..4 {
            let letter = LETTERS[(all >> (18 - 6 * i)) as usize & 63];
            out.push(if i <= three.len() { char::from(letter) } else { '=' });
        }
    }
    out
}

fn hex(c: Color) -> String {
    let [r, g, b, _] = c.map(|v| (v * 255.0).round() as u8);
    format!("#{r:02X}{g:02X}{b:02X}")
}

fn escaped(s: &str) -> String {
    let plain: String = s.chars().filter(|c| !c.is_control()).collect();
    plain.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_has_its_padding() {
        assert_eq!(
            ["", "M", "Ma", "Man"].map(|s| base64(s.as_bytes())),
            ["", "TQ==", "TWE=", "TWFu"]
        );
    }
}
