//! Makes up the design rules of a board that lost its project file, from its finished tracks, so
//! that a router gets the same rules as the person had: BOARD FOLDER
use ecad_autoroute::task::Task;
use ecad_board::Board;
use ecad_rules::Rules;
use ecad_shape::Places;
use std::collections::BTreeMap;
use std::path::Path;

/// The usual value: the least one that at least a sixth of all have.
fn usual(all: impl Iterator<Item = i32>) -> Option<i32> {
    let mut count: BTreeMap<i32, usize> = BTreeMap::new();
    all.for_each(|v| *count.entry(v).or_default() += 1);
    let sum: usize = count.values().sum();
    count.into_iter().find(|c| c.1 * 6 >= sum).map(|c| c.0)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (path, folder) = (Path::new(&args[1]), Path::new(&args[2]));
    let board = Board::open(path).unwrap();
    let places = Places::new(&board);
    let rules = Rules::load(&board, &places);
    let task = Task::new(&board, &rules, &places);
    // The distances from each track to what is closest on other nets.
    const FAR: f64 = 300_000.0;
    let mut gaps: Vec<f64> = board.tracks.iter().filter_map(|t| {
        let layer = task.layers.iter().position(|&l| l == t.layer)?;
        let half = t.width as f64 / 2.0;
        let (a, b) = (t.start.vec(), t.end.vec());
        let near = ecad_geom::Rect::of([t.start, t.end]).grown((FAR + half) as i32);
        let others = task.things.iter().filter(|o| o.is_copper && o.net != t.net.0 && o.layers >> layer & 1 == 1 && o.solid.bounds.touches(&near));
        let least = others.map(|o| o.solid.distance_to_line(a, b, FAR + half) - half).fold(FAR, f64::min);
        // What touches is a fault of the board or a net tie.
        (10_000.0..FAR - 1.0).contains(&least).then_some(least)
    }).collect();
    gaps.sort_by(f64::total_cmp);
    // A few are always wrong.
    let gap = gaps.get(gaps.len() / 50).copied().unwrap_or(200_000.0).max(75_000.0);
    let gap = ((gap + 100.0) / 1_000.0).floor() / 1_000.0;
    println!("distances in percent of the tracks: {:?}", [1, 2, 3, 5, 10, 20].map(|p| (p, (gaps[gaps.len() * p / 100] / 1e3).round())));
    let width = usual(board.tracks.iter().map(|t| t.width)).unwrap_or(200_000) as f64 / 1e6;
    let via = usual(board.vias.iter().map(|v| v.size_on(v.top))).unwrap_or(600_000);
    let drill = usual(board.vias.iter().filter(|v| v.size_on(v.top) == via).map(|v| v.drill)).unwrap_or(300_000) as f64 / 1e6;
    let via = via as f64 / 1e6;
    println!("{}: tracks {width}, clearance {gap}, vias {via} with holes of {drill}", path.display());
    std::fs::create_dir_all(folder).unwrap();
    let to = folder.join(path.file_name().unwrap());
    std::fs::copy(path, &to).unwrap();
    let project = format!(
        r#"{{
  "board": {{ "design_settings": {{ "rules": {{
    "min_clearance": {gap}, "min_track_width": {width}, "min_via_diameter": {via}, "min_through_hole_diameter": {drill},
    "min_via_annular_width": 0.05, "min_hole_clearance": {gap}, "min_hole_to_hole": 0.2, "min_copper_edge_clearance": {gap}
  }} }} }},
  "net_settings": {{ "classes": [ {{
    "name": "Default", "clearance": {gap}, "track_width": {width}, "via_diameter": {via}, "via_drill": {drill},
    "microvia_diameter": 0.3, "microvia_drill": 0.1, "diff_pair_width": 0.2, "diff_pair_gap": 0.25
  }} ], "meta": {{ "version": 3 }} }},
  "meta": {{ "filename": "{}", "version": 1 }}
}}
"#,
        to.with_extension("kicad_pro").file_name().unwrap().to_string_lossy()
    );
    std::fs::write(to.with_extension("kicad_pro"), project).unwrap();
}
