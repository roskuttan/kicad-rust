//! The skill for language models says how to make boards without a window. What it says has to work.

use std::path::{Path, PathBuf};
use std::process::Command;

const SKILL: &str = include_str!("../../../.claude/skills/ecad/SKILL.md");

struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Whether `ecad` did it, and what it said.
fn ecad(folder: &Path, words: &[&str]) -> (bool, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_ecad")).current_dir(folder).args(words).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    (out.status.success(), text)
}

/// The text of all blocks of code in this language.
fn blocks(language: &str) -> String {
    let fence = format!("```{language}\n");
    let all = SKILL.split(&fence).skip(1);
    all.map(|b| b.split("```").next().unwrap()).collect()
}

#[test]
fn the_commands_of_the_skill_exist() {
    let (_, help) = ecad(Path::new("."), &["help"]);
    let mut count = 0;
    for line in blocks("sh").lines() {
        let line = line.split('#').next().unwrap();
        for words in line.split(';').filter_map(|c| c.trim().strip_prefix("ecad ")) {
            let mut words = words.split_whitespace();
            let command = words.next().unwrap();
            assert!(help.contains(&format!("\n  ecad {command} ")), "there is no `ecad {command}`");
            for option in words.filter(|w| w.starts_with("--")) {
                assert!(help.contains(option), "`ecad {command}` has no {option}");
            }
            count += 1;
        }
    }
    assert!(count > 20, "only {count} commands were found");
}

#[test]
fn from_an_empty_project_to_a_finished_board() {
    let folder = Folder(std::env::temp_dir().join(format!("ecad-cli-skill-{}", std::process::id())));
    std::fs::create_dir_all(&folder.0).unwrap();
    std::fs::write(folder.0.join("blink.kern"), blocks("kern")).unwrap();
    let does = |words: &[&str]| {
        let (is_done, said) = ecad(&folder.0, words);
        assert!(is_done, "{words:?}: {said}");
        said
    };
    let (page, board) = ("blink/blink.kicad_sch", "blink/blink.kicad_pcb");
    does(&["new", "blink"]);
    let (is_done, said) = ecad(&folder.0, &["new", "blink"]);
    assert!(!is_done && said.contains("already there"), "{said}");

    let said = does(&["script", page, "blink.kern"]);
    assert!(said.contains("unconnected() = []") && said.contains("overlaps() = []"), "{said}");
    assert!(does(&["erc", page]).starts_with("0 errors, 0 others"));
    does(&["update", page, board, "--write"]);

    // Drawn around parts that nobody has placed yet, the board still gets all of them, connectors too.
    let small = "blink/small.kicad_pcb";
    std::fs::copy(folder.0.join(board), folder.0.join(small)).unwrap();
    does(&["shape", small, "30x24"]);
    let said = does(&["arrange", small, "-o", small, "--why"]);
    assert!(said.contains("9 parts placed") && said.contains("J1 goes"), "{said}");

    // Placing alone gives a new board its layers and its ground, and no tracks.
    does(&["arrange", board, "-o", board, "--layers", "4"]);
    let placed = std::fs::read_to_string(folder.0.join(board)).unwrap();
    assert!(placed.contains("In2.Cu") && placed.contains("(zone") && !placed.contains("(segment"));
    does(&["route", board, "-o", board]);
    assert!(does(&["drc", board]).contains("0 errors, 0 others"));

    let (is_done, said) = ecad(&folder.0, &["arrange", board, "--layers", "2"]);
    assert!(!is_done && said.contains("nobody has begun"), "{said}");
}
