//! Starts the window and watches over it. A driver of a graphics card can end the whole program,
//! so on Linux the window runs in a process of its own. If it never shows a picture, other ways to
//! draw are tried, and if none works the user is told why.

use crate::recent::own_file;
use crate::window;
use std::ffi::OsStr;
use std::fmt::Write as _;
use std::fs::File;
use std::io::{IsTerminal, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};

/// Tells the process of the window which file it makes once there is a picture.
const SHOWN: &str = "ECAD_SHOWN";
/// Asks for the graphics card that needs less power.
const SMALL_CARD: &str = "ECAD_SMALL_CARD";

/// Opens the window and stays until it is closed.
pub fn run(file: Option<PathBuf>, looks_only: bool) -> Result<(), window::Error> {
    // In a terminal one sees for oneself what is wrong.
    let watch = cfg!(target_os = "linux")
        && std::env::var_os(SHOWN).is_none()
        && !std::io::stderr().is_terminal();
    let folder = own_file("start", "XDG_STATE_HOME", ".local/state")
        .filter(|f| watch && std::fs::create_dir_all(f).is_ok());
    match folder {
        Some(folder) => watched(&folder, file.as_deref(), looks_only),
        None => window::run(file, looks_only),
    }
}

pub(crate) fn wants_small_card() -> bool {
    std::env::var_os(SMALL_CARD).is_some()
}

/// Called by the window when its first picture is on screen.
pub(crate) fn shown() {
    if let Some(file) = std::env::var_os(SHOWN) {
        let _ = File::create(file);
    }
}

/// Written down for the case that something goes wrong later.
pub(crate) fn note(text: &str) {
    if std::env::var_os(SHOWN).is_some() {
        eprintln!("{text}");
    }
}

/// Another window is not part of this one: it is watched by itself.
pub(crate) fn another() -> std::io::Result<Command> {
    let mut call = Command::new(std::env::current_exe()?);
    call.env_remove(SHOWN);
    Ok(call)
}

struct Way {
    name: &'static str,
    set: Option<&'static str>,
    value: &'static str,
    without: &'static [&'static str],
}

fn ways() -> Vec<Way> {
    let has = |name| std::env::var_os(name).is_some_and(|v: std::ffi::OsString| !v.is_empty());
    let way = |name, set, value| Way { name, set, value, without: &[] };
    let mut all = vec![
        way("The usual way", None, ""),
        way("The graphics card that needs less power", Some(SMALL_CARD), "1"),
    ];
    if has("DISPLAY") && (has("WAYLAND_DISPLAY") || has("WAYLAND_SOCKET")) {
        let without = &["WAYLAND_DISPLAY", "WAYLAND_SOCKET"];
        all.push(Way { name: "X11 instead of Wayland", set: None, value: "", without });
    }
    all.push(way("OpenGL instead of Vulkan", Some("WGPU_BACKEND"), "gl"));
    all
}

fn watched(folder: &Path, file: Option<&Path>, looks_only: bool) -> Result<(), window::Error> {
    let id = std::process::id();
    let (log, seen) = (folder.join(format!("{id}.log")), folder.join(format!("{id}.shown")));
    let mut tried = String::new();
    let mut result = Ok(());
    for way in ways() {
        let _ = std::fs::remove_file(&seen);
        let mut call = Command::new(std::env::current_exe()?);
        call.args(looks_only.then_some(OsStr::new("--look")))
            .args(file)
            .env(SHOWN, &seen)
            .stderr(File::create(&log)?);
        call.envs(way.set.map(|name| (name, way.value)));
        for name in way.without {
            call.env_remove(name);
        }
        let end = call.status()?;
        if end.success() {
            result = Ok(());
            break;
        }
        let said = std::fs::read(&log).unwrap_or_default();
        let said = last_lines(&String::from_utf8_lossy(&said));
        let _ = write!(tried, "\n{}: {}\n{said}\n", way.name, ending(end));
        if seen.exists() {
            result = Err("ecad had to close because of a mistake in it or in the graphics \
                driver. Work that was not saved is offered at the next start."
                .into());
            break;
        }
        result = Err("ecad cannot open its window on this computer.".into());
    }
    let _ = std::fs::remove_file(&log);
    let _ = std::fs::remove_file(&seen);
    result.map_err(|e: window::Error| format!("{e}\n{tried}").into())
}

fn ending(end: ExitStatus) -> String {
    #[cfg(unix)]
    if let Some(signal) = std::os::unix::process::ExitStatusExt::signal(&end) {
        return format!("ended by the system (signal {signal})");
    }
    match end.code() {
        Some(101) => "stopped by a mistake".to_owned(),
        _ => "did not work".to_owned(),
    }
}

/// The end of what was said, as that is where the reason is.
fn last_lines(text: &str) -> String {
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    lines[lines.len().saturating_sub(12)..].join("\n")
}

/// Shows what went wrong to someone who has no terminal, and keeps it in a file to pass on.
pub fn report(problem: &str) {
    // Nobody may be listening any more, which must not stop the rest.
    let _ = writeln!(std::io::stderr(), "error: {problem}");
    // The process of the window leaves it to the one that watches.
    let watched = std::env::var_os(SHOWN).is_some();
    if watched || !cfg!(target_os = "linux") || std::io::stderr().is_terminal() {
        return;
    }
    let file = own_file("problem.txt", "XDG_STATE_HOME", ".local/state");
    let text = format!("{}\n\n{}", problem.trim_end(), computer());
    let kept = file.filter(|f| {
        f.parent().is_some_and(|d| std::fs::create_dir_all(d).is_ok())
            && std::fs::write(f, &text).is_ok()
    });
    let text = match &kept {
        Some(f) => format!("{text}\nThis text is also in {}", f.display()),
        None => text,
    };
    let zenity = ["--error", "--no-markup", "--width=640", "--title=ecad", "--text"];
    let kdialog = ["--title", "ecad", "--error"];
    let mut dialogs = [("zenity", &zenity[..]), ("kdialog", &kdialog[..])];
    if std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| d.contains("KDE")) {
        dialogs.reverse();
    }
    let asked = dialogs
        .iter()
        .any(|(program, args)| Command::new(program).args(*args).arg(&text).status().is_ok());
    if let (false, Some(file)) = (asked, kept) {
        let _ = Command::new("xdg-open").arg(file).status();
    }
}

/// What one has to know about a computer to find the reason.
fn computer() -> String {
    let read = |f: &str| std::fs::read_to_string(f).unwrap_or_default();
    let system = read("/etc/os-release");
    let system = system.lines().find_map(|l| l.strip_prefix("PRETTY_NAME=")).unwrap_or("Linux");
    let var = |name| std::env::var(name).unwrap_or_else(|_| "unknown".to_owned());
    let mut out = format!(
        "Version: {}\nSystem: {}\nDesktop: {}, {}\n",
        option_env!("ECAD_BUILD").unwrap_or(env!("CARGO_PKG_VERSION")),
        system.trim_matches('"'),
        var("XDG_CURRENT_DESKTOP"),
        var("XDG_SESSION_TYPE"),
    );
    for card in std::fs::read_dir("/sys/class/drm").into_iter().flatten().flatten() {
        let device = card.path().join("device");
        let name = card.file_name().to_string_lossy().into_owned();
        if name.starts_with("card") && !name.contains('-') {
            let driver = std::fs::read_link(device.join("driver")).unwrap_or_default();
            let driver = driver.file_name().unwrap_or_default().to_string_lossy();
            let _ = writeln!(out, "Graphics card: driver {driver}");
        }
    }
    if let Some(line) = read("/proc/driver/nvidia/version").lines().next() {
        let _ = writeln!(out, "{line}");
    }
    out
}
