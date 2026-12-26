//! The program itself: getting into the app menu, and saying why the window cannot open.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const PROGRAM: &str = env!("CARGO_BIN_EXE_ecad-app");

/// An empty home folder with a space in its name.
fn home(name: &str) -> PathBuf {
    let home = std::env::temp_dir().join(format!("ecad {name} {}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    home
}

/// Runs it as a desktop would, but without a screen.
fn run(program: &Path, home: &Path, args: &[&str]) -> Output {
    Command::new(program).args(args).env_clear().env("HOME", home).output().unwrap()
}

#[test]
fn a_window_that_cannot_open_says_why() {
    let home = home("no screen");
    let out = run(Path::new(PROGRAM), &home, &[]);
    assert_eq!(out.status.code(), Some(1));
    let state = home.join(".local/state/ecad");
    let text = std::fs::read_to_string(state.join("problem.txt")).unwrap();
    assert!(text.starts_with("Falkonda cannot open its window on this computer."), "{text}");
    for part in ["The usual way", "OpenGL instead of Vulkan", "DISPLAY", "Version: "] {
        assert!(text.contains(part), "{part}: {text}");
    }
    assert_eq!(std::fs::read_dir(state.join("start")).unwrap().count(), 0);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_double_click_on_the_download_installs_it() {
    let home = home("menu");
    let download = home.join("Install Falkonda");
    std::fs::copy(PROGRAM, &download).unwrap();
    assert!(run(&download, &home, &[]).status.success());

    let data = home.join(".local/share");
    let installed = data.join("ecad/ecad-app");
    let entry = std::fs::read_to_string(data.join("applications/ecad-app.desktop")).unwrap();
    assert!(entry.contains(&format!("Exec=\"{}\" %f\n", installed.display())), "{entry}");
    assert!(data.join("icons/hicolor/scalable/apps/ecad-app.svg").is_file());

    // It opens at once. Here it cannot, so it is over when it has said so.
    let problem = home.join(".local/state/ecad/problem.txt");
    let start = home.join(".local/state/ecad/start");
    for _ in 0..600 {
        if problem.exists() && std::fs::read_dir(&start).is_ok_and(|d| d.count() == 0) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(problem.exists());

    // Once more with the installed one, then away with it.
    assert!(run(&installed, &home, &["--install"]).status.success());
    assert!(installed.is_file());
    assert!(run(&installed, &home, &["--remove"]).status.success());
    assert!(!data.join("ecad").exists());
    assert!(!data.join("applications/ecad-app.desktop").exists());
    assert!(problem.exists());
    std::fs::remove_dir_all(home).unwrap();
}
