use crate::shapes::{At, Shapes, UNIT, number};
use crate::{Color, Page};
use ecad_geom::{Rect, Vec2};
use ecad_scene::{Surface, Tile, Word};
use flate2::Compression;
use flate2::write::ZlibEncoder;
use std::fmt::Write as _;
use std::io::Write as _;

/// Points per nanometre.
const POINT: f64 = 72.0 / 25.4e6;
/// Longer paths are slow to show.
const LONGEST: usize = 2_000;
/// The widest a page can be, in points.
const WIDEST: f64 = 14_400.0;

/// Objects are named by their number, from 1.
#[derive(Default)]
struct Writer {
    objects: Vec<Vec<u8>>,
}

impl Writer {
    /// A number for something that is written later.
    fn reserve(&mut self) -> usize {
        self.objects.push(Vec::new());
        self.objects.len()
    }

    fn set(&mut self, id: usize, text: impl Into<Vec<u8>>) {
        self.objects[id - 1] = text.into();
    }

    fn add(&mut self, text: impl Into<Vec<u8>>) -> usize {
        self.objects.push(text.into());
        self.objects.len()
    }

    /// `head` is what the dictionary says besides the length.
    fn stream(&mut self, head: &str, bytes: &[u8]) -> usize {
        let mut packed = ZlibEncoder::new(Vec::new(), Compression::default());
        // Nothing can fail in memory.
        packed.write_all(bytes).expect("memory takes everything");
        let packed = packed.finish().expect("memory takes everything");
        let mut out =
            format!("<<{head}/Filter/FlateDecode/Length {}>>\nstream\n", packed.len()).into_bytes();
        out.extend(packed);
        out.extend(b"\nendstream");
        self.add(out)
    }

    fn finish(self, catalog: usize) -> Vec<u8> {
        let mut out = b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n".to_vec();
        let mut starts = Vec::new();
        for (i, o) in self.objects.iter().enumerate() {
            starts.push(out.len());
            out.extend(format!("{} 0 obj\n", i + 1).bytes());
            out.extend(o);
            out.extend(b"\nendobj\n");
        }
        let (table, count) = (out.len(), starts.len() + 1);
        out.extend(format!("xref\n0 {count}\n0000000000 65535 f \n").bytes());
        starts.iter().for_each(|s| out.extend(format!("{s:010} 00000 n \n").bytes()));
        let end =
            format!("trailer\n<</Size {count}/Root {catalog} 0 R>>\nstartxref\n{table}\n%%EOF\n");
        out.extend(end.bytes());
        out
    }
}

/// All pages in one PDF, with a list of them at the side and layers that can be switched off.
pub fn pdf(pages: &[Page]) -> Vec<u8> {
    let mut w = Writer::default();
    let (catalog, tree) = (w.reserve(), w.reserve());
    let ids: Vec<usize> = pages.iter().map(|_| w.reserve()).collect();
    let font = font(&mut w);
    let mut layers = Vec::new();
    for (page, &id) in pages.iter().zip(&ids) {
        let text = one(&mut w, page, &ids, tree, font, &mut layers);
        w.set(id, text);
    }
    let kids: String = ids.iter().map(|i| format!("{i} 0 R ")).collect();
    w.set(tree, format!("<</Type/Pages/Count {}/Kids[{kids}]>>", ids.len()));

    let mut all = format!("<</Type/Catalog/Pages {tree} 0 R");
    if pages.len() > 1 {
        let list = bookmarks(&mut w, pages, &ids);
        _ = write!(all, "/Outlines {list} 0 R/PageMode/UseOutlines");
    }
    if !layers.is_empty() {
        let refs: String = layers.iter().map(|(_, i)| format!("{i} 0 R ")).collect();
        _ = write!(all, "/OCProperties<</OCGs[{refs}]/D<</Order[{refs}]>>>>");
    }
    w.set(catalog, all + ">>");
    w.finish(catalog)
}

/// Letters without a shape: what is to be seen is drawn with lines.
fn font(w: &mut Writer) -> usize {
    let map = w.stream(
        "",
        b"/CIDInit/ProcSet findresource begin 12 dict begin begincmap\n\
          /CIDSystemInfo<</Registry(Adobe)/Ordering(UCS)/Supplement 0>>def\n\
          /CMapName/Adobe-Identity-UCS def/CMapType 2 def\n\
          1 begincodespacerange<0000><FFFF>endcodespacerange\n\
          1 beginbfrange<0000><FFFF><0000>endbfrange\n\
          endcmap CMapName currentdict/CMap defineresource pop end end",
    );
    let shape = w.add(
        "<</Type/FontDescriptor/FontName/Helvetica/Flags 32/FontBBox[0 -200 1000 900]/ItalicAngle 0\
         /Ascent 900/Descent -200/CapHeight 720/StemV 80>>",
    );
    let letters = w.add(format!(
        "<</Type/Font/Subtype/CIDFontType2/BaseFont/Helvetica/DW 500/FontDescriptor {shape} 0 R\
         /CIDSystemInfo<</Registry(Adobe)/Ordering(Identity)/Supplement 0>>/CIDToGIDMap/Identity>>"
    ));
    w.add(format!(
        "<</Type/Font/Subtype/Type0/BaseFont/Helvetica/Encoding/Identity-H/ToUnicode {map} 0 R\
         /DescendantFonts[{letters} 0 R]>>"
    ))
}

fn one(
    w: &mut Writer,
    page: &Page,
    ids: &[usize],
    tree: usize,
    font: usize,
    layers: &mut Vec<(Surface, usize)>,
) -> String {
    let (width, height) = page.area.size();
    let (width, height) = (width as f64 * POINT * page.scale, height as f64 * POINT * page.scale);
    // Larger pages are shown in larger units.
    let unit = (width.max(height) / WIDEST).ceil().max(1.0);
    let (width, height) = (width / unit, height / unit);
    let mut text = String::from("q\n");
    if let Some(c) = page.paper {
        _ = writeln!(text, "{}rg 0 0 {width:.4} {height:.4} re f", rgb(c));
    }
    let (mut forms, mut states) = (String::new(), String::new());
    let mut use_form = |text: &mut String, id: usize, opacity: f32| {
        let percent = (opacity * 100.0).round() as u32;
        let name = format!("/G{percent} ");
        if !states.contains(&name) {
            let a = f64::from(percent) / 100.0;
            _ = write!(states, "{name}<</ca {a}/CA {a}>>");
        }
        _ = write!(forms, "/F{id} {id} 0 R");
        _ = writeln!(text, "{name}gs /F{id} Do");
    };
    for part in page.parts() {
        let s = UNIT * 10.0 * POINT * part.scale / unit;
        let min = [part.area.min.x, part.area.min.y];
        let (sx, tx) = if part.flipped { (-s, width) } else { (s, 0.0) };
        let turn = format!("{sx:.9} 0 0 {:.9} {tx:.4} {height:.4} cm\n", -s);
        let room = {
            let (w, h) = part.area.size();
            format!("0 0 {} {}", w as f64 / 1e3, h as f64 / 1e3)
        };

        text += "q\n";
        text += &turn;
        for &(surface, color) in &part.paints {
            for t in part.scene.tiles.iter().filter(|t| t.surface == surface) {
                if let Some(id) = picture(w, t) {
                    let ([ax, ay], [dx, dy]) = (t.across.map(f64::from), t.down.map(f64::from));
                    let [x, y] = [0, 1].map(|i| f64::from(t.center[i]) - f64::from(min[i]));
                    // A picture fills the square from 0 to 1, with its foot at 0.
                    let m = [2.0 * ax, 2.0 * ay, -2.0 * dx, -2.0 * dy, x - ax + dx, y - ay + dy];
                    text += "q ";
                    m.iter().for_each(|v| _ = write!(text, "{:.4} ", v / 1e3));
                    text += "cm ";
                    use_form(&mut text, id, t.opacity);
                    text += "Q\n";
                }
            }
            let Some(sheet) = part.scene.sheet(surface).filter(|_| color[3] > 0.0) else {
                continue;
            };
            let drawing = drawing(&Shapes::of(sheet, min), color);
            // As a group, so that shapes that lie on each other do not show through.
            let mut head = format!(
                "/Type/XObject/Subtype/Form/BBox[{room}]/Group<</S/Transparency/CS/DeviceRGB>>/Resources<<>>"
            );
            if let Surface::Layer(l) = surface {
                let known = layers.iter().find(|(s, _)| *s == surface).map(|(_, id)| *id);
                let id = known.unwrap_or_else(|| {
                    let id = w.add(format!("<</Type/OCG/Name{}>>", string(&l.name())));
                    layers.push((surface, id));
                    id
                });
                _ = write!(head, "/OC {id} 0 R");
            }
            let id = w.stream(&head, drawing.as_bytes());
            use_form(&mut text, id, color[3]);
        }
        if !part.words.is_empty() {
            text += "BT 3 Tr\n";
            part.words.iter().for_each(|word| self::word(&mut text, word, min));
            text += "ET\n";
        }
        text += "Q\n";
    }
    text += "Q\n";
    let content = w.stream("", text.as_bytes());

    let mut out = format!(
        "<</Type/Page/Parent {tree} 0 R/MediaBox[0 0 {width:.4} {height:.4}]/Contents {content} 0 R\
         /Resources<</Font<</T {font} 0 R>>/ExtGState<<{states}>>/XObject<<{forms}>>>>"
    );
    if unit > 1.0 {
        _ = write!(out, "/UserUnit {unit}");
    }
    if !page.links.is_empty() {
        let s = UNIT * 10.0 * POINT * page.scale / unit;
        let min = [page.area.min.x, page.area.min.y];
        let (sx, tx) = if page.flipped { (-s, width) } else { (s, 0.0) };
        let place = |r: &Rect| {
            let x = |v: i32| tx + sx * (f64::from(v) - f64::from(min[0])) / 1e3;
            let y = |v: i32| height - s * (f64::from(v) - f64::from(min[1])) / 1e3;
            let (a, b) = (x(r.min.x), x(r.max.x));
            format!("{:.2} {:.2} {:.2} {:.2}", a.min(b), y(r.max.y), a.max(b), y(r.min.y))
        };
        out += "/Annots[";
        for (r, to) in &page.links {
            let Some(to) = ids.get(*to) else { continue };
            _ = write!(
                out,
                "<</Type/Annot/Subtype/Link/Border[0 0 0]/Rect[{}]/Dest[{to} 0 R/Fit]>>",
                place(r)
            );
        }
        out += "]";
    }
    out + ">>"
}

fn drawing(shapes: &Shapes, color: Color) -> String {
    let c = rgb(color);
    let mut out = format!("{c}rg {c}RG 1 J 1 j\n");
    for (width, lines) in &shapes.lines {
        number(&mut out, *width);
        out += " w\n";
        let mut open = 0;
        for line in lines {
            path(&mut out, line);
            open += line.len();
            if open > LONGEST {
                out += "S\n";
                open = 0;
            }
        }
        if open > 0 {
            out += "S\n";
        }
    }
    for area in &shapes.areas {
        path(&mut out, area);
        out += "h\n";
    }
    if !shapes.areas.is_empty() {
        out += "f\n";
    }
    out
}

fn path(out: &mut String, points: &[At]) {
    for (i, p) in points.iter().enumerate() {
        number(out, p[0]);
        out.push(' ');
        number(out, p[1]);
        out.push_str(if i == 0 { " m\n" } else { " l\n" });
    }
}

/// Text that is not to be seen, over the lines that show it.
fn word(out: &mut String, word: &Word, min: [i32; 2]) {
    let letters: Vec<u16> = word.text.encode_utf16().collect();
    let size = f64::from(word.height) / 1e3;
    if letters.is_empty() || size <= 0.0 || word.width <= 0 {
        return;
    }
    // Every letter is half as wide as it is high before it is stretched.
    let stretch = f64::from(word.width) / 1e3 / (letters.len() as f64 * 0.5 * size) * 100.0;
    let along = Vec2::new(1.0, 0.0).rotated(word.angle);
    let (x, y) = (word.at.x - f64::from(min[0]), word.at.y - f64::from(min[1]));
    _ = write!(
        out,
        "/T {size:.1} Tf {stretch:.2} Tz {:.5} {:.5} {:.5} {:.5} {:.1} {:.1} Tm <",
        along.x,
        along.y,
        along.y,
        -along.x,
        x / 1e3,
        y / 1e3
    );
    letters.iter().for_each(|l| _ = write!(out, "{l:04X}"));
    out.push_str("> Tj\n");
}

fn picture(w: &mut Writer, t: &Tile) -> Option<usize> {
    let p = &t.picture;
    let (pixels, _) = p.pixels().as_chunks::<4>();
    if pixels.is_empty() {
        return None;
    }
    let head = format!(
        "/Type/XObject/Subtype/Image/Width {}/Height {}/BitsPerComponent 8/Interpolate true",
        p.width, p.height
    );
    let mut color = format!("{head}/ColorSpace/DeviceRGB");
    if pixels.iter().any(|p| p[3] < 255) {
        let alpha: Vec<u8> = pixels.iter().map(|p| p[3]).collect();
        let mask = w.stream(&format!("{head}/ColorSpace/DeviceGray"), &alpha);
        _ = write!(color, "/SMask {mask} 0 R");
    }
    let rgb: Vec<u8> = pixels.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
    Some(w.stream(&color, &rgb))
}

/// The list of pages at the side. Pages further down belong to the last one above them.
fn bookmarks(w: &mut Writer, pages: &[Page], ids: &[usize]) -> usize {
    let root = w.reserve();
    let own: Vec<usize> = pages.iter().map(|_| w.reserve()).collect();
    let mut parents: Vec<Option<usize>> = Vec::new();
    for (i, p) in pages.iter().enumerate() {
        parents.push((0..i).rev().find(|&j| pages[j].depth < p.depth));
    }
    let children = |of: Option<usize>| -> Vec<usize> {
        (0..pages.len()).filter(|&i| parents[i] == of).collect()
    };
    let ends = |all: &[usize]| match (all.first(), all.last()) {
        (Some(&a), Some(&b)) => {
            format!("/First {} 0 R/Last {} 0 R/Count {}", own[a], own[b], all.len())
        }
        _ => String::new(),
    };
    w.set(root, format!("<</Type/Outlines{}>>", ends(&children(None))));
    for (i, p) in pages.iter().enumerate() {
        let parent = parents[i].map_or(root, |p| own[p]);
        let beside = children(parents[i]);
        let at = beside.iter().position(|b| *b == i).unwrap_or(0);
        let mut text = format!(
            "<</Title{}/Parent {parent} 0 R/Dest[{} 0 R/Fit]{}",
            string(&p.title),
            ids[i],
            ends(&children(Some(i)))
        );
        if let Some(before) = at.checked_sub(1) {
            _ = write!(text, "/Prev {} 0 R", own[beside[before]]);
        }
        if let Some(&next) = beside.get(at + 1) {
            _ = write!(text, "/Next {} 0 R", own[next]);
        }
        w.set(own[i], text + ">>");
    }
    root
}

/// Text in UTF-16, which can hold everything.
fn string(s: &str) -> String {
    let letters: String = s.encode_utf16().map(|l| format!("{l:04X}")).collect();
    format!("<FEFF{letters}>")
}

fn rgb(c: Color) -> String {
    format!("{:.3} {:.3} {:.3} ", c[0], c[1], c[2])
}
