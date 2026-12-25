use ecad_board::{Board, Layer};
use ecad_paper::{Page, pages, pdf, svg};
use ecad_scene::Scene;
use ecad_schematic::{Classes, Nets};
use std::path::Path;
use std::process::ExitCode;

struct Options<'a> {
    /// The number of the only page that is wanted.
    page: Option<&'a str>,
    /// All on one page, the last on top.
    layers: Option<&'a str>,
    back: bool,
    style: pages::Style,
    /// Without the frame and title block around boards.
    is_bare: bool,
}

/// `ecad print FILE OUT [--page N] [--layers A,B] [--back] [--black] [--scale N] [--no-frame]`
pub fn run(file: &str, out: &str, words: &[&str]) -> crate::Outcome {
    let (variant, words) = crate::variants::taken(words)?;
    let style = pages::Style { is_black: false, scale: 1.0 };
    let mut o = Options { page: None, layers: None, back: false, style, is_bare: false };
    let mut words = words.into_iter();
    while let Some(word) = words.next() {
        let mut next = || words.next().ok_or(format!("expected something after {word}"));
        match word {
            "--page" => o.page = Some(next()?),
            "--layers" => o.layers = Some(next()?),
            "--no-frame" => o.is_bare = true,
            "--black" => o.style.is_black = true,
            "--back" => o.back = true,
            "--scale" => o.style.scale = next()?.parse()?,
            _ => return Err(format!("unknown option {word}").into()),
        }
    }
    if !(o.style.scale > 0.0 && o.style.scale.is_finite()) {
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
        let pages = pages.map(|(i, s)| {
            let paints = ecad_render::look::inks(s).into_iter().map(|p| (p.surface, p.color));
            pages::sheet(&design, &classes, *i, s, paints, &wanted, o.style)
        });
        let pages = pages.collect();
        return write(out, pages);
    }
    let board = crate::variants::board(file.as_ref(), variant)?;
    let scene = ecad_scene::build(&board);
    let pages = layers(&board, &scene, &o)?;
    write(out, if o.is_bare { pages } else { pages::framed(&board, pages, style.is_black) })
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

/// One page with the layers that were asked for, or a page for each layer that has something on it.
fn layers<'a>(
    board: &Board,
    scene: &'a Scene,
    o: &Options,
) -> Result<Vec<Page<'a>>, Box<dyn std::error::Error>> {
    let Some(names) = o.layers else {
        return Ok(pages::each_layer(board, scene, o.back, o.style));
    };
    let find = |name: &str| {
        let own = board.layers.iter().find(|l| l.user_name.as_deref() == Some(name));
        let layer = own.map(|l| l.layer).or(Layer::from_name(name));
        layer.ok_or(format!("there is no layer {name}"))
    };
    let set: Vec<Layer> = names.split(',').map(|n| find(n.trim())).collect::<Result<_, _>>()?;
    Ok(vec![pages::layers(scene, &set, o.back, o.style)])
}
