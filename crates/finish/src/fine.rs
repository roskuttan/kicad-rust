//! Thinner tracks and smaller vias than usual, for smaller boards, in the settings of a project.

use ecad_board::Board;
use serde_json::{Value, json};
use std::io;
use std::path::Path;

/// Thin tracks with their gaps, and small vias with their holes, in millimetres. All makers of cheap
/// boards can do these.
const FINE: (f64, f64, f64) = (0.12, 0.45, 0.2);
/// The same for the default net class, as the project file calls it.
const CLASS: [(&str, f64); 4] =
    [("track_width", FINE.0), ("clearance", FINE.0), ("via_diameter", FINE.1), ("via_drill", FINE.2)];
/// And as limits, with what they are if nothing is said.
const LIMITS: [(&str, f64, f64); 5] = [
    ("min_clearance", FINE.0, 0.0),
    ("min_track_width", FINE.0, 0.2),
    ("min_via_diameter", FINE.1, 0.5),
    ("min_through_hole_diameter", FINE.2, 0.3),
    ("min_via_annular_width", (FINE.1 - FINE.2) / 2.0, 0.1),
];

/// Whether [`make_fine`] would change anything for a project.
pub(crate) fn can_be_finer(project: &Path) -> bool {
    let now = ecad_project::settings_beside(project).unwrap_or_else(|| json!({}));
    let mut fine = now.clone();
    make_fine(&mut fine);
    fine != now
}

/// Lets tracks and vias be as small as [`FINE`] says. Classes that somebody made stay as they are.
pub(crate) fn make_fine(settings: &mut Value) {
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
            CLASS.into_iter().for_each(|(key, value)| set(class, key, value, false));
        }
    }
    let rules = &mut settings["board"]["design_settings"]["rules"];
    for (key, value, usual) in LIMITS {
        if rules[key].as_f64().unwrap_or(usual) > value {
            rules[key] = json!(value);
        }
    }
}

/// The settings that a board goes by, as the text of a project file.
pub fn sizes_beside(board: &Board) -> String {
    if let Some(text) = &board.beside.settings {
        return text.to_string();
    }
    ecad_project::settings_beside(&board.path).unwrap_or_else(|| json!({})).to_string()
}

/// Writes the sizes that a board goes by to the project beside it. All else there stays as it is. To be
/// called when the board itself is saved.
pub fn keep_sizes(board: &Board, path: &Path) -> io::Result<()> {
    let Some(ours) = &board.beside.settings else { return Ok(()) };
    let ours: Value = serde_json::from_str(ours)?;
    let file = path.with_extension("kicad_pro");
    let now: Value = match std::fs::read(&file) {
        Ok(text) => serde_json::from_slice(&text)?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let name = file.file_name().unwrap_or_default().to_string_lossy();
            json!({ "meta": { "filename": name, "version": 3 } })
        }
        Err(e) => return Err(e),
    };
    let mut new = now.clone();
    let copy = |to: &mut Value, from: &Value, keys: &[&str]| {
        for key in keys {
            match (from.get(key), to.as_object_mut()) {
                (Some(v), _) => to[*key] = v.clone(),
                (None, Some(to)) => drop(to.remove(*key)),
                _ => {}
            }
        }
    };
    let is_default = |c: &&Value| c["name"] == "Default";
    let classes = ours["net_settings"]["classes"].as_array();
    if let Some(from) = classes.and_then(|c| c.iter().find(is_default)) {
        if !new["net_settings"]["classes"].is_array() {
            new["net_settings"]["classes"] = json!([]);
        }
        let all = new["net_settings"]["classes"].as_array_mut().into_iter();
        for all in all {
            if !all.iter().any(|c| is_default(&c)) {
                all.push(json!({ "name": "Default" }));
            }
            for class in all.iter_mut().filter(|c| c["name"] == "Default") {
                copy(class, from, &CLASS.map(|c| c.0));
            }
        }
    }
    let from = &ours["board"]["design_settings"]["rules"];
    if from.is_object() {
        copy(&mut new["board"]["design_settings"]["rules"], from, &LIMITS.map(|l| l.0));
    }
    if new == now {
        return Ok(());
    }
    // Never leaves half a file behind.
    let beside = file.with_extension("kicad_pro.new");
    std::fs::write(&beside, format!("{new:#}\n"))?;
    std::fs::rename(beside, file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ecad_board::BLANK;

    #[test]
    fn only_sizes_go_to_the_project() {
        let folder = std::env::temp_dir().join(format!("ecad-fine-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let (path, file) = (folder.join("p.kicad_pcb"), folder.join("p.kicad_pro"));
        let read = || serde_json::from_slice::<Value>(&std::fs::read(&file).unwrap()).unwrap();
        let mut board = Board::open_as(&path, BLANK).unwrap();
        let usual = sizes_beside(&board);
        let mut fine = json!({ "other": 1 });
        make_fine(&mut fine);
        board.beside.settings = Some(fine.to_string().into());
        let theirs = json!({ "net_settings": { "classes": [{ "name": "Default", "track_width": 0.3, "color": "x" }, { "name": "Power", "track_width": 1.0 }] } });
        std::fs::write(&file, theirs.to_string()).unwrap();

        keep_sizes(&board, &path).unwrap();
        let now = read();
        let classes = &now["net_settings"]["classes"];
        assert_eq!((&classes[0]["track_width"], &classes[0]["color"]), (&json!(0.12), &json!("x")));
        assert_eq!(classes[1]["track_width"], 1.0);
        assert_eq!(now["board"]["design_settings"]["rules"]["min_via_diameter"], 0.45);
        assert!(now.get("other").is_none());

        // A board that goes by what was there before brings that back.
        board.beside.settings = Some(theirs.to_string().into());
        keep_sizes(&board, &path).unwrap();
        assert_eq!(read()["net_settings"], theirs["net_settings"]);
        assert_eq!(usual, "{}");
        std::fs::remove_dir_all(folder).unwrap();
    }
}
