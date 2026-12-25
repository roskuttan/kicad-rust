use ecad_board::{Board, Layer};
use ecad_geom::{Pt, Rect, round};
use ecad_paper::{Page, color, pdf, svg};
use ecad_scene::{Scene, Sheet, Surface};
use ecad_schematic::{Classes, Design, Nets};
use std::path::Path;
use std::process::ExitCode;

/// Room around a board, in millimetres.
const ROOM: f64 = 10.0;
/// Paper from A4 up, the short side first.
const PAPERS: [(f64, f64); 5] =
    [(210.0, 297.0), (297.0, 420.0), (420.0, 594.0), (594.0, 841.0), (841.0, 1189.0)];

struct Options<'a> {
    /// The number of the only page that is wanted.
    page: Option<&'a str>,
    /// All on one page, the last on top.
    layers: Option<&'a str>,
    is_black: bool,
    back: bool,
    scale: f64,
}

/// `ecad print FILE OUT [--page N] [--layers A,B] [--back] [--black] [--scale N]`
pub fn run(file: &str, out: &str, words: &[&str]) -> crate::Outcome {
    let (variant, words) = crate::variants::taken(words)?;
    let mut o = Options { page: None, layers: None, is_black: false, back: false, scale: 1.0 };
    let mut words = words.into_iter();
    while let Some(word) = words.next() {
        let mut next = || words.next().ok_or(format!("expected something after {word}"));
        match word {
            "--page" => o.page = Some(next()?),
            "--layers" => o.layers = Some(next()?),
            "--black" => o.is_black = true,
            "--back" => o.back = true,
            "--scale" => o.scale = next()?.parse()?,
            _ => return Err(format!("unknown option {word}").into()),
        }
    }
    if !(o.scale > 0.0 && o.scale.is_finite()) {
        return Err("the scale has to be more than 0".into());
    }
    if file.ends_with(".kicad_sch") || ecad_schematic::is_old(file.as_ref()) {
        let design = crate::variants::design(file, variant)?;
        let nets = Nets::new(&design);
        let classes = Classes::new(&design, &nets);
        let sheets = 0..design.sheets.len();
        let is_wanted = |i: &usize| o.page.is_none_or(|n| design.sheets[*i].number == n);
        let wanted: Vec<usize> = sheets.filter(is_wanted).collect();
        let build = |i: &usize| ecad_scene::build_page(&design, &classes, *i);
        let scenes: Vec<Scene> = wanted.iter().map(build).collect();
        let pages = wanted.iter().zip(&scenes);
        let pages = pages.map(|(i, s)| sheet(&design, &classes, *i, s, &wanted, &o)).collect();
        return write(out, pages);
    }
    let board = crate::variants::board(file.as_ref(), variant)?;
    let scene = ecad_scene::build(&board);
    write(out, layers(&board, &scene, &o)?)
}

fn write(out: &str, pages: Vec<Page>) -> crate::Outcome {
    if pages.is_empty() {
        return Err("there is nothing to print".into());
    }
    let path = Path::new(out);
    match path.extension().and_then(|e| e.to_str()) {
        Some("pdf") => {
            std::fs::write(path, pdf(&pages))?;
            println!("wrote {out}: {} pages", pages.len());
        }
        Some("svg") => {
            // A file holds one page, so more of them get numbers.
            for (i, page) in pages.iter().enumerate() {
                let name = path.file_stem().unwrap_or_default().to_string_lossy();
                let path = match pages.len() {
                    1 => path.to_path_buf(),
                    _ => path.with_file_name(format!("{name}-{}.svg", i + 1)),
                };
                std::fs::write(&path, svg(page))?;
                println!("wrote {}: {}", path.display(), page.title);
            }
        }
        _ => return Err("the file to write has to end in .pdf or .svg".into()),
    }
    Ok(ExitCode::SUCCESS)
}

fn sheet<'a>(
    design: &Design,
    classes: &Classes,
    i: usize,
    scene: &'a Scene,
    wanted: &[usize],
    o: &Options,
) -> Page<'a> {
    let (own, page) = (&design.sheets[i], design.page(i));
    let paints = ecad_render::look::inks(scene).into_iter().map(|p| (p.surface, p.color));
    let paints = paints.filter(|(s, _)| !o.is_black || !is_fill(*s));
    let black =
        |(s, c): (Surface, [f32; 4])| (s, if o.is_black { [0.0, 0.0, 0.0, c[3]] } else { c });
    let size = page.paper.size;
    let links = design.sheets.iter().enumerate().filter_map(|(n, s)| {
        let (parent, symbol) = s.parent?;
        let to = wanted.iter().position(|w| *w == n)?;
        let symbol = page.sheets.get(symbol).filter(|_| parent == i)?;
        Some((Rect::of([symbol.at, symbol.at + symbol.size]), to))
    });
    let name = if own.own_name.is_empty() { "Root" } else { &own.own_name };
    Page {
        scene,
        paints: paints.map(black).collect(),
        paper: None,
        area: Rect {
            min: Pt::default(),
            max: Pt { x: round(size.x * 1e6), y: round(size.y * 1e6) },
        },
        scale: o.scale,
        flipped: false,
        title: format!("{} {name}", own.number),
        depth: own.depth,
        words: ecad_scene::page_words(design, classes, i),
        links: links.collect(),
    }
}

fn is_fill(s: Surface) -> bool {
    matches!(s, Surface::Ink(i, _) if i.is_fill())
}

/// One page with the layers that were asked for, or a page for each layer that has something on it.
fn layers<'a>(
    board: &Board,
    scene: &'a Scene,
    o: &Options,
) -> Result<Vec<Page<'a>>, Box<dyn std::error::Error>> {
    let has = |l: &Layer| {
        let sheet = scene.sheet(Surface::Layer(*l));
        sheet.is_some_and(|s: &Sheet| !s.bars.is_empty() || !s.indices.is_empty())
    };
    let sets: Vec<Vec<Layer>> = match o.layers {
        Some(names) => {
            let find = |name: &str| {
                let own = board.layers.iter().find(|l| l.user_name.as_deref() == Some(name)).map(|l| l.layer);
                own.or(Layer::from_name(name)).ok_or(format!("there is no layer {name}"))
            };
            vec![names.split(',').map(|n| find(n.trim())).collect::<Result<_, _>>()?]
        }
        None => {
            let mut all: Vec<Layer> = board.layers.iter().map(|l| l.layer).filter(has).collect();
            // From the front to the back, and then what is not made of copper.
            all.sort_by_key(|l| (l.copper_depth().unwrap_or(u8::MAX as _), l.index()));
            all.into_iter().filter(|l| *l != Layer::EDGE).map(|l| vec![l, Layer::EDGE]).collect()
        }
    };
    let page = |set: Vec<Layer>| {
        // Layers of the back are drawn as one sees them, so that their text can be read.
        let is_behind = |l: &Layer| is_back(*l);
        let flipped = o.back || (o.layers.is_none() && set.first().is_some_and(is_behind));
        let mut surfaces: Vec<Surface> = set.iter().map(|l| Surface::Layer(*l)).collect();
        if let Some(last) = set.iter().rposition(|l| l.is_copper()) {
            surfaces.splice(last + 1..last + 1, [Surface::PlatedHoles, Surface::BareHoles]);
        }
        let paint = |s: Surface| {
            let c = color(s);
            let is_layer = matches!(s, Surface::Layer(_));
            (s, if o.is_black && is_layer { [0.0, 0.0, 0.0, 1.0] } else { c })
        };
        let names: Vec<String> = set
            .iter()
            .filter(|l| o.layers.is_some() || **l != Layer::EDGE)
            .map(|l| l.name())
            .collect();
        Page {
            scene,
            paints: surfaces.into_iter().map(paint).collect(),
            paper: None,
            area: around(scene.bounds, o.scale),
            scale: o.scale,
            flipped,
            title: names.join(", "),
            depth: 0,
            words: Vec::new(),
            links: Vec::new(),
        }
    };
    Ok(sets.into_iter().map(page).collect())
}

fn is_back(l: Layer) -> bool {
    l.name().starts_with("B.")
}

/// The smallest paper with room for all of it, which lies in the middle.
fn around(area: Rect, scale: f64) -> Rect {
    let (w, h) = area.size();
    let mm = |v: i64| v as f64 / 1e6 * scale + 2.0 * ROOM;
    let (w, h) = (mm(w), mm(h));
    let fits = |(short, long): &(f64, f64)| w.min(h) <= *short && w.max(h) <= *long;
    let paper = PAPERS.into_iter().find(fits).unwrap_or((w.min(h), w.max(h)));
    let (w, h) = if w > h { (paper.1, paper.0) } else { paper };
    let middle = |a: i32, b: i32| (f64::from(a) + f64::from(b)) / 2.0;
    let (x, y) = (middle(area.min.x, area.max.x), middle(area.min.y, area.max.y));
    let half = |v: f64| v / 2.0 / scale * 1e6;
    let at = |sign: f64| Pt { x: round(x + sign * half(w)), y: round(y + sign * half(h)) };
    Rect { min: at(-1.0), max: at(1.0) }
}
